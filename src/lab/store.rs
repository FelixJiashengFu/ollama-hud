//! One small index record per study plus a bounded, append-only journal of
//! complete batches. A truncated tail cannot turn a half-written pair into data.
use super::{
    analysis,
    config::{Config, MAX_ROWS},
    fingerprint, now, tasks, tuning,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const MAX_STUDIES: usize = 256;
const MAX_JOURNAL: u64 = 32 * 1024 * 1024;
const MAX_TOTAL: u64 = 512 * 1024 * 1024;
const MAX_META: u64 = 2 * 1024 * 1024;
const MAX_BATCH: usize = 2 * 1024 * 1024;
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
fn busy(status: &Value) -> bool {
    status == "queued" || status == "running"
}

fn read_json(path: &Path) -> Result<Value> {
    ensure!(
        fs::metadata(path)?.len() <= MAX_META,
        "Study metadata too large"
    );
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
fn write_json(path: &Path, value: &Value) -> Result<()> {
    let dir = path.parent().context("No study directory")?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut file, value)?;
    ensure!(
        file.as_file().metadata()?.len() <= MAX_META,
        "Study metadata too large"
    );
    file.as_file().sync_data()?;
    // On Windows, an indexer or a reader briefly holding a handle without
    // FILE_SHARE_DELETE can deny replacement. Close the writer first, then
    // retry the *same* complete file. Never truncate the previous checkpoint.
    let mut pending = file.into_temp_path();
    let mut delays = [8, 16, 32, 64, 128, 256, 512, 768].into_iter();
    loop {
        match pending.persist(path) {
            Ok(()) => return Ok(()),
            Err(err) => {
                if cfg!(windows)
                    && matches!(err.error.raw_os_error(), Some(5 | 32 | 33))
                    && let Some(ms) = delays.next()
                {
                    pending = err.path;
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                    continue;
                }
                return Err(err.error).context("Checkpoint write interrupted");
            }
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn retries_atomic_replace_while_a_reader_denies_deletion() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meta.json");
    write_json(&path, &json!({"done":1})).unwrap();
    let reader = OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .open(&path)
        .unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(80));
        drop(reader);
    });
    write_json(&path, &json!({"done":2})).unwrap();
    release.join().unwrap();
    assert_eq!(read_json(&path).unwrap()["done"], 2);
}

/// Kernel-managed leases cannot be left behind by a crashed process. Only
/// the handle carries the lock, never the existence of an old lock file.
pub fn lease(path: &Path) -> Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(0);
    }
    let file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: file owns a live descriptor until the returned lease drops.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(file)
}

#[derive(PartialEq)]
struct Revision {
    length: u64,
    modified: std::time::SystemTime,
    key: (u64, u64),
}

