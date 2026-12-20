//! In-process FIFO queue, exclusive host lease, bounded local checkpoints.
#[cfg(test)]
mod tests;
use super::{
    Config,
    catalog::Catalog,
    now,
    schedule::Schedule,
    sensors::Sensors,
    store::{self, Store},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, watch};

#[derive(Clone, Copy, PartialEq)]
enum Signal {
    Running,
    Pause,
    Cancel,
}

pub struct Lab {
    pub(crate) store: Store,
    base: String,
    exe: Option<PathBuf>,
    library: Option<PathBuf>,
    jobs: Mutex<HashMap<String, watch::Sender<Signal>>>,
    queue: Semaphore,
}
impl Lab {
    pub fn new(root: PathBuf, base: String) -> Arc<Self> {
        Self::with_runtime(root, base, None, None)
    }
    pub fn with_runtime(
        root: PathBuf,
        base: String,
        exe: Option<PathBuf>,
        library: Option<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store: Store::new(root.join("experiments-v1")),
            base,
            exe,
            library,
            jobs: Mutex::default(),
            queue: Semaphore::new(1),
        })
    }

    pub async fn capabilities(&self) -> Value {
        match Catalog::discover(
            &self.base,
            None,
            self.exe.as_deref(),
            self.library.as_deref(),
        )
        .await
        {
            Ok(host) => host.capabilities(),
            Err(e) => {
                json!({"enabled":false,"reason":e.to_string(),"models":[],"features":[],"tasks":super::tasks::catalog()})
            }
        }
    }

    pub fn submit(self: &Arc<Self>, c: &Config) -> Result<Value> {
        c.validate()?;
        let mut active = self.jobs.lock().unwrap();
        ensure!(active.len() < 16, "The queue is full");
        let id = self.store.create(c, None)?;
        self.enqueue(&id, &mut active)?;
        self.store.header(&id)
    }

    fn enqueue(
        self: &Arc<Self>,
        id: &str,
        active: &mut HashMap<String, watch::Sender<Signal>>,
    ) -> Result<()> {
        let permit = self.store.control_lease(id)?;
        let (tx, mut rx) = watch::channel(Signal::Running);
        {
            ensure!(active.len() < 16, "The queue is full");
            ensure!(!active.contains_key(id), "Already active");
            self.store.patch(id, |v| {
                v["status"] = json!("queued");
                v["error"] = Value::Null;
                v["progress"]["stage"] = json!("queued");
            })?;
            active.insert(id.to_string(), tx);
        }
        let lab = self.clone();
        let id = id.to_owned();
        tokio::spawn(async move {
            let running = std::sync::OnceLock::new();
            let run = lab.worker(&id, &running);
            let outcome = tokio::select! {
                biased;
                _=rx.changed()=>{
                    if *rx.borrow()==Signal::Pause{Ok("paused")}else{Ok("cancelled")}
                },
                v=run=>v,
            };
            let (status, error) = match outcome {
                Ok(status) => (status, None),
                Err(e) => {
                    let msg = e.to_string();
                    let safety = msg.starts_with("Safety stop")
                        || msg.contains("RAM safety reserve")
                        || msg.contains("budget reached")
                        || msg.contains("exceeds study limit");
                    let status = if safety {
                        "stopped"
                    } else if msg == "Checkpoint write interrupted" {
                        "interrupted"
                    } else {
                        "failed"
                    };
                    (status, Some(msg))
                }
            };
            let data = lab.store.rows(&id);
            let count = data.as_ref().map_or(0, Vec::len);
            let coverage = super::analysis::coverage(data.as_deref().unwrap_or_default());
            let quality = if count == 0 {
                "no_samples"
            } else if status != "completed" || coverage["complete"] != true {
                "partial"
            } else {
                "measured"
            };
            let mut active = lab.jobs.lock().unwrap();
            let saved = lab.store.patch(&id, |v| {
                if let Some((start, past)) = running.get() {
                    v["progress"]["elapsed_s"] = json!(past + start.elapsed().as_secs_f64());
                }
                v["status"] = json!(status);
                v["error"] = json!(error);
                v["progress"]["stage"] = json!(status);
                v["progress"]["done"] = json!(count);
                v["progress"]["eta_s"] = Value::Null;
                if status == "completed" {
                    v["progress"]["total"] = json!(count);
                }
                v["data_quality"] = json!(quality);
                v["coverage"] = coverage;
                if status != "completed" {
                    let event = json!({
                        "time": now(), "status": status, "error": error,
                        "task": v["progress"]["current_task"], "arm": v["progress"]["arm"],
                        "model": v["progress"]["current_model"], "batch_id": v["progress"]["batch_id"],
                    });
                    if !v["events"].is_array() {
                        v["events"] = json!([]);
                    }
                    let events = v["events"].as_array_mut().unwrap();
                    if events.len() >= 64 {
                        events.remove(0);
                    }
                    events.push(event);
                }
            });
            if saved.is_err() {
                tracing::error!(study=%id,"Could not persist final experiment state");
            }
            active.remove(&id);
            drop(permit);
        });
        Ok(())
    }

    async fn worker(
        &self,
        id: &str,
        running: &std::sync::OnceLock<(Instant, f64)>,
    ) -> Result<&'static str> {
        let _queue = self.queue.acquire().await?;
        // One experiment at a time across web, CLI and Desktop HUD processes.
        let dir = crate::cli::default_data_dir();
        std::fs::create_dir_all(&dir)?;
        let _host = loop {
            match store::lease(&dir.join("lab-runner.lock")) {
                Ok(f) => break f,
                Err(err)
                    if err.downcast_ref::<std::io::Error>().is_some_and(|e| {
                        e.kind() == std::io::ErrorKind::WouldBlock
                            || (cfg!(windows) && e.raw_os_error() == Some(32))
                    }) =>
                {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Err(_) => bail!("Unable to lock the local experiment engine"),
            }
        };
        self.store.admit_writer(id)?;
        let meta = self.store.meta(id)?;
        let c: Config = serde_json::from_value(meta["config"].clone())?;
        c.validate()?;
        let elapsed = meta["progress"]["elapsed_s"].as_f64().unwrap_or_default();
        let budget = (c.budget_s as f64 - elapsed).max(0.);
        let started = Instant::now();
        let _ = running.set((started, elapsed));
        self.store.patch(id, |v| {
            v["status"] = json!("running");
            v["progress"]["stage"] = json!("checking");
        })?;
        let sensors = Sensors::new(c.memory_limit_mib);
        let run = async {
            let cat = Catalog::discover(
                &self.base,
                Some(&c.models),
                self.exe.as_deref(),
                self.library.as_deref(),
            )
            .await?;
            cat.check(&c)?;
            if meta["hardware"].is_object() {
                cat.matches(&meta)?;
            } else {
                self.store.patch(id, |v| {
                    v["hardware"] = cat.hardware.clone();
                    v["ollama_version"] = json!(cat.ollama_version);
                    v["model_info"] = json!(cat.model_info);
                    v["backend_version"] = json!(cat.backend_version);
                    v["features"] = json!(cat.features);
                })?;
            }
            let records = self.store.rows(id)?;
            let seen = records
                .iter()
                .filter_map(|r| r["id"].as_str().map(String::from))
                .collect();
            let mut schedule = Schedule {
                id,
                store: &self.store,
                catalog: &cat,
                sensors: &sensors,
                started,
                elapsed,
                records,
                pending: vec![],
                seen,
                total: c.request_count(),
                segment_id: format!("{:016x}", rand::random::<u64>()),
            };
            schedule.execute(&c).await?;
            ensure!(
                !schedule.records.is_empty()
                    && schedule.records.iter().any(|r| r["status"] == "ok"),
                "All requests failed"
            );
            Ok::<_, anyhow::Error>("completed")
        };
        let guard = async {
            let mut checkpoint = Instant::now();
            loop {
                tokio::time::sleep(Duration::from_millis(160)).await;
                if let Some(reason) = sensors.stop_reason() {
                    bail!("Safety stop: {reason}");
                }
                if checkpoint.elapsed() >= Duration::from_secs(3) {
                    self.store.patch(id, |v| {
                        v["progress"]["elapsed_s"] =
                            json!(elapsed + started.elapsed().as_secs_f64())
                    })?;
                    checkpoint = Instant::now();
                }
            }
        };
        let result = tokio::select! {
            biased;
            _=tokio::time::sleep(Duration::from_secs_f64(budget))=>Err(anyhow::anyhow!("Study time budget reached")),
            aborted=guard=>aborted,
            outcome=run=>outcome,
        };
        self.store.patch(id, |v| {
            v["progress"]["elapsed_s"] = json!(elapsed + started.elapsed().as_secs_f64())
        })?;
        result
    }

    pub fn action(self: &Arc<Self>, id: &str, body: &Value) -> Result<Value> {
        let h = self.store.header(id)?;
        let status = h["status"].as_str().unwrap_or_default();
        let threshold = body["threshold_pct"]
            .as_f64()
            .or_else(|| h["threshold_pct"].as_f64())
            .unwrap_or(10.);
        ensure!(
            (0.0..=100.0).contains(&threshold),
            "Threshold must be 0–100%"
        );
        match body["action"].as_str().context("Missing action")? {
            "pause" | "cancel" => {
                let signal = if body["action"] == "pause" {
                    Signal::Pause
                } else {
                    Signal::Cancel
                };
                if let Some(tx) = self.jobs.lock().unwrap().get(id) {
                    tx.send(signal).context("Study has finished")?;
                } else if signal == Signal::Cancel && matches!(status, "paused" | "interrupted") {
                    let _lease = self.store.control_lease(id)?;
                    self.store.patch(id, |v| {
                        v["status"] = json!("cancelled");
                        v["progress"]["stage"] = json!("cancelled");
                    })?;
                } else {
                    bail!("Study not running in this HUD");
                }
            }
            "resume" => {
                ensure!(
                    matches!(status, "paused" | "interrupted"),
                    "Study is not resumable"
                );
                self.enqueue(id, &mut self.jobs.lock().unwrap())?;
            }
            "favorite" => self
                .store
                .patch(id, |v| v["favorite"] = json!(v["favorite"] != true))?,
            "baseline" => self.store.set_baseline(id, threshold)?,
            "edit" => {
                for (key, max) in [("name", 320), ("notes", 8192), ("description", 4096)] {
                    if let Some(s) = body.get(key) {
                        ensure!(
                            s.as_str().is_some_and(
                                |s| s.len() <= max && (key != "name" || !s.trim().is_empty())
                            ),
                            "Invalid {key}"
                        );
                    }
                }
                self.store.patch(id, |v| {
                    for key in ["name", "notes", "description"] {
                        if let Some(s) = body.get(key) {
                            v[key] = s.clone();
                            v["config"][key] = s.clone();
                            if let Some(profiles) =
                                v.get_mut("tuning_configs").and_then(Value::as_array_mut)
                            {
                                for p in profiles {
                                    p[key] = s.clone();
                                }
                            }
                        }
                    }
                    v["threshold_pct"] = json!(threshold);
                })?;
                if h["baseline"] == true {
                    self.store.update_threshold(id, threshold)?;
                }
            }
            _ => bail!("Unsupported action"),
        }
        self.store.header(id)
    }
    pub fn cancel_all(&self) {
        for tx in self.jobs.lock().unwrap().values() {
            let _ = tx.send(Signal::Pause);
        }
    }
    pub fn has_jobs(&self) -> bool {
        !self.jobs.lock().unwrap().is_empty()
    }
    pub fn owned(&self, id: &str) -> bool {
        self.jobs.lock().unwrap().contains_key(id)
    }
}
