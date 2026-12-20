use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use futures_util::{StreamExt, stream};
use serde_json::{Map, Value, json};
use tokio::time::sleep;

use crate::models::{LinkStatus, SortieRecord};
use crate::state::{ActiveSortie, AppState, RunnerTrack};

const SLOT_POLL_MS: u64 = 200;

async fn fetch_json(client: &reqwest::Client, url: &str, timeout_ms: u64) -> Result<Value, String> {
    let resp = client
        .get(url)
        .timeout(Duration::from_millis(timeout_ms))
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| e.without_url().to_string())
}

async fn post_json(
    client: &reqwest::Client,
    url: &str,
    body: &Value,
    timeout_ms: u64,
) -> Result<Value, String> {
    let resp = client
        .post(url)
        .json(body)
        .timeout(Duration::from_millis(timeout_ms))
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| e.without_url().to_string())
}

/// Strips massive `tokenizer.ggml.*` arrays while keeping all model metadata needed by the HUD.
pub fn slim_show(s: &Value) -> Value {
    let mut info = Map::new();
    if let Some(obj) = s.get("model_info").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if k.starts_with("tokenizer.ggml.") && v.is_array() {
                continue;
            }
            info.insert(k.clone(), v.clone());
        }
    }
    let blob = s.get("modelfile").and_then(|v| v.as_str()).and_then(|mf| {
        mf.lines().find_map(|line| {
            let t = line.trim();
            t.strip_prefix("FROM ")
                .or_else(|| t.strip_prefix("from "))
                .map(|rest| rest.trim().to_string())
        })
    });
    let license = s
        .get("license")
        .and_then(|v| v.as_str())
        .and_then(|lic| lic.lines().find(|l| !l.trim().is_empty()))
        .map(|l| l.trim().to_string());

    json!({
        "info": info,
        "capabilities": s.get("capabilities").cloned().unwrap_or_else(|| json!([])),
        "parameters": s.get("parameters").cloned().unwrap_or_else(|| json!("")),
        "details": s.get("details").cloned().unwrap_or_else(|| json!({})),
        "modified_at": s.get("modified_at").cloned().unwrap_or(Value::Null),
        "license": license,
        "blob": blob,
        "projector": s.get("projector_info").is_some_and(|v| !v.is_null()),
    })
}

async fn refresh_tags(state: &Arc<AppState>) {
    let url = format!("{}/api/tags", state.ollama_url);
    if let Ok(tags) = fetch_json(&state.http, &url, 3000).await
        && let Some(arr) = tags.get("models").and_then(|v| v.as_array())
    {
        let tags = arr
            .iter()
            .filter_map(|m| Some((model_name(m)?.to_string(), m.get("size")?.as_u64()?)))
            .collect();
        state.inner.write().expect("state lock").tags = tags;
    }
}

fn model_name(model: &Value) -> Option<&str> {
    ["name", "model"].into_iter().find_map(|key| {
        model
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    })
}

fn show_key(model: &Value) -> Option<String> {
    let name = model_name(model)?;
    let digest = model.get("digest").and_then(Value::as_str).unwrap_or("");
    Some(format!("{digest}:{name}"))
}

fn parse_ps(ps: Value) -> Result<Vec<Value>, String> {
    match ps {
        Value::Object(mut obj) => match obj.remove("models") {
            Some(Value::Array(models)) => Ok(models),
            _ => Err("Ollama /api/ps: expected a models array".into()),
        },
        _ => Err("Ollama /api/ps: expected a JSON object".into()),
    }
}