#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
    gate: Arc<Mutex<()>>,
    headers: Arc<Mutex<HashMap<String, (Revision, Value)>>>,
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            gate: Arc::default(),
            headers: Arc::default(),
        }
    }
    pub fn dir(&self, id: &str) -> Result<PathBuf> {
        ensure!(valid_id(id), "Invalid study ID");
        let d = self.root.join(id);
        let m = d.symlink_metadata().context("Unknown study")?;
        ensure!(m.is_dir() && !m.is_symlink(), "Invalid study directory");
        Ok(d)
    }
    pub fn control_lease(&self, id: &str) -> Result<File> {
        lease(&self.dir(id)?.join("active.lock"))
            .context("This experiment is active in another client")
    }
    fn init(&self) -> Result<()> {
        fs::create_dir_all(&self.root)?;
        Ok(())
    }
    fn space(&self) -> Result<(usize, u64)> {
        let mut n = 0;
        let mut bytes = 0;
        for item in fs::read_dir(&self.root)? {
            let entry = item?;
            if !entry.file_type()?.is_dir() || !valid_id(&entry.file_name().to_string_lossy()) {
                continue;
            }
            n += 1;
            for file in ["meta.json", "batches.jsonl"] {
                bytes += entry.path().join(file).metadata().map_or(0, |m| m.len());
            }
        }
        Ok((n, bytes))
    }
    fn reserve(&self) -> Result<File> {
        for _ in 0..40 {
            if let Ok(lock) = lease(&self.root.join("capacity.lock")) {
                return Ok(lock);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        anyhow::bail!("Local storage is busy, retry shortly")
    }

    // The caller holds the system-wide execution lease. Reserve the full
    // possible growth of that one writer before launching a model. Imports
    // reserve their own budget plus a concurrent writer in create().
    pub fn admit_writer(&self, id: &str) -> Result<()> {
        let _quota = self.reserve()?;
        let size = self
            .dir(id)?
            .join("batches.jsonl")
            .metadata()
            .map_or(0, |m| m.len());
        ensure!(
            self.space()?.1.saturating_sub(size) + MAX_JOURNAL + MAX_META <= MAX_TOTAL,
            "Local storage budget reached"
        );
        Ok(())
    }

    pub fn create(&self, c: &Config, incoming: Option<&Value>) -> Result<String> {
        c.validate()?;
        self.init()?;
        let _guard = self.gate.lock().unwrap();
        let _quota = self.reserve()?;
        let (n, bytes) = self.space()?;
        ensure!(
            n < MAX_STUDIES
                && bytes
                    + MAX_JOURNAL
                    + 2 * MAX_META
                    + if incoming.is_some() { MAX_JOURNAL } else { 0 }
                    <= MAX_TOTAL,
            "Local history limit reached. Export and archive older experiments before starting another"
        );
        let id = format!("{:032x}", rand::random::<u128>());
        let tasks = Value::Array(tasks::select(&c.workloads));
        let mut meta = json!({"schema_version":1,"id":id,"name":c.name,"description":c.description,"notes":c.notes,
            "favorite":false,"created_at":now(),"updated_at":now(),"mode":c.mode,"models":c.models,"config":c,
            "status":"queued","error":null,"progress":{"done":0,"total":c.request_count(),"elapsed_s":0,"eta_s":null,"stage":"queued"},
            "hud_version":env!("CARGO_PKG_VERSION"),"tasks":tasks,"task_hash":fingerprint(tasks.to_string().as_bytes()),
            "data_quality":"pending","threshold_pct":10.0});
        let pending = tempfile::Builder::new()
            .prefix(".new-")
            .tempdir_in(&self.root)?;
        if let Some(archive) = incoming {
            let rows = validate_import(archive, c)?;
            for key in [
                "hardware",
                "model_info",
                "ollama_version",
                "backend_version",
                "hud_version",
                "created_at",
                "tasks",
                "task_hash",
                "tuning_configs",
                "events",
                "error",
                "features",
            ] {
                if let Some(v) = archive.get(key) {
                    meta[key] = v.clone();
                }
            }
            meta["status"] = json!("imported");
            meta["data_quality"] = json!("imported");
            meta["progress"] = json!({"done":rows.len(),"total":rows.len(),"elapsed_s":archive["progress"]["elapsed_s"],"stage":"imported"});
            // Preserve provenance across repeated imports. A non-final local
            // study cannot use stray source_* values to claim completion.
            for field in ["id", "status", "data_quality"] {
                let source = format!("source_{field}");
                meta[&source] = if archive["status"] == "imported" {
                    archive[&source].clone()
                } else {
                    archive[field].clone()
                };
            }
            meta["source_format"] = archive["source_format"].clone();
            meta["coverage"] = analysis::coverage(rows);
            // Imported progress is normalized above. Remember any original
            // shortfall across subsequent exports, separately from bad rows.
            let schedule_complete = archive["coverage"]["schedule_complete"] != false
                && ["done", "total"].iter().all(|key| {
                    archive["progress"]
                        .get(*key)
                        .is_none_or(|n| n == rows.len())
                })
                && match c.mode.as_str() {
                    "ab" | "compare" | "context" => rows.len() == c.request_count(),
                    "stress" => rows
                        .last()
                        .and_then(|r| r["stress_s"].as_f64())
                        .is_some_and(|s| s >= c.duration_s as f64),
                    _ => true,
                };
            meta["coverage"]["schedule_complete"] = json!(schedule_complete);
            if !schedule_complete {
                meta["coverage"]["complete"] = json!(false);
            }
            let mut bytes = Vec::new();
            for r in rows {
                serde_json::to_writer(&mut bytes, &[r])?;
                bytes.push(b'\n');
                ensure!(
                    bytes.len() <= MAX_JOURNAL as usize,
                    "Imported study too large"
                );
            }
            fs::write(pending.path().join("batches.jsonl"), bytes)?;
        }
        write_json(&pending.path().join("meta.json"), &meta)?;
        fs::rename(pending.path(), self.root.join(&id))?;
        Ok(id)
    }

    fn metadata(&self, id: &str) -> Result<Value> {
        let d = self.dir(id)?;
        let mut v = read_json(&d.join("meta.json"))?;
        ensure!(
            v["id"] == id && v["schema_version"] == 1,
            "Invalid study metadata"
        );
        if busy(&v["status"]) && lease(&d.join("active.lock")).is_ok() {
            v["status"] = json!("interrupted");
            v["progress"]["stage"] = json!("interrupted");
        }
        // Older imports kept the observed count as both done and total.
        // Recover the fixed schedule from their validated configuration.
        if v["status"] == "imported"
            && v["coverage"]["schedule_complete"].is_null()
            && matches!(v["mode"].as_str(), Some("ab" | "compare" | "context"))
        {
            let complete = serde_json::from_value::<Config>(v["config"].clone())
                .is_ok_and(|c| c.validate().is_ok() && v["progress"]["done"] == c.request_count());
            v["coverage"]["schedule_complete"] = json!(complete);
            if !complete {
                v["coverage"]["complete"] = json!(false);
            }
        }
        Ok(v)
    }
    fn mark_baseline(mut v: Value, id: &str, baseline: &Value) -> Value {
        v["baseline"] = json!(baseline["id"] == id);
        if v["baseline"] == true {
            v["threshold_pct"] = baseline["threshold_pct"].clone();
        }
        v
    }
    pub fn meta(&self, id: &str) -> Result<Value> {
        Ok(Self::mark_baseline(
            self.metadata(id)?,
            id,
            &self.baseline(),
        ))
    }

    pub fn header(&self, id: &str) -> Result<Value> {
        self.header_with(id, &self.baseline())
    }
    fn header_with(&self, id: &str, baseline: &Value) -> Result<Value> {
        let f = self.dir(id)?.join("meta.json").metadata()?;
        let stamp = Revision {
            length: f.len(),
            modified: f.modified()?,
            key: crate::drafts::file_key(&f),
        };
        if let Some((old, header)) = self.headers.lock().unwrap().get(id)
            && *old == stamp
        {
            return Ok(Self::mark_baseline(header.clone(), id, baseline));
        }
        let mut v = self.metadata(id)?;
        let map = v.as_object_mut().context("Invalid study metadata")?;
        for key in [
            "model_info",
            "tasks",
            "config",
            "hardware",
            "tuning_configs",
            "regression",
            "tuning",
            "events",
        ] {
            map.remove(key);
        }
        if !busy(&v["status"]) && v["status"] != "interrupted" {
            let mut cache = self.headers.lock().unwrap();
            if cache.len() >= MAX_STUDIES {
                cache.clear();
            }
            cache.insert(id.into(), (stamp, v.clone()));
        }
        Ok(Self::mark_baseline(v, id, baseline))
    }
    pub fn list(&self) -> Result<Vec<Value>> {
        if !self.root.exists() {
            return Ok(vec![]);
        }
        let mut headers = Vec::new();
        let baseline = self.baseline();
        for entry in fs::read_dir(&self.root)?.flatten() {
            let id = entry.file_name();
            let id = id.to_string_lossy();
            if valid_id(&id)
                && let Ok(header) = self.header_with(&id, &baseline)
            {
                headers.push(header);
            }
        }
        headers.sort_by(|a, b| b["updated_at"].as_str().cmp(&a["updated_at"].as_str()));
        Ok(headers)
    }
    pub fn patch(&self, id: &str, update: impl FnOnce(&mut Value)) -> Result<()> {
        let _guard = self.gate.lock().unwrap();
        let dir = self.dir(id)?;
        let _file =
            lease(&dir.join("write.lock")).context("Another HUD is updating this experiment")?;
        let path = dir.join("meta.json");
        let mut v = read_json(&path)?;
        update(&mut v);
        v["updated_at"] = json!(now());
        write_json(&path, &v)?;
        self.headers.lock().unwrap().remove(id);
        Ok(())
    }
    pub fn baseline(&self) -> Value {
        read_json(&self.root.join("baseline.json")).unwrap_or_default()
    }
    pub fn update_threshold(&self, id: &str, threshold: f64) -> Result<()> {
        ensure!(
            self.baseline()["id"] == id && (0.0..=100.0).contains(&threshold),
            "Invalid baseline"
        );
        write_json(
            &self.root.join("baseline.json"),
            &json!({"id":id,"threshold_pct":threshold}),
        )
    }
    pub fn set_baseline(&self, id: &str, threshold: f64) -> Result<()> {
        let h = self.header(id)?;
        ensure!(
            h["baseline"] == true
                || ((h["status"] == "completed" && h["data_quality"] == "measured"
                    || h["status"] == "imported"
                        && h["source_status"] == "completed"
                        && h["source_data_quality"] == "measured")
                    && h["coverage"]["complete"] != false
                    && h["progress"]["done"].as_u64().unwrap_or(0) > 0),
            "Choose a completed, verified baseline"
        );
        ensure!(
            (0.0..=100.0).contains(&threshold),
            "Threshold must be 0–100%"
        );
        let new = if h["baseline"] == true {
            Value::Null
        } else {
            json!({"id":id,"threshold_pct":threshold})
        };
        write_json(&self.root.join("baseline.json"), &new)
    }
    pub fn append(&self, id: &str, batch: &[Value]) -> Result<()> {
        let path = self.dir(id)?.join("batches.jsonl");
        let mut bytes = serde_json::to_vec(batch)?;
        ensure!(bytes.len() < MAX_BATCH, "Batch exceeds storage limit");
        bytes.push(b'\n');
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)?;
        let n = file.metadata()?.len();
        if n > 0 {
            // Recover only a torn final journal line. Leave all committed data intact.
            let tail = n.min(MAX_BATCH as u64);
            file.seek(SeekFrom::End(-1))?;
            let mut last = [0];
            file.read_exact(&mut last)?;
            if last[0] != b'\n' {
                file.seek(SeekFrom::Start(n - tail))?;
                let mut buf = vec![0; tail as usize];
                file.read_exact(&mut buf)?;
                let boundary = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1) as u64;
                ensure!(boundary != 0 || tail == n, "Corrupt journal tail");
                file.set_len(n - tail + boundary)?;
            }
        }
        ensure!(
            file.metadata()?.len() + bytes.len() as u64 <= MAX_JOURNAL,
            "Study journal reached its 32 MiB limit"
        );
        file.seek(SeekFrom::End(0))?;
        file.write_all(&bytes)?;
        file.sync_data()?;
        Ok(())
    }

    pub fn rows(&self, id: &str) -> Result<Vec<Value>> {
        let path = self.dir(id)?.join("batches.jsonl");
        if !path.is_file() {
            return Ok(vec![]);
        }
        let f = File::open(path)?;
        ensure!(
            f.metadata()?.len() <= MAX_JOURNAL,
            "Oversized study journal"
        );
        let mut reader = BufReader::new(f);
        let mut buf = Vec::new();
        let mut rows = Vec::new();
        while reader.read_until(b'\n', &mut buf)? > 0 {
            if !buf.ends_with(b"\n") {
                break;
            }
            ensure!(buf.len() <= MAX_BATCH, "Oversized study batch");
            let mut batch: Vec<Value> = serde_json::from_slice(&buf)?;
            ensure!(
                batch.len() <= 4 && rows.len() + batch.len() <= MAX_ROWS,
                "Oversized study"
            );
            rows.append(&mut batch);
            buf.clear();
        }
        Ok(rows)
    }

    pub fn load_raw(&self, id: &str) -> Result<Value> {
        let mut v = self.meta(id)?;
        let rows = self.rows(id)?;
        v["progress"]["done"] = json!(rows.len());
        v["records"] = Value::Array(rows);
        Ok(v)
    }
    pub fn detail(&self, id: &str) -> Result<Value> {
        let mut v = self.load_raw(id)?;
        v["summary"] = analysis::summarize(&v);
        let baseline = self.baseline();
        if let Some(other) = baseline["id"].as_str().filter(|s| *s != id)
            && let Ok(old) = self.load_raw(other)
        {
            v["regression"] =
                analysis::compare(&old, &v, baseline["threshold_pct"].as_f64().unwrap_or(10.));
        }
        if v["mode"] == "tune"
            && let (Ok(c), Ok(variants)) = (
                serde_json::from_value::<Config>(v["config"].clone()),
                serde_json::from_value::<Vec<Config>>(v["tuning_configs"].clone()),
            )
            && !variants.is_empty()
            && variants.len() <= 24
            && variants.iter().all(|p| p.validate().is_ok())
        {
            v["tuning"] = tuning::report(&c, &variants, v["records"].as_array().unwrap());
            finalize_advice(&mut v);
        }
        Ok(v)
    }
}

