use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::models::{FlightRecord, HistoryPoint, RecorderStatus, Snapshot};

static WIN_USER_RX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)([A-Z]:\\Users\\)[^\\]+").unwrap());
static MAC_USER_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(/Users/)[^/\s]+").unwrap());
static LINUX_USER_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(/home/)[^/\s]+").unwrap());

/// Replaces local usernames inside paths so exported recordings are privacy-safe.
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

#[derive(Debug, Default)]
pub struct FlightRecorder {
    active: bool,
    started_at: Option<i64>,
    frames: Vec<Snapshot>,
    max_frames: usize,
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

    pub fn push(&mut self, snap: Snapshot) {
        if !self.active {
            return;
        }
        if self.frames.len() < self.max_frames {
            self.frames.push(snap);
        }
    }

    pub fn status(&self, now_ms: i64) -> RecorderStatus {
        let duration_sec = match (self.started_at, self.frames.last()) {
            (Some(start), _) if self.active => ((now_ms - start).max(0) as f64) / 1000.0,
            (Some(start), Some(last)) => ((last.t - start).max(0) as f64) / 1000.0,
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

        let mut intern = |prefix: &str, mut val: Value| -> Value {
            if val.is_null() {
                return Value::Null;
            }
            sanitize_value(&mut val);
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
            let mut v = serde_json::to_value(snap).unwrap_or(Value::Null);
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
                            for field in ["cmd", "flags", "props", "meta", "load"] {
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
        let bundle = self.export_bundle(history, flights);
        let frames = bundle.frames.len();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string(&bundle)?;
        std::fs::write(path, json)?;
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

impl LoadedRecording {
    pub fn from_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read recording file: {}", path.display()))?;
        let rec: RecordingFile = serde_json::from_str(&raw)
            .with_context(|| format!("invalid recording JSON: {}", path.display()))?;

        let mut frames = Vec::with_capacity(rec.frames.len());
        for mut fv in rec.frames {
            resolve_refs(&mut fv, &rec.statics);
            let snap: Snapshot =
                serde_json::from_value(fv).context("failed to decode frame into Snapshot")?;
            frames.push(snap);
        }
        anyhow::ensure!(!frames.is_empty(), "recording contains zero frames");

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
        (last - first).max(1000) + 1000
    }

    /// Returns a wall-clock shifted copy of frame `idx` by offset `off_ms`.
    pub fn shifted_frame(&self, idx: usize, off_ms: i64) -> Snapshot {
        let mut s = self.frames[idx].clone();
        s.t += off_ms;
        s.link.since += off_ms;
        s.energy.t += off_ms;
        if let Some(win) = &mut s.win {
            win.t += off_ms;
            for p in &mut win.procs {
                shift_iso(&mut p.started, off_ms);
            }
        }
        if let Some(h) = &mut s.hist {
            h.t += off_ms;
        }
        for g in &mut s.gpus {
            g.t += off_ms;
        }
        for so in &mut s.sorties {
            so.start += off_ms;
            so.end += off_ms;
        }
        for r in &mut s.runners {
            if let Some(so) = &mut r.sortie {
                so.t0 += off_ms;
                if let Some(tf) = &mut so.t_first {
                    *tf += off_ms;
                }
            }
            if let Some(l) = &mut r.load
                && let Some(st) = &mut l.started_at
            {
                *st += off_ms;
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
    {
        let shifted = dt.with_timezone(&Utc) + chrono::Duration::milliseconds(off_ms);
        *s = shifted.to_rfc3339();
    }
}

fn resolve_refs(val: &mut Value, statics: &HashMap<String, Value>) {
    match val {
        Value::Object(map) => {
            if map.len() == 1
                && let Some(Value::String(key)) = map.get("$ref")
                && let Some(target) = statics.get(key)
            {
                *val = target.clone();
                resolve_refs(val, statics);
                return;
            }
            let keys: Vec<String> = map.keys().cloned().collect();
            for k in keys {
                if let Some(child) = map.get_mut(&k) {
                    resolve_refs(child, statics);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                resolve_refs(item, statics);
            }
        }
        _ => {}
    }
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
}