async fn poll_model_details(state: Arc<AppState>) {
    let version_url = format!("{}/api/version", state.ollama_url);
    let show_url = format!("{}/api/show", state.ollama_url);
    let mut retry_after = HashMap::new();
    let mut last_refresh: Option<(i64, Instant)> = None;
    loop {
        let (link, requested) = {
            let inner = state.inner.read().expect("state lock");
            let models: Vec<_> = inner
                .models
                .iter()
                .filter_map(|model| Some((show_key(model)?, model_name(model)?.to_string())))
                .collect();
            let now = Instant::now();
            retry_after.retain(|key, _| models.iter().any(|(active, _)| key == active));
            let requested = models
                .into_iter()
                .filter(|(key, _)| {
                    !inner.show_cache.contains_key(key)
                        && retry_after.get(key).is_none_or(|&retry| now >= retry)
                })
                .take(8)
                .collect::<Vec<_>>();
            (inner.link.clone(), requested)
        };

        if link.ok {
            if last_refresh.is_none_or(|(since, t)| {
                since != link.since || t.elapsed() >= Duration::from_secs(30)
            }) {
                last_refresh = Some((link.since, Instant::now()));
                let (version, ()) = tokio::join!(
                    fetch_json(&state.http, &version_url, 1500),
                    refresh_tags(&state)
                );
                if let Ok(version) = version
                    && let Some(version) = version.get("version").and_then(Value::as_str)
                {
                    let mut inner = state.inner.write().expect("state lock");
                    if inner.link.ok && inner.link.since == link.since {
                        inner.link.version = Some(version.to_string());
                    }
                }
            }

            let mut results = stream::iter(requested.into_iter().map(|(key, name)| {
                let http = &state.http;
                let url = &show_url;
                async move {
                    (
                        key,
                        post_json(http, url, &json!({ "model": name }), 5000).await,
                    )
                }
            }))
            .buffer_unordered(4);

            while let Some((key, result)) = results.next().await {
                if let Ok(raw) = result
                    && raw.is_object()
                {
                    let mut inner = state.inner.write().expect("state lock");
                    if inner.link.ok && inner.link.since == link.since {
                        inner.show_cache.insert(key, slim_show(&raw));
                    }
                } else {
                    retry_after.insert(key, Instant::now() + Duration::from_secs(30));
                }
            }
        } else {
            last_refresh = None;
            retry_after.clear();
        }
        sleep(Duration::from_secs(1)).await;
    }
}

pub async fn poll_ollama(state: Arc<AppState>) {
    tokio::join!(
        poll_loaded_models(Arc::clone(&state)),
        poll_model_details(state)
    );
}

async fn poll_loaded_models(state: Arc<AppState>) {
    let ps_url = format!("{}/api/ps", state.ollama_url);
    loop {
        let ps = fetch_json(&state.http, &ps_url, 1500)
            .await
            .and_then(parse_ps);
        {
            let mut inner = state.inner.write().expect("state lock");
            match ps {
                Ok(models) => {
                    if !inner.link.ok {
                        inner.link = LinkStatus {
                            ok: true,
                            version: None,
                            err: None,
                            since: Utc::now().timestamp_millis(),
                        };
                    }
                    let keys: std::collections::HashSet<_> =
                        models.iter().filter_map(show_key).collect();
                    inner.show_cache.retain(|key, _| keys.contains(key));
                    inner.models = models
                        .into_iter()
                        .filter_map(|model| {
                            let name = model_name(&model)?.to_string();
                            let key = show_key(&model)?;
                            let Value::Object(mut obj) = model else {
                                return None;
                            };
                            obj.insert(
                                "show".into(),
                                inner.show_cache.get(&key).cloned().unwrap_or(Value::Null),
                            );
                            obj.insert("disk".into(), json!(inner.tags.get(&name)));
                            obj.insert("name".into(), Value::String(name));
                            Some(Value::Object(obj))
                        })
                        .collect();
                }
                Err(err) => {
                    if inner.link.ok || inner.link.err.is_none() {
                        inner.link = LinkStatus {
                            ok: false,
                            version: None,
                            err: None,
                            since: Utc::now().timestamp_millis(),
                        };
                    }
                    inner.link.err = Some(err);
                    inner.models.clear();
                    inner.show_cache.clear();
                    inner.tags.clear();
                }
            }
        }
        sleep(Duration::from_secs(1)).await;
    }
}

/// Bind before spawning, not on the first response. A fresh task with the
/// same PID and port must not accept a late reply from an older poller.
pub fn poll_runner(
    state: Arc<AppState>,
    pid: u32,
    port: u16,
) -> impl Future<Output = ()> + Send + 'static {
    let target = state
        .inner
        .read()
        .expect("state lock")
        .runners
        .get(&pid)
        .filter(|r| r.port == port)
        .map(|r| PollTarget {
            pid,
            port,
            generation: Arc::clone(&r.generation),
        });
    async move {
        if let Some(target) = target {
            let base = format!("http://127.0.0.1:{port}");
            let metadata = target.metadata(&state, &base);
            let slots = target.slots(&state, &base);
            tokio::pin!(slots);
            tokio::select! {
                _ = &mut slots => {},
                _ = metadata => slots.await,
            }
        }
    }
}