// Holdout rows can already be on disk while a job is still active, or after
// an interruption. Keep their descriptive scores but hide the action until
// the original study has finished. Ineligible search profiles are allowed.
fn finalize_advice(v: &mut Value) {
    if !analysis::finished(v) && v["tuning"]["verified"] == true {
        let report = &mut v["tuning"];
        report["verified"] = json!(false);
        report["recommended"] = Value::Null;
        report["command"] = Value::Null;
        report["best_score"] = report["default_score"].clone();
        report["reason"] = analysis::lang(
            "Only completed experiments can recommend a configuration.",
            "实验完成后才能推荐配置。",
        );
    }
}

#[test]
fn older_imports_recover_planned_count_without_rewriting_history() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::new(tmp.path().to_path_buf());
    let id = "0123456789abcdef0123456789abcdef";
    let dir = tmp.path().join(id);
    fs::create_dir(&dir).unwrap();
    let path = dir.join("meta.json");
    for count in [10, 12] {
        let old = json!({
            "id":id, "schema_version":1, "status":"imported", "mode":"ab",
            "source_status":"completed", "source_data_quality":"partial",
            "config":{"mode":"ab","models":["fixture"],"workloads":["copy"],
                      "contexts":[2048],"parallel":1,"repeats":6},
            "progress":{"done":count,"total":count}, "coverage":{"complete":false}
        });
        write_json(&path, &old).unwrap();
        let meta = store.metadata(id).unwrap();
        assert_eq!(meta["coverage"]["schedule_complete"], count == 12);
        assert_eq!(meta["coverage"]["complete"], false);
        assert_eq!(read_json(&path).unwrap(), old);
    }
}

