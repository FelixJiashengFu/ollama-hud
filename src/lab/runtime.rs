//! Warm, measure and release a single private runner at a time.
use super::{
    Config,
    catalog::{Catalog, client},
    evidence::{self, Interval},
    fingerprint,
    isolate::Isolate,
    sensors::Sensors,
    wire::Request,
};
use anyhow::{Context, Result, ensure};
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[cfg(test)]
mod observer_probe;

pub struct Session<'a> {
    log_cursor: u64,
    board_matches: bool,
    cfg: &'a Config,
    model: &'a Value,
    ctx: u32,
    on: bool,
    engine: Isolate,
    client: reqwest::Client,
    runner: u16,
    prior: String,
    observed: Value,
    issues: Vec<String>,
    load: Option<f64>,
    load_id: String,
    sensors: &'a Sensors,
}
fn stat_line(text: &str) -> String {
    text.lines()
        .rev()
        .find(|l| l.contains("#calls(b,g,a)"))
        .unwrap_or("")
        .to_owned()
}
fn runner_url(port: u16, route: &str) -> String {
    format!("http://127.0.0.1:{port}/{route}")
}
fn sampling_matches(p: &Value, c: &Config) -> bool {
    let near = |key: &str, want: f64| p[key].as_f64().is_some_and(|n| (n - want).abs() < 1e-5);
    p["seed"] == c.seed
        && p["n_predict"] == c.max_tokens
        && near("temperature", c.temperature)
        && p["top_k"] == 20
        && near("top_p", 0.95)
        && near("min_p", 0.)
        && near("repeat_penalty", 1.)
}
fn unique_slots(ids: &[i64], current: &[Value], width: usize) -> bool {
    ids.len() == width
        && ids.iter().collect::<std::collections::HashSet<_>>().len() == width
        && ids
            .iter()
            .all(|id| *id >= 0 && current.iter().any(|s| s["id"] == *id))
}
fn fresh_lanes(before: &Value, current: &[Value], width: usize) -> bool {
    let ids = current
        .iter()
        .filter_map(|s| s["id"].as_i64())
        .collect::<Vec<_>>();
    let jobs = current
        .iter()
        .filter_map(|s| s["id_task"].as_i64())
        .collect::<std::collections::HashSet<_>>();
    current.len() == width
        && unique_slots(&ids, current, width)
        && jobs.len() == width
        && jobs.iter().all(|j| *j >= 0)
        && before.as_array().is_some_and(|prior| {
            prior.len() == width
                && current.iter().all(|s| {
                    prior.iter().any(|old| {
                        old["id"] == s["id"]
                            && old["is_processing"] == false
                            && old["id_task"] != s["id_task"]
                            && s["is_processing"] == false
                    })
                })
        })
}
async fn slots(client: &reqwest::Client, port: u16) -> Result<Value> {
    Ok(client
        .get(runner_url(port, "slots"))
        .timeout(Duration::from_secs(4))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

impl<'a> Session<'a> {
    pub async fn start(
        catalog: &'a Catalog,
        cfg: &'a Config,
        model: &'a Value,
        ctx: u32,
        on: bool,
        sensors: &'a Sensors,
    ) -> Result<Self> {
        // Process exit and driver memory reclamation need not be synchronous.
        // Wait for capacity; never relax the reserve for a later arm.
        let wait = Instant::now();
        loop {
            match sensors.check_load(model, cfg, ctx, &catalog.hardware) {
                Ok(()) => break,
                Err(e) if wait.elapsed() > Duration::from_secs(30) => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(350)).await,
            }
        }
        let client = client()?;
        let mut engine = Isolate::start(catalog, cfg, model, ctx, on, &client, sensors).await?;
        let native = cfg.backend == "llama-server";
        let warm = Request {
            client: &client,
            url: &engine.url,
            model,
            config: cfg,
            ctx,
        };
        let mut load = native.then_some(engine.startup_ms);
        let mut preheat = Vec::new();
        for k in 0..cfg.warmups {
            let fixture = if k == 0 {
                "Return the word READY in uppercase.".to_string()
            } else {
                let lines=(0..10)
                    .map(|i|format!("Gate {i} is open and the runway lights are on. Keep this message for the night shift."))
                    .collect::<Vec<_>>().join("\n");
                format!("Transcribe this log verbatim. Do not explain.\n\n{lines}")
            };
            let w = warm
                .generate(&fixture, if k == 0 { 8 } else { 96 })
                .await
                .context("Warmup failed")?;
            preheat.push(json!({"prompt_hash":fingerprint(fixture.as_bytes()),"decoded":w.count(),"wall_ms":(w.end-w.start).as_secs_f64()*1000.}));
            if !native && k == 0 {
                load = w.last["load_duration"].as_f64().map(|n| n / 1e6);
            }
        }
        engine.alive()?;
        let log = engine.slice(0)?;
        let runner = if native {
            engine.port
        } else {
            evidence::port(&log)
                .context("No unique private llama-server in the local Ollama log")?
        };
        let state = slots(&client, runner)
            .await
            .context("Runner slots unavailable")?;
        let mut observed = evidence::observed(&log);
        observed["warmups"] = json!(preheat);
        let mut issues = evidence::verify(cfg, on, ctx, &observed, &state);
        if native && model["native_load_mode"] == "none" {
            observed["requested_load_mode"] = json!("none");
            if observed["load_mode"] != "none" {
                issues.push("load_mode".into());
            }
        }
        let pid = engine.runner_pid(native);
        sensors.enforce_runner(pid, cfg.memory_limit_mib)?;
        let board_matches = super::sensors::single_board(&catalog.hardware)
            && observed["buffers"]["weights_mib"]["CUDA0"]
                .as_f64()
                .is_some_and(|n| n > 0.);
        let props: Value = client
            .get(runner_url(runner, "props"))
            .timeout(Duration::from_secs(4))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        observed["build"] = props["build_info"].clone();
        observed["slot_speculative"] = state[0]["speculative"].clone();
        observed["slot_context"] = json!(state[0]["n_ctx"].as_u64().filter(|&size| {
            size > 0
                && state
                    .as_array()
                    .is_some_and(|lanes| lanes.iter().all(|slot| slot["n_ctx"] == size))
        }));
        observed["slots"] = props["total_slots"].clone();
        if !native {
            let ps: Value = client
                .get(format!("{}/api/ps", engine.url))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let loaded = &ps["models"][0];
            ensure!(
                loaded["digest"] == model["digest"],
                "Loaded model digest mismatch"
            );
            observed["ollama_size_bytes"] = loaded["size"].clone();
            observed["ollama_vram_bytes"] = loaded["size_vram"].clone();
            observed["ollama_ctx"] = loaded["context_length"].clone();
            let remaining_s = loaded["expires_at"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|t| {
                    (t.timestamp_millis() - chrono::Utc::now().timestamp_millis()) as f64 / 1000.
                });
            observed["keep_alive_remaining_s"] = json!(remaining_s);
            if remaining_s.is_some_and(|n| (n - f64::from(cfg.keep_alive_s)).abs() > 5.) {
                issues.push("keep_alive".into());
            }
        }
        let log_cursor = engine.offset()?;
        Ok(Self {
            log_cursor,
            board_matches,
            cfg,
            model,
            ctx,
            on,
            engine,
            client,
            runner,
            prior: stat_line(&log),
            observed,
            issues,
            load,
            load_id: format!("{:016x}", rand::random::<u64>()),
            sensors,
        })
    }
    pub async fn close(mut self) {
        // No more measurements can be made for this arm. Losing the PID on
        // a deliberate unload is expected even with a working-set limit.
        self.sensors.set_runner(None);
        self.engine
            .finish(&self.client, self.model, self.cfg.backend == "llama-server")
            .await;
    }
    fn request(&self) -> Request<'_> {
        Request {
            client: &self.client,
            url: &self.engine.url,
            model: self.model,
            config: self.cfg,
            ctx: self.ctx,
        }
    }
    async fn metrics(&self) -> String {
        let response = self
            .client
            .get(runner_url(self.runner, "metrics"))
            .timeout(Duration::from_secs(3))
            .send()
            .await;
        if let Ok(r) = response
            && r.status().is_success()
            && r.content_length().unwrap_or(0) <= 2 * 1024 * 1024
        {
            return r.text().await.unwrap_or_default();
        }
        String::new()
    }
    fn checkpoint(&mut self) -> Result<()> {
        self.engine.alive()?;
        let end = self.engine.offset()?;
        let recent = self.engine.slice(self.log_cursor)?;
        ensure!(
            !recent.contains("starting llama-server")
                && !recent.contains("loading model '")
                && !recent.contains("new prompt,"),
            "Private runner changed or received unrelated work"
        );
        self.log_cursor = end;
        Ok(())
    }

    /// A warmed model and a warmed prompt are separate choices. When the
    /// runner cannot erase an idle slot, report the cache count and fallback.
    async fn prepare_prompt(&mut self, prompt: &str) -> Result<&'static str> {
        if self.cfg.cache == "warm" {
            let start = self.engine.offset()?;
            let req = self.request();
            for r in join_all((0..self.cfg.parallel).map(|_| req.generate(prompt, 2))).await {
                r?;
            }
            let end = self.engine.offset()?;
            let priming = self.engine.slice(start)?;
            ensure!(
                !priming.contains("starting llama-server") && !priming.contains("loading model '"),
                "Runner changed during cache priming"
            );
            self.prior = stat_line(&priming);
            self.log_cursor = end;
            return Ok("primed");
        }
        if self.cfg.backend == "llama-server" {
            return Ok("cache_prompt_false");
        }
        // Ollama can retain common template tokens even with cache RAM zero.
        // Never mutate the slot service or claim the prompt was uncached.
        Ok("reuse_measured")
    }

    pub async fn run(&mut self, task: &Value, rows: &mut [Value]) -> Result<()> {
        ensure!(rows.len() == self.cfg.parallel, "Invalid request group");
        self.checkpoint()?;
        let prompt = task["prompt"].as_str().context("Invalid task")?;
        let before_cache = Instant::now();
        let cache = self.prepare_prompt(prompt).await?;
        let cache_prepare_ms = before_cache.elapsed().as_secs_f64() * 1000.;
        let prior_slots = if rows.len() > 1 {
            slots(&self.client, self.runner).await.unwrap_or_default()
        } else {
            Value::Null
        };
        let before = self.metrics().await;
        self.checkpoint()?;
        let offset = self.log_cursor;
        let request = self.request();
        let dispatch = Instant::now();
        let results =
            join_all((0..rows.len()).map(|_| request.generate(prompt, self.cfg.max_tokens))).await;
        let end = results
            .iter()
            .filter_map(|v| v.as_ref().ok().map(|r| r.end))
            .max()
            .unwrap_or_else(Instant::now);
        let batch_sec = end.duration_since(dispatch).as_secs_f64();
        let tokens = results
            .iter()
            .try_fold(0u64, |sum, v| sum.checked_add(v.as_ref().ok()?.count()?));
        let after = self.metrics().await;
        self.engine.alive()?;
        self.log_cursor = self.engine.offset()?;
        let state = slots(&self.client, self.runner).await.unwrap_or_default();
        // Give the independent meters time to bracket the end of the request.
        // This is postprocessing and never part of reported inference time.
        self.sensors.bracket(end).await;
        let log = self.engine.slice(offset)?;
        let exclusive = rows.len() == 1;
        let interval = Interval {
            before: &before,
            after: &after,
            log: &log,
            prior: &self.prior,
            port: self.runner,
            exclusive,
        };
        let mut issues = self.issues.clone();
        let ids = results
            .iter()
            .filter_map(|r| r.as_ref().ok()?.last["id_slot"].as_i64())
            .collect::<Vec<_>>();
        let lanes = state.as_array().map_or(&[][..], Vec::as_slice);
        if results.iter().any(Result::is_err) {
            issues.push("incomplete_batch".into());
        }
        if !exclusive && !fresh_lanes(&prior_slots, lanes, self.cfg.parallel) {
            issues.push("slot_reuse".into());
        }
        if !exclusive
            && self.cfg.backend == "llama-server"
            && !unique_slots(&ids, lanes, self.cfg.parallel)
        {
            issues.push("slot_identity".into());
        }
        if lanes.is_empty()
            || !lanes
                .iter()
                .all(|s| sampling_matches(&s["params"], self.cfg))
        {
            issues.push("sampling".into());
        }
        if !state.as_array().is_some_and(|a| {
            a.len() == self.cfg.parallel
                && a.iter()
                    .all(|slot| slot["speculative"] == self.on && slot["is_processing"] == false)
        }) {
            issues.push("runner_state".into());
        }
        ensure!(
            !log.contains("starting llama-server") && !log.contains("loading model '"),
            "Runner changed during generation"
        );
        let implementation = (!issues.iter().any(|x| {
            matches!(
                x.as_str(),
                "speculative" | "runner_state" | "runner_changed"
            )
        }))
        .then_some(if self.on { "ngram-simple" } else { "none" });
        let zero_batch = if !exclusive
            && self.on
            && issues.is_empty()
            && results.iter().all(|v| {
                v.as_ref().is_ok_and(|v| {
                    v.count().is_some_and(|n| n > 0)
                        && v.last["timings"]["draft_n"].as_u64().is_none_or(|n| n == 0)
                        && v.last["timings"]["draft_n_accepted"]
                            .as_u64()
                            .is_none_or(|n| n == 0)
                })
            }) {
            interval.zero_batch(tokens)
        } else {
            None
        };
        for (row, result) in rows.iter_mut().zip(results) {
            row["runner_port"] = json!(self.runner);
            row["implementation"] = json!(implementation);
            row["verified"] = json!(issues.is_empty());
            row["unverified_fields"] = json!(issues);
            row["load_ms"] = json!(self.load);
            row["load_id"] = json!(self.load_id);
            row["startup_ms"] = json!(self.engine.startup_ms);
            row["observed"] = self.observed.clone();
            row["cache_action"] = json!(cache);
            row["cache_prepare_ms"] = json!(cache_prepare_ms);
            for key in [
                "kv_mib",
                "compute_mib",
                "weights_mib",
                "offloaded_layers",
                "total_layers",
            ] {
                row[key] = self.observed[key].clone();
            }
            row["batch_wall_ms"] = json!(batch_sec * 1000.);
            row["batch_tps"] = json!(
                tokens
                    .filter(|_| batch_sec > 0.)
                    .map(|n| n as f64 / batch_sec)
            );
            let v = match result {
                Ok(v) => v,
                Err(e) => {
                    row["status"] = json!("error");
                    row["error"] = json!(e.to_string());
                    row["verified"] = json!(false);
                    continue;
                }
            };
            row["queue_ms"] = json!((v.start - dispatch).as_secs_f64() * 1000.);
            v.annotate(row, task, self.cfg);
            let slot = if exclusive {
                state[0]["id"].as_i64()
            } else if issues.is_empty() {
                v.last["id_slot"].as_i64()
            } else {
                None
            };
            let current = slot.and_then(|id| lanes.iter().find(|s| s["id"] == id));
            let identity = slot.zip(current.and_then(|s| s["id_task"].as_i64()));
            let (mut d, sources) =
                interval.attribute(&v, self.ctx, implementation, identity, zero_batch.as_ref());
            if sources.as_object().is_some_and(|o| !o.is_empty()) {
                row["draft_evidence"] = sources;
            }
            let params = &state[0]["params"];
            if exclusive || !issues.iter().any(|k| k == "sampling") {
                row["sampling_observed"] = json!({"seed":params["seed"],"temperature":params["temperature"],"n_predict":params["n_predict"],"top_p":params["top_p"],"top_k":params["top_k"],"repeat_penalty":params["repeat_penalty"]});
            }
            if let Some(current) = current {
                if d.task_id.is_some() && current["id_task"].as_i64() != d.task_id {
                    row["verified"] = json!(false);
                    row["unverified_fields"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!("task_id"));
                    d = crate::drafts::DraftStats::missing("ambiguous", "task_id_mismatch");
                }
                if let Some(used) = current["n_prompt_tokens"].as_u64().filter(|n| *n > 0) {
                    row["context_used"] = json!(used);
                    row["slot_remaining"] =
                        json!(current["n_ctx"].as_u64().and_then(|n| n.checked_sub(used)));
                }
            }
            if !self.on && d.generated.is_some_and(|n| n > 0) {
                row["verified"] = json!(false);
                row["unverified_fields"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("unexpected_drafts"));
            }
            row["drafts"] = json!(d);
            self.sensors
                .measure(row, v.start, v.end, exclusive, self.board_matches);
        }
        self.prior = stat_line(&log);
        Ok(())
    }
}

