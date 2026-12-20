use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::drafts::DraftStats;
use crate::models::{FlightRecord, HistoryPoint, RecorderStatus, Snapshot};

static WIN_USER_RX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)([A-Z]:\\Users\\)[^\\]+").unwrap());
static MAC_USER_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(/Users/)[^/\s]+").unwrap());
static LINUX_USER_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(/home/)[^/\s]+").unwrap());

/// Masks usernames in common home directory paths.
pub fn sanitize_string(s: &str) -> String {
    let s1 = WIN_USER_RX.replace_all(s, "${1}you");
    let s2 = MAC_USER_RX.replace_all(&s1, "${1}you");
    LINUX_USER_RX.replace_all(&s2, "${1}you").into_owned()
}

fn sanitize_value(v: &mut Value) {
    match v {
        Value::String(s) => *s = sanitize_string(s),
        Value::Array(arr) => {
            for item in arr {
                sanitize_value(item);
            }
        }
        Value::Object(map) => {
            for val in map.values_mut() {
                sanitize_value(val);
            }
        }
        _ => {}
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingFile {
    pub recorded_at: String,
    #[serde(default)]
    pub statics: HashMap<String, Value>,
    pub frames: Vec<Value>,
    #[serde(default)]
    pub history: Vec<HistoryPoint>,
    #[serde(default)]
    pub flights: Vec<FlightRecord>,
}

#[derive(Debug, Clone)]
pub struct FlightRecorder {
    active: bool,
    started_at: Option<i64>,
    frames: Vec<Arc<Snapshot>>,
    max_frames: usize,
}

impl Default for FlightRecorder {
    fn default() -> Self {
        Self::new(7200)
    }
}

impl FlightRecorder {
    pub fn new(max_frames: usize) -> Self {
        Self {
            active: false,
            started_at: None,
            frames: Vec::new(),
            max_frames,
        }
    }

    pub fn start(&mut self, now_ms: i64) {
        if self.active {
            return;
        }
        self.frames.clear();
        self.active = true;
        self.started_at = Some(now_ms);
    }

    pub fn stop(&mut self) {
        self.active = false;
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub fn push(&mut self, snap: Snapshot) {
        if !self.active {
            return;
        }
        if self.frames.len() < self.max_frames {
            self.frames.push(Arc::new(snap));
        }
        if self.frames.len() >= self.max_frames {
            self.stop();
        }
    }

    pub fn status(&self, now_ms: i64) -> RecorderStatus {
        let duration_sec = match (self.started_at, self.frames.last()) {
            (Some(start), _) if self.active => now_ms.saturating_sub(start).max(0) as f64 / 1000.0,
            (Some(start), Some(last)) => last.t.saturating_sub(start).max(0) as f64 / 1000.0,
            _ => 0.0,
        };
        RecorderStatus {
            active: self.active,
            frames: self.frames.len(),
            started_at: self.started_at,
            duration_sec,
        }
    }

    /// Exports a demo.json-compatible deduplicated & sanitized recording bundle.
    pub fn export_bundle(
        &self,
        history: &[HistoryPoint],
        flights: &[FlightRecord],
    ) -> RecordingFile {
        let mut statics: HashMap<String, Value> = HashMap::new();
        let mut lookup: HashMap<String, String> = HashMap::new();
        let mut next_id = 0usize;

        let mut intern = |prefix: &str, val: Value| -> Value {
            if val.is_null() {
                return Value::Null;
            }
            let serialized = serde_json::to_string(&val).unwrap_or_default();
            if serialized.len() < 48 {
                return val;
            }
            if let Some(key) = lookup.get(&serialized) {
                return json!({ "$ref": key });
            }
            next_id += 1;
            let key = format!("{prefix}#{next_id}");
            lookup.insert(serialized, key.clone());
            statics.insert(key.clone(), val);
            json!({ "$ref": key })
        };

        let mut out_frames = Vec::with_capacity(self.frames.len());
        for snap in &self.frames {
            let mut v = serde_json::to_value(snap.as_ref()).unwrap_or(Value::Null);
            sanitize_value(&mut v);
            if let Some(obj) = v.as_object_mut() {
                if let Some(Value::Array(models)) = obj.get_mut("models") {
                    for m in models {
                        if let Some(mo) = m.as_object_mut()
                            && let Some(show) = mo.remove("show")
                        {
                            mo.insert("show".into(), intern("show", show));
                        }
                    }
                }
                if let Some(Value::Array(runners)) = obj.get_mut("runners") {
                    for r in runners {
                        if let Some(ro) = r.as_object_mut() {
                            for field in ["cmd", "flags", "props", "meta", "load", "recentTasks"] {
                                if let Some(fv) = ro.remove(field) {
                                    ro.insert(field.into(), intern(field, fv));
                                }
                            }
                        }
                    }
                }
                if let Some(Value::Object(win)) = obj.get_mut("win")
                    && let Some(Value::Array(procs)) = win.get_mut("procs")
                {
                    for p in procs {
                        if let Some(po) = p.as_object_mut()
                            && let Some(cmd) = po.remove("cmd")
                        {
                            po.insert("cmd".into(), intern("cmd", cmd));
                        }
                    }
                }
            }
            out_frames.push(v);
        }

        RecordingFile {
            recorded_at: Utc::now().to_rfc3339(),
            statics,
            frames: out_frames,
            history: history.to_vec(),
            flights: flights.to_vec(),
        }
    }

    pub fn save_to_file(
        &self,
        path: &Path,
        history: &[HistoryPoint],
        flights: &[FlightRecord],
    ) -> Result<usize> {
        anyhow::ensure!(
            !self.frames.is_empty(),
            "the recorder has not captured any frames"
        );
        let bundle = self.export_bundle(history, flights);
        let frames = bundle.frames.len();
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent)?;
        let mut pending = tempfile::NamedTempFile::new_in(parent)?;
        {
            let mut writer = BufWriter::new(pending.as_file_mut());
            serde_json::to_writer(&mut writer, &bundle)?;
            writer.flush()?;
        }
        pending
            .persist(path)
            .with_context(|| format!("failed to replace recording at {}", path.display()))?;
        Ok(frames)
    }
}

/// Loaded recording with all `$ref` static objects resolved, ready for live replay.
#[derive(Debug, Clone)]
pub struct LoadedRecording {
    pub recorded_at: String,
    pub frames: Vec<Snapshot>,
    pub history: Vec<HistoryPoint>,
    pub flights: Vec<FlightRecord>,
}

// A malformed optional extension should not make an otherwise usable legacy
// recording unreadable, and must not supply fabricated per-request counters.
fn check_evidence(
    drafts: &mut Option<DraftStats>,
    decoded: Option<u64>,
    port: Option<u16>,
    task: Option<i64>,
    slot: Option<i64>,
    cancelled: bool,
) {
    let Some(evidence) = drafts else { return };
    if cancelled {
        *evidence = DraftStats::missing("cancelled", "cancelled_request");
    } else if !evidence.is_consistent(decoded) {
        *evidence = DraftStats::missing("invalid", "invalid_recorded_counters");
    } else if evidence.port.zip(port).is_some_and(|(a, b)| a != b)
        || evidence.task_id.zip(task).is_some_and(|(a, b)| a != b)
        || evidence.slot_id.zip(slot).is_some_and(|(a, b)| a != b)
    {
        *evidence = DraftStats::missing("ambiguous", "recording_identity_mismatch");
    }
}

impl LoadedRecording {
    pub fn from_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read recording file: {}", path.display()))?;
        let mut rec: RecordingFile = serde_json::from_str(&raw)
            .with_context(|| format!("invalid recording JSON: {}", path.display()))?;

        for flight in &mut rec.flights {
            check_evidence(
                &mut flight.drafts,
                flight.decoded,
                flight.port,
                None,
                None,
                matches!(
                    flight.done_reason.as_deref(),
                    Some("cancelled" | "canceled")
                ),
            );
        }
        let mut frames = Vec::with_capacity(rec.frames.len());
        for (idx, mut fv) in rec.frames.into_iter().enumerate() {
            resolve_refs(&mut fv, &rec.statics, 0, &mut 250_000)
                .with_context(|| format!("failed to resolve statics in frame {}", idx + 1))?;
            let mut snap: Snapshot =
                serde_json::from_value(fv).context("failed to decode frame into Snapshot")?;
            for sortie in &mut snap.sorties {
                check_evidence(
                    &mut sortie.drafts,
                    Some(sortie.decoded),
                    Some(sortie.port),
                    sortie.task_id,
                    sortie.slot_id,
                    sortie.cancelled == Some(true),
                );
            }
            for runner in &mut snap.runners {
                for task in runner.recent_tasks.iter_mut().chain(runner.task.iter_mut()) {
                    check_evidence(
                        &mut task.drafts,
                        task.tg_tokens,
                        Some(runner.port),
                        Some(task.id),
                        task.slot_id,
                        task.cancelled == Some(true),
                    );
                }
            }
            frames.push(snap);
        }
        anyhow::ensure!(!frames.is_empty(), "recording contains zero frames");
        frames.sort_by_key(|frame| frame.t);

        Ok(Self {
            recorded_at: rec.recorded_at,
            frames,
            history: rec.history,
            flights: rec.flights,
        })
    }

    pub fn duration_ms(&self) -> i64 {
        let first = self.frames.first().map(|f| f.t).unwrap_or(0);
        let last = self.frames.last().map(|f| f.t).unwrap_or(first);
        last.saturating_sub(first).max(1000).saturating_add(1000)
    }

    /// Returns a wall-clock shifted copy of frame `idx` by offset `off_ms`.
    pub fn shifted_frame(&self, idx: usize, off_ms: i64) -> Snapshot {
        let mut s = self.frames[idx].clone();
        let shift = |t: &mut i64| *t = t.saturating_add(off_ms);
        shift(&mut s.t);
        shift(&mut s.link.since);
        shift(&mut s.energy.t);
        if let Some(win) = &mut s.win {
            shift(&mut win.t);
            for p in &mut win.procs {
                shift_iso(&mut p.started, off_ms);
            }
        }
        if let Some(h) = &mut s.hist {
            shift(&mut h.t);
        }
        for g in &mut s.gpus {
            shift(&mut g.t);
        }
        for so in &mut s.sorties {
            shift(&mut so.start);
            shift(&mut so.end);
        }
        for r in &mut s.runners {
            for task in r.recent_tasks.iter_mut().chain(r.task.iter_mut()) {
                if let Some(t) = &mut task.observed_at {
                    shift(t);
                }
                if let Some(t) = &mut task.finished_observed_at {
                    shift(t);
                }
            }
            if let Some(so) = &mut r.sortie {
                shift(&mut so.t0);
                if let Some(tf) = &mut so.t_first {
                    shift(tf);
                }
            }
            if let Some(l) = &mut r.load
                && let Some(st) = &mut l.started_at
            {
                shift(st);
            }
        }
        for m in &mut s.models {
            if let Some(obj) = m.as_object_mut()
                && let Some(Value::String(exp)) = obj.get_mut("expires_at")
            {
                let mut opt = Some(exp.clone());
                shift_iso(&mut opt, off_ms);
                if let Some(new_exp) = opt {
                    *exp = new_exp;
                }
            }
        }
        s
    }
}

fn shift_iso(opt: &mut Option<String>, off_ms: i64) {
    if let Some(s) = opt
        && let Ok(dt) = DateTime::parse_from_rfc3339(s)
        && let Some(offset) = chrono::Duration::try_milliseconds(off_ms)
        && let Some(shifted) = dt.with_timezone(&Utc).checked_add_signed(offset)
    {
        *s = shifted.to_rfc3339();
    }
}

fn resolve_refs(
    val: &mut Value,
    statics: &HashMap<String, Value>,
    depth: usize,
    remaining: &mut usize,
) -> Result<()> {
    anyhow::ensure!(
        depth < 128 && *remaining > 0,
        "recording frame exceeds reference expansion limits"
    );
    *remaining -= 1;
    match val {
        Value::Object(map) => {
            if map.len() == 1
                && let Some(Value::String(key)) = map.get("$ref")
            {
                let target = statics
                    .get(key)
                    .with_context(|| format!("unknown static reference {key}"))?;
                val.clone_from(target);
                return resolve_refs(val, statics, depth + 1, remaining);
            }
            for child in map.values_mut() {
                resolve_refs(child, statics, depth + 1, remaining)?;
            }
        }
        Value::Array(arr) => {
            for item in arr {
                resolve_refs(item, statics, depth + 1, remaining)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn summarize_recording(path: &Path) -> Result<Value> {
    let loaded = LoadedRecording::from_file(path)?;
    let dur_s = loaded.duration_ms() as f64 / 1000.0;
    let mut models: Vec<String> = Vec::new();
    let mut gpus: Vec<String> = Vec::new();
    let mut cpu: Option<String> = None;
    let mut peak_tps = 0.0f64;

    for f in &loaded.frames {
        for m in &f.models {
            if let Some(name) = m.get("name").and_then(|v| v.as_str())
                && !models.contains(&name.to_string())
            {
                models.push(name.to_string());
            }
        }
        for g in &f.gpus {
            if let Some(name) = &g.name
                && !gpus.contains(name)
            {
                gpus.push(name.clone());
            }
        }
        if cpu.is_none()
            && let Some(w) = &f.win
        {
            cpu = w.cpu.name.clone();
        }
        for r in &f.runners {
            if r.rate > peak_tps {
                peak_tps = r.rate;
            }
        }
    }

    let mut summary = Map::new();
    summary.insert("recordedAt".into(), json!(loaded.recorded_at));
    summary.insert("frames".into(), json!(loaded.frames.len()));
    summary.insert("historyPoints".into(), json!(loaded.history.len()));
    summary.insert("flights".into(), json!(loaded.flights.len()));
    summary.insert("durationSec".into(), json!((dur_s * 10.0).round() / 10.0));
    summary.insert(
        "peakDecodeTps".into(),
        json!((peak_tps * 100.0).round() / 100.0),
    );
    summary.insert("models".into(), json!(models));
    summary.insert("gpus".into(), json!(gpus));
    summary.insert("cpu".into(), json!(cpu));
    Ok(Value::Object(summary))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_windows_mac_and_linux_paths() {
        assert_eq!(
            sanitize_string(r"C:\Users\Alice\AppData\Local\Ollama\server.log"),
            r"C:\Users\you\AppData\Local\Ollama\server.log"
        );
        assert_eq!(
            sanitize_string("/Users/alice/.ollama/models/blobs/sha256-abc"),
            "/Users/you/.ollama/models/blobs/sha256-abc"
        );
        assert_eq!(
            sanitize_string("/home/bob/.ollama/logs/server.log"),
            "/home/you/.ollama/logs/server.log"
        );
    }

    #[test]
    fn loads_repo_demo_json_seamlessly() {
        let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("demo/demo.json");
        let loaded = LoadedRecording::from_file(&demo).expect("demo.json parses cleanly");
        assert!(loaded.frames.len() >= 50);
        assert!(!loaded.history.is_empty());
        assert!(!loaded.flights.is_empty());
        // Verify $ref statics were resolved into concrete LoadInfo
        let has_load = loaded
            .frames
            .iter()
            .flat_map(|f| f.runners.iter())
            .any(|r| r.load.as_ref().and_then(|l| l.layers_total).is_some());
        assert!(has_load);
    }

    #[test]
    fn resolves_refs_and_rejects_missing_or_recursive_statics() {
        let statics = HashMap::from([
            ("valid".into(), json!(["resolved"])),
            ("loop".into(), json!({ "$ref": "loop" })),
        ]);
        let mut valid = json!({ "$ref": "valid" });
        resolve_refs(&mut valid, &statics, 0, &mut 256).unwrap();
        assert_eq!(valid, json!(["resolved"]));
        for invalid in ["missing", "loop"] {
            assert!(resolve_refs(&mut json!({ "$ref": invalid }), &statics, 0, &mut 256).is_err());
        }
    }

    #[test]
    fn repeated_start_keeps_the_active_recording_and_cap_stops_it() {
        let mut recorder = FlightRecorder::new(2);
        recorder.start(1000);
        recorder.push(Snapshot {
            t: 1250,
            ..Default::default()
        });
        recorder.start(1400);
        recorder.push(Snapshot {
            t: 1500,
            ..Default::default()
        });
        assert_eq!(recorder.frame_count(), 2);
        assert!(!recorder.is_active());
        assert_eq!(recorder.status(5000).duration_sec, 0.5);
    }
}