#[test]
fn only_completed_studies_unlock_tuning_actions() {
    for (status, source, allowed) in [
        ("completed", "", true),
        ("imported", "completed", true),
        ("imported", "interrupted", false),
        ("imported", "", false),
        ("running", "", false),
        ("cancelled", "", false),
        ("paused", "", false),
        ("failed", "", false),
    ] {
        let mut study = json!({"status":status,"source_status":source,
            "tuning":{"verified":true,"recommended":{"ctx":2048},"command":"run",
            "best_score":42,"default_score":50,"validation_pairs":3}});
        finalize_advice(&mut study);
        let report = &study["tuning"];
        assert_eq!(report["verified"], allowed);
        assert_eq!(report["recommended"].is_object(), allowed);
        assert_eq!(report["command"].is_string(), allowed);
        assert_eq!(report["validation_pairs"], 3);
        assert_eq!(report["best_score"], if allowed { 42 } else { 50 });
    }
}

pub(super) fn validate_import<'a>(archive: &'a Value, c: &Config) -> Result<&'a [Value]> {
    ensure!(
        archive.get("source_ids").is_none(),
        "Import each original experiment separately"
    );
    if let Some(events) = archive.get("events") {
        ensure!(
            events.as_array().is_some_and(|a| a.len() <= 64
                && a.iter()
                    .all(|e| e.is_object() && e.to_string().len() <= 4096)),
            "Invalid interruption history"
        );
    }
    ensure!(
        archive["schema_version"] == 1
            && archive["hardware"].is_object()
            && archive["model_info"].is_array(),
        "Expected an exported Research Lab v1 study"
    );
    let rows = archive["records"]
        .as_array()
        .context("No imported records")?;
    ensure!(
        !rows.is_empty() && rows.len() <= MAX_ROWS,
        "Invalid imported sample count"
    );
    let mut ids = std::collections::HashSet::new();
    for r in rows {
        ensure!(
            r.is_object()
                && r["id"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 600 && ids.insert(s))
                && matches!(r["status"].as_str(), Some("ok" | "error" | "cancelled"))
                && c.models.iter().any(|m| r["model"] == *m)
                && c.workloads.iter().any(|w| r["workload"] == *w)
                && serde_json::to_vec(r)?.len() < MAX_BATCH / 2,
            "Invalid or duplicate study row"
        );
        if r["status"] == "ok" {
            ensure!(
                r["wall_ms"]
                    .as_f64()
                    .is_some_and(|v| v.is_finite() && v > 0. && v < 86_400_000.),
                "Invalid duration"
            );
        }
        let d = &r["drafts"];
        if !d.is_null() {
            let evidence: crate::drafts::DraftStats = serde_json::from_value(d.clone())?;
            ensure!(
                evidence.is_consistent(r["decoded"].as_u64()),
                "Inconsistent draft evidence"
            );
        }
        if d["status"] == "measured" {
            ensure!(
                d["accepted"]
                    .as_u64()
                    .zip(d["generated"].as_u64())
                    .is_some_and(|(a, p)| a <= p && p <= 100_000_000 && d["rejected"] == p - a),
                "Invalid draft counters"
            );
        }
    }
    Ok(rows)
}