struct PollTarget {
    pid: u32,
    port: u16,
    generation: Arc<()>,
}

impl PollTarget {
    fn matches(&self, r: &RunnerTrack) -> bool {
        r.port == self.port && Arc::ptr_eq(&self.generation, &r.generation)
    }

    // Process discovery can precede the local HTTP listener by several seconds.
    // Retry missing headers without stalling the high-frequency slot stream.
    async fn metadata(&self, state: &AppState, base: &str) {
        for delay in [0, 1, 2, 4, 8, 16, 30, 60] {
            if delay > 0 {
                sleep(Duration::from_secs(delay)).await;
            }
            let (need_props, need_meta) = {
                let inner = state.inner.read().expect("state lock");
                let Some(r) = inner.runners.get(&self.pid).filter(|r| self.matches(r)) else {
                    return;
                };
                (r.props.is_none(), r.meta.is_none())
            };
            if !need_props && !need_meta {
                return;
            }
            if need_props
                && let Ok(props) = fetch_json(&state.http, &format!("{base}/props"), 3000).await
                && props.is_object()
                && props.get("error").is_none()
            {
                let slim_props = json!({
                    "n_ctx": props.pointer("/default_generation_settings/n_ctx").cloned().unwrap_or(Value::Null),
                    "total_slots": props.get("total_slots").cloned().unwrap_or(Value::Null),
                    "model_ftype": props.get("model_ftype").cloned().unwrap_or(Value::Null),
                    "modalities": props.get("modalities").cloned().unwrap_or(Value::Null),
                    "chat_format": props.pointer("/default_generation_settings/params/chat_format").cloned().unwrap_or(Value::Null),
                });

                let mut inner = state.inner.write().expect("state lock");
                let Some(r) = inner.runners.get_mut(&self.pid).filter(|r| self.matches(r)) else {
                    return;
                };
                r.props = Some(slim_props);
            }
            if need_meta
                && let Ok(models) =
                    fetch_json(&state.http, &format!("{base}/v1/models"), 3000).await
                && let Some(meta) = models
                    .pointer("/data/0/meta")
                    .filter(|v| v.is_object())
                    .cloned()
            {
                let mut inner = state.inner.write().expect("state lock");
                let Some(r) = inner.runners.get_mut(&self.pid).filter(|r| self.matches(r)) else {
                    return;
                };
                r.meta = Some(meta);
            }
        }
    }

    async fn slots(&self, state: &AppState, base: &str) {
        let pid = self.pid;
        loop {
            let alive = {
                let inner = state.inner.read().expect("state lock");
                inner.runners.get(&pid).is_some_and(|r| self.matches(r))
            };
            if !alive {
                break;
            }

            let slots = fetch_json(&state.http, &format!("{base}/slots"), 1500).await;
            match slots.as_ref().ok().and_then(Value::as_array) {
                Some(slots)
                    if slots
                        .iter()
                        .all(|s| s.get("is_processing").is_some_and(Value::is_boolean)) =>
                {
                    let mut inner = state.inner.write().expect("state lock");
                    let now = Utc::now().timestamp_millis();
                    let energy_now = inner.energy.snapshot_at(now);
                    let finished_sortie = if let Some(r) = inner.runners.get_mut(&pid)
                        && self.matches(r)
                    {
                        r.slot_ok = true;
                        update_slot(r, slots, now, energy_now.gpu_j, energy_now.cpu_j)
                    } else {
                        None
                    };
                    if let Some(rec) = finished_sortie {
                        inner.push_sortie(rec);
                    }
                }
                _ => {
                    let mut inner = state.inner.write().expect("state lock");
                    if let Some(r) = inner.runners.get_mut(&pid)
                        && self.matches(r)
                    {
                        r.slot_ok = false;
                        r.slot_count = None;
                        r.slot_speculative = None;
                        r.params = None;
                        r.processing = false;
                        r.phase = "idle".to_string();
                        r.rate = 0.0;
                        if let Some(sortie) = r.sortie.as_mut() {
                            sortie.partial = true;
                        }
                    }
                }
            }
            sleep(Duration::from_millis(SLOT_POLL_MS)).await;
        }
    }
}