/// Metadata is created before dispatch so failed attempts can still be exported.
pub fn rows(
    c: &Config,
    model: &Value,
    task: &Value,
    ctx: u32,
    round: usize,
    on: bool,
    prefix: &str,
) -> Vec<Value> {
    let name = model["name"].as_str().unwrap_or_default();
    let workload = task["id"].as_str().unwrap_or_default();
    let hash = fingerprint(task["prompt"].as_str().unwrap_or_default().as_bytes());
    let group = format!("{prefix}-{name}-{ctx}-{workload}-{round}");
    let arm = if on { "on" } else { "off" };
    let batch = format!("{group}-{arm}");
    let ab = c.mode == "ab";
    let native = c.backend == "llama-server";
    let thinking = if native {
        json!("explicit_empty_think")
    } else {
        model["thinking_policy"].clone()
    };
    let template = if native {
        "dense-qwen3-no-think-v1"
    } else {
        "ollama-generate-no-think-v1"
    };
    let order = ab.then_some(if round % 2 == 1 { "AB" } else { "BA" });
    (0..c.parallel)
        .map(|lane| {
            let mut row = json!({
                "id":format!("{batch}-{lane}"),
                "pair":ab.then(||format!("{group}-{lane}")),
                "round":round, "order":order, "arm":arm, "lane":lane,
                "batch_id":batch, "model":name, "workload":workload,
                "edit_pct":task["edit_pct"], "prompt_hash":hash,
                "ctx":ctx, "max_tokens":c.max_tokens, "seed":c.seed, "temperature":c.temperature,
                "parallel":c.parallel, "params":c.params(ctx,on),
                "verified":false, "status":"pending",
                "thinking_policy":thinking,"template":template
            });
            for k in [
                "digest",
                "architecture",
                "quantization",
                "parameters",
                "size_bytes",
            ] {
                row[k] = model[k].clone();
            }
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_rows_require_distinct_fresh_idle_slots() {
        let prior = json!([{"id":0,"id_task":4,"is_processing":false},{"id":1,"id_task":5,"is_processing":false}]);
        let next = [
            json!({"id":0,"id_task":12,"is_processing":false}),
            json!({"id":1,"id_task":13,"is_processing":false}),
        ];
        assert!(fresh_lanes(&prior, &next, 2));
        assert!(!fresh_lanes(
            &prior,
            &[next[0].clone(), prior[1].clone()],
            2
        ));
        assert!(!fresh_lanes(&prior, &next[..1], 2));
        assert!(!unique_slots(&[0, 0], &next, 2));
        assert!(unique_slots(&[1, 0], &next, 2));
    }
    #[test]
    fn checks_sampler_controls_with_float_roundoff() {
        let mut v = json!({"seed":42,"temperature":0,"n_predict":128,"top_k":20,"top_p":0.949999988,"min_p":0.0,"repeat_penalty":1.});
        assert!(sampling_matches(&v, &Config::default()));
        v["top_p"] = json!(0.85);
        assert!(!sampling_matches(&v, &Config::default()));
    }
}