fn start_sortie(r: &mut RunnerTrack, now: i64, slot: &Value, gpu_j: f64, cpu_j: Option<f64>) {
    let decoded = slot_decoded(slot).unwrap_or_default();
    r.sortie = Some(ActiveSortie {
        t0: now,
        task_id: slot_task_id(slot),
        slot_id: slot.get("id").and_then(Value::as_i64),
        t_first: None,
        dec_first: 0,
        t_last: now,
        pp_rate: None,
        partial: decoded > 0,
        shifted: false,
        e0_gpu_j: gpu_j,
        e0_cpu_j: cpu_j,
    });
    r.last_decoded = decoded;
    r.last_t = now;
    r.rate = 0.0;
    r.prompt_tokens = 0;
    r.cached = 0;
    r.ctx_used = 0;
}

fn end_sortie(
    r: &mut RunnerTrack,
    now: i64,
    gpu_j_now: f64,
    cpu_j_now: Option<f64>,
) -> Option<SortieRecord> {
    let so = r.sortie.take()?;
    let tg_span = so
        .t_first
        .map(|tf| ((so.t_last - tf).max(0) as f64) / 1000.0)
        .unwrap_or(0.0);
    let cpu_j = match (so.e0_cpu_j, cpu_j_now) {
        (Some(c0), Some(c1)) => Some((c1 - c0).max(0.0)),
        _ => None,
    };
    let gpu_j = (gpu_j_now - so.e0_gpu_j).max(0.0);
    let ttft = if !so.partial {
        so.t_first.map(|tf| ((tf - so.t0).max(0) as f64) / 1000.0)
    } else {
        None
    };
    let tg_rate = if tg_span > 0.3 {
        Some((r.last_decoded.saturating_sub(so.dec_first)) as f64 / tg_span)
    } else {
        None
    };

    let rec = SortieRecord {
        id: format!("{}-{}", r.pid, so.t0),
        src: "runner".to_string(),
        port: r.port,
        task_id: so.task_id,
        slot_id: so.slot_id,
        drafts: Some(crate::drafts::DraftStats::missing(
            "unavailable",
            "no_matching_task",
        )),
        start: so.t0,
        end: now,
        prompt_tokens: r.prompt_tokens,
        cached: r.cached,
        decoded: r.last_decoded,
        ttft,
        pp_rate: if so.partial { None } else { so.pp_rate },
        tg_rate,
        total: ((now - so.t0).max(0) as f64) / 1000.0,
        partial: so.partial,
        shifted: so.shifted,
        ctx_used: r.ctx_used,
        n_ctx: r.n_ctx,
        cpu_j,
        gpu_j,
        energy_j: gpu_j + cpu_j.unwrap_or(0.0),
        exact: false,
        ..Default::default()
    };

    r.phase = "idle".to_string();
    r.rate = 0.0;
    Some(rec)
}

fn slot_task_id(slot: &Value) -> Option<i64> {
    slot.get("id_task")
        .and_then(Value::as_i64)
        .filter(|id| *id >= 0)
}

fn slot_decoded(slot: &Value) -> Option<u64> {
    slot.pointer("/next_token/0/n_decoded")
        .or_else(|| slot.pointer("/next_token/n_decoded"))
        .and_then(Value::as_u64)
}

fn same_task(sortie: &ActiveSortie, slot: &Value) -> bool {
    let slot_id = slot.get("id").and_then(Value::as_i64);
    if sortie.slot_id.zip(slot_id).is_some_and(|(a, b)| a != b) {
        return false;
    }
    match (sortie.task_id, slot_task_id(slot)) {
        (Some(previous), Some(current)) => previous == current,
        (None, None) => sortie.slot_id.is_some() && sortie.slot_id == slot_id,
        // Never carry an earlier task ID through a slot that stopped
        // identifying the request, even if the slot number stayed the same.
        _ => false,
    }
}

fn update_slot(
    r: &mut RunnerTrack,
    slots: &[Value],
    now: i64,
    gpu_j: f64,
    cpu_j: Option<f64>,
) -> Option<SortieRecord> {
    r.slot_count = (!slots.is_empty()).then_some(slots.len());
    r.slot_speculative = slots
        .first()
        .and_then(|s| s.get("speculative")?.as_bool())
        .filter(|&flag| {
            slots
                .iter()
                .all(|s| s.get("speculative").and_then(Value::as_bool) == Some(flag))
        });
    let active = || {
        slots
            .iter()
            .filter(|slot| slot.get("is_processing").and_then(Value::as_bool) == Some(true))
    };
    let tracked_slot = r
        .sortie
        .as_ref()
        .and_then(|so| active().find(|slot| same_task(so, slot)));
    let mut finished = None;
    if let Some(so) = r.sortie.as_ref()
        && tracked_slot.is_none()
    {
        let final_decoded = slots
            .iter()
            .find(|slot| so.task_id.is_some() && same_task(so, slot))
            .and_then(slot_decoded);
        finished = end_sortie(r, now, gpu_j, cpu_j);
        if let (Some(rec), Some(decoded)) = (&mut finished, final_decoded) {
            // Idle slots can expose their final count. No timestamp for those tokens is available.
            rec.decoded = rec.decoded.max(decoded);
        }
    }
    let active_slot = tracked_slot.or_else(|| active().next());
    r.processing = active_slot.is_some();
    let Some(s) = active_slot.or_else(|| slots.first()) else {
        r.phase = "idle".to_string();
        r.rate = 0.0;
        r.ctx_used = 0;
        r.params = None;
        r.decoded = 0;
        return finished;
    };

    if let Some(n_ctx) = s.get("n_ctx").and_then(|v| v.as_u64()) {
        r.n_ctx = Some(n_ctx);
    }
    r.params = s.get("params").and_then(Value::as_object).map(|p| {
        json!({
            "temperature": p.get("temperature"),
            "top_k": p.get("top_k"),
            "top_p": p.get("top_p"),
            "min_p": p.get("min_p"),
            "repeat_penalty": p.get("repeat_penalty"),
            "n_predict": p.get("n_predict"),
            "n_keep": p.get("n_keep"),
            "reasoning_format": p.get("reasoning_format"),
            "seed": p.get("seed"),
            "speculative": s.get("speculative").and_then(Value::as_bool),
            "speculative_types": p.get("speculative.types").and_then(Value::as_str)
                .filter(|s|s.len()<=128 && s.bytes().all(|b|b.is_ascii_alphanumeric() || b",-_".contains(&b))),
        })
    });

    if r.processing && r.sortie.is_none() {
        start_sortie(r, now, s, gpu_j, cpu_j);
    }

    if let Some(so) = r.sortie.as_mut() {
        so.task_id = so.task_id.or_else(|| slot_task_id(s));
        let prev_ctx = r.ctx_used;
        r.ctx_used = s
            .get("n_prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(prev_ctx);
        let decoded = slot_decoded(s).unwrap_or(r.last_decoded);
        r.cached = s
            .get("n_prompt_tokens_cache")
            .and_then(Value::as_u64)
            .unwrap_or(r.cached);
        let processed = s.get("n_prompt_tokens_processed").and_then(Value::as_u64);
        if let Some(processed) = processed {
            r.prompt_tokens = processed.saturating_add(r.cached);
        }

        if decoded > 0 && so.t_first.is_none() {
            so.t_first = Some(now);
            so.dec_first = decoded;
            let dt = (now.saturating_sub(so.t0).max(0) as f64) / 1000.0;
            so.pp_rate = processed
                .filter(|&pp| pp > 0 && !so.partial && dt > 0.05)
                .map(|pp| pp as f64 / dt);
        }

        let dt = (now.saturating_sub(r.last_t).max(0) as f64) / 1000.0;
        if decoded > r.last_decoded && dt > 0.0 {
            let inst = (decoded - r.last_decoded) as f64 / dt;
            r.rate = if r.rate > 0.0 {
                r.rate + (inst - r.rate) * (dt / 1.2).min(1.0)
            } else {
                inst
            };
            r.last_decoded = decoded;
            r.last_t = now;
            so.t_last = now;
        } else if dt > 2.5 {
            r.rate *= 0.85;
        }

        if r.last_decoded > 0 && decoded > 0 && r.ctx_used < prev_ctx {
            so.shifted = true;
        }
        r.decoded = decoded;
        r.phase = if decoded > 0 {
            "decode".to_string()
        } else {
            "prefill".to_string()
        };
        if r.rate > r.peak {
            r.peak = r.rate;
        }
    } else {
        r.ctx_used = s
            .get("n_prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or_default();
    }

    finished
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(id: i64, task: i64, active: bool, decoded: u64, ctx: u64) -> Value {
        json!({
            "id": id, "id_task": task, "is_processing": active, "n_prompt_tokens": ctx,
            "n_prompt_tokens_processed": 20, "n_prompt_tokens_cache": 10,
            "next_token": [{"n_decoded": decoded}]
        })
    }

    #[test]
    fn slot_evidence_requires_a_complete_consistent_sample() {
        let mut runner = RunnerTrack::new(1001, 6000, String::new());
        let on = json!({"speculative":true,"is_processing":false});
        let off = json!({"speculative":false,"is_processing":false});
        let missing = json!({"is_processing":false});
        for (values, expected) in [
            (vec![on.clone(), on.clone()], Some(true)),
            (vec![on.clone(), off.clone()], None),
            (vec![off.clone()], Some(false)),
            (vec![off, missing], None),
            (vec![], None),
        ] {
            update_slot(&mut runner, &values, 1000, 0., None);
            assert_eq!(
                runner.slot_count,
                (!values.is_empty()).then_some(values.len())
            );
            assert_eq!(runner.slot_speculative, expected);
        }
    }

    #[tokio::test]
    async fn late_runner_headers_retry_without_blocking_slots_or_following_a_reused_port() {
        use axum::{Json, Router, routing::get};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let n = Arc::clone(&calls);
        let api = Router::new()
            .route(
                "/slots",
                get(|| async {
                    Json(json!([{"is_processing":false,"speculative":true,"n_ctx":2048}]))
                }),
            )
            .route(
                "/props",
                get(move || async move {
                    if n.fetch_add(1, Ordering::Relaxed) == 0 {
                        Err(axum::http::StatusCode::SERVICE_UNAVAILABLE)
                    } else {
                        Ok(Json(json!({"total_slots":1})))
                    }
                }),
            )
            .route(
                "/v1/models",
                get(|| async { Json(json!({"data":[{"meta":{"vocab":100}}]})) }),
            );
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = socket.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            axum::serve(socket, api).await.unwrap();
        });
        let state = AppState::new(
            "http://127.0.0.1:11434".into(),
            Default::default(),
            false,
            String::new(),
            String::new(),
            false,
            crate::storage::FlightStore::in_memory(),
        );
        let runner = || RunnerTrack::new(7, port, String::new());
        state.inner.write().unwrap().runners.insert(7, runner());
        let poll = tokio::spawn(poll_runner(Arc::clone(&state), 7, port));
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                {
                    let inner = state.inner.read().unwrap();
                    let r = &inner.runners[&7];
                    if r.slot_ok
                        && r.meta.is_some()
                        && let Some(props) = &r.props
                    {
                        assert_eq!(r.slot_speculative, Some(true));
                        assert_eq!(props["total_slots"], 1);
                        break;
                    }
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        state.inner.write().unwrap().runners.insert(7, runner());
        tokio::time::timeout(Duration::from_secs(4), poll)
            .await
            .unwrap()
            .unwrap();
        let snap = state.build_snapshot();
        assert!(!snap.runners[0].slot_ok);
        assert!(snap.runners[0].slot_speculative.is_none());
        server.abort();
    }

    #[test]
    fn follows_one_slot_even_when_slots_reorder() {
        let mut runner = RunnerTrack::new(1001, 6000, String::new());
        assert!(update_slot(&mut runner, &[slot(0, 41, true, 0, 20)], 1000, 50.0, None).is_none());
        let other = slot(1, 42, true, 100, 120);
        let tracked = slot(0, 41, true, 10, 40);
        assert!(update_slot(&mut runner, &[other.clone(), tracked], 2000, 75.0, None).is_none());
        assert_eq!(runner.sortie.as_ref().unwrap().pp_rate, Some(20.0));
        assert_eq!(runner.decoded, 10);

        let finished = update_slot(
            &mut runner,
            &[other, slot(0, 41, false, 13, 43)],
            2200,
            90.0,
            None,
        )
        .unwrap();
        assert_eq!(finished.task_id, Some(41));
        assert_eq!(finished.decoded, 13);
        assert_eq!(finished.ctx_used, 40);
        assert_eq!(runner.sortie.as_ref().unwrap().task_id, Some(42));
        assert_eq!(runner.decoded, 100);
        assert!(runner.sortie.as_ref().unwrap().partial);

        assert_eq!(
            update_slot(&mut runner, &[], 2400, 100.0, None)
                .unwrap()
                .task_id,
            Some(42)
        );
        assert!(!runner.processing);
        assert_eq!(runner.ctx_used, 0);
    }

    #[test]
    fn lost_task_id_or_changed_slot_cannot_inherit_an_active_draft_measurement() {
        let mut runner = RunnerTrack::new(1001, 6000, String::new());
        update_slot(&mut runner, &[slot(0, 41, true, 8, 20)], 1000, 1., None);
        let finished =
            update_slot(&mut runner, &[slot(0, -1, true, 2, 5)], 1300, 2., None).unwrap();
        assert_eq!(finished.task_id, Some(41));
        assert_eq!(finished.decoded, 8);
        assert_eq!(runner.sortie.as_ref().unwrap().task_id, None);
        let anonymous =
            update_slot(&mut runner, &[slot(0, 42, true, 5, 9)], 1400, 3., None).unwrap();
        assert_eq!(anonymous.task_id, None);
        let prior = update_slot(&mut runner, &[slot(1, 42, true, 11, 17)], 1500, 4., None).unwrap();
        assert_eq!(prior.slot_id, Some(0));
        assert_eq!(prior.decoded, 5);
        assert_eq!(runner.sortie.as_ref().unwrap().slot_id, Some(1));
    }

    #[test]
    fn terminal_or_cancelled_log_cannot_populate_a_reused_active_slot() {
        let state = AppState::new(
            "http://127.0.0.1:11434".into(),
            "server.log".into(),
            false,
            String::new(),
            String::new(),
            false,
            crate::storage::FlightStore::in_memory(),
        );
        let mut runner = RunnerTrack::new(1001, 6000, String::new());
        update_slot(&mut runner, &[slot(0, 41, true, 8, 20)], 1000, 1., None);
        {
            let mut inner = state.inner.write().unwrap();
            inner.runners.insert(1001, runner);
            inner.log_parser.ingest_chunk("msg=\"starting llama-server\" args=\"--port 6000\"\n\
                slot operator(): id 0 | task 41 | new prompt, n_ctx_slot = 512, task.n_tokens = 20\n\
                slot print_timing: id 0 | task 41 | draft acceptance = 1.0 (4 accepted / 4 generated)\n\
                slot release: id 0 | task 41 | stop processing: n_tokens = 28, truncated = 0\n");
        }
        let snap = state.build_snapshot();
        assert!(snap.runners[0].task.is_none());
        assert_eq!(
            snap.runners[0].recent_tasks[0]
                .drafts
                .as_ref()
                .unwrap()
                .accepted,
            Some(4)
        );
        state.inner.write().unwrap().log_parser.ingest_chunk(
            "slot operator(): id 0 | task 41 | new prompt, n_ctx_slot = 512, task.n_tokens = 10\n",
        );
        let snap = state.build_snapshot();
        let task = snap.runners[0].task.as_ref().unwrap();
        assert_eq!(task.prompt_tokens, Some(10));
        assert_eq!(task.drafts.as_ref().unwrap().accepted, None);
        state
            .inner
            .write()
            .unwrap()
            .log_parser
            .ingest_chunk("cancel task, id_task = 41\n");
        assert!(state.build_snapshot().runners[0].task.is_none());
    }

    #[test]
    fn rejects_malformed_ps_and_keeps_metadata_keys_distinct() {
        assert!(parse_ps(json!({"error": "endpoint missing"})).is_err());
        assert_eq!(
            parse_ps(json!({"models": []})).unwrap(),
            Vec::<Value>::new()
        );
        assert_ne!(
            show_key(&json!({"name": "a"})),
            show_key(&json!({"model": "b"}))
        );
    }
}
