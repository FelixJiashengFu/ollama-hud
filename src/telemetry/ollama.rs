use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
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
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    resp.json::<Value>().await.map_err(|e| e.to_string())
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
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    resp.json::<Value>().await.map_err(|e| e.to_string())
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
        let mut inner = state.inner.write().expect("state lock");
        for m in arr {
            if let (Some(name), Some(size)) = (
                m.get("name").and_then(|v| v.as_str()),
                m.get("size").and_then(|v| v.as_u64()),
            ) {
                inner.tags.insert(name.to_string(), size);
            }
        }
    }
}

pub async fn poll_ollama(state: Arc<AppState>) {
    loop {
        let ps_url = format!("{}/api/ps", state.ollama_url);
        match fetch_json(&state.http, &ps_url, 1500).await {
            Ok(ps) => {
                let was_ok = state.inner.read().expect("state lock").link.ok;
                if !was_ok {
                    let ver_url = format!("{}/api/version", state.ollama_url);
                    let version =
                        fetch_json(&state.http, &ver_url, 1500)
                            .await
                            .ok()
                            .and_then(|v| {
                                v.get("version")
                                    .and_then(|s| s.as_str())
                                    .map(ToString::to_string)
                            });
                    {
                        let mut inner = state.inner.write().expect("state lock");
                        inner.link = LinkStatus {
                            ok: true,
                            version,
                            err: None,
                            since: Utc::now().timestamp_millis(),
                        };
                    }
                    refresh_tags(&state).await;
                }

                let mut enriched_models = Vec::new();
                if let Some(arr) = ps.get("models").and_then(|v| v.as_array()) {
                    for m in arr {
                        let digest = m
                            .get("digest")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string();
                        let name = m
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string();

                        let cached_show = state
                            .inner
                            .read()
                            .expect("state lock")
                            .show_cache
                            .get(&digest)
                            .cloned();

                        let show = match cached_show {
                            Some(s) => s,
                            None => {
                                let show_url = format!("{}/api/show", state.ollama_url);
                                match post_json(
                                    &state.http,
                                    &show_url,
                                    &json!({ "model": name }),
                                    5000,
                                )
                                .await
                                {
                                    Ok(raw) => {
                                        let slim = slim_show(&raw);
                                        state
                                            .inner
                                            .write()
                                            .expect("state lock")
                                            .show_cache
                                            .insert(digest.clone(), slim.clone());
                                        refresh_tags(&state).await;
                                        slim
                                    }
                                    Err(_) => Value::Null,
                                }
                            }
                        };

                        let disk = state
                            .inner
                            .read()
                            .expect("state lock")
                            .tags
                            .get(&name)
                            .copied();

                        let mut obj = m.as_object().cloned().unwrap_or_default();
                        obj.insert("show".into(), show);
                        obj.insert("disk".into(), json!(disk));
                        enriched_models.push(Value::Object(obj));
                    }
                }

                let mut inner = state.inner.write().expect("state lock");
                inner.models = enriched_models;
            }
            Err(err) => {
                let mut inner = state.inner.write().expect("state lock");
                if inner.link.ok || inner.link.err.is_none() {
                    inner.link = LinkStatus {
                        ok: false,
                        version: inner.link.version.clone(),
                        err: Some(err),
                        since: Utc::now().timestamp_millis(),
                    };
                }
                inner.models.clear();
            }
        }
        sleep(Duration::from_secs(1)).await;
    }
}

pub async fn poll_runner(state: Arc<AppState>, pid: u32, port: u16) {
    let base = format!("http://127.0.0.1:{port}");

    if let Ok(props) = fetch_json(&state.http, &format!("{base}/props"), 3000).await {
        let slim_props = json!({
            "n_ctx": props.pointer("/default_generation_settings/n_ctx").cloned().unwrap_or(Value::Null),
            "total_slots": props.get("total_slots").cloned().unwrap_or(Value::Null),
            "model_ftype": props.get("model_ftype").cloned().unwrap_or(Value::Null),
            "modalities": props.get("modalities").cloned().unwrap_or(Value::Null),
            "chat_format": props.pointer("/default_generation_settings/params/chat_format").cloned().unwrap_or(Value::Null),
        });
        let mut inner = state.inner.write().expect("state lock");
        if let Some(r) = inner.runners.get_mut(&pid)
            && r.port == port
        {
            r.props = Some(slim_props);
        }
    }

    if let Ok(models) = fetch_json(&state.http, &format!("{base}/v1/models"), 3000).await
        && let Some(meta) = models.pointer("/data/0/meta").cloned()
    {
        let mut inner = state.inner.write().expect("state lock");
        if let Some(r) = inner.runners.get_mut(&pid)
            && r.port == port
        {
            r.meta = Some(meta);
        }
    }

    loop {
        let alive = {
            let inner = state.inner.read().expect("state lock");
            inner.runners.get(&pid).is_some_and(|r| r.port == port)
        };
        if !alive {
            break;
        }

        match fetch_json(&state.http, &format!("{base}/slots"), 1500).await {
            Ok(val) => {
                let slots = val.as_array().cloned().unwrap_or_default();
                let mut inner = state.inner.write().expect("state lock");
                let now = Utc::now().timestamp_millis();
                let energy_now = inner.energy.snapshot_at(now);
                let finished_sortie = if let Some(r) = inner.runners.get_mut(&pid)
                    && r.port == port
                {
                    r.slot_ok = true;
                    update_slot(r, &slots, now, energy_now.gpu_j, energy_now.cpu_j)
                } else {
                    None
                };
                if let Some(rec) = finished_sortie {
                    inner.push_sortie(rec);
                }
            }
            Err(_) => {
                let mut inner = state.inner.write().expect("state lock");
                if let Some(r) = inner.runners.get_mut(&pid)
                    && r.port == port
                {
                    r.slot_ok = false;
                }
            }
        }
        sleep(Duration::from_millis(SLOT_POLL_MS)).await;
    }
}

fn start_sortie(
    r: &mut RunnerTrack,
    now: i64,
    task_id: Option<i64>,
    decoded: u64,
    gpu_j: f64,
    cpu_j: Option<f64>,
) {
    r.sortie = Some(ActiveSortie {
        t0: now,
        task_id,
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
        truncated: so.shifted,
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

fn update_slot(
    r: &mut RunnerTrack,
    slots: &[Value],
    now: i64,
    gpu_j: f64,
    cpu_j: Option<f64>,
) -> Option<SortieRecord> {
    let active: Vec<&Value> = slots
        .iter()
        .filter(|s| s.get("is_processing").and_then(|v| v.as_bool()) == Some(true))
        .collect();
    let s = active.first().copied().or_else(|| slots.first())?;

    if let Some(n_ctx) = s.get("n_ctx").and_then(|v| v.as_u64()) {
        r.n_ctx = Some(n_ctx);
    }
    if let Some(p) = s.get("params").and_then(|v| v.as_object()) {
        r.params = Some(json!({
            "temperature": p.get("temperature"),
            "top_k": p.get("top_k"),
            "top_p": p.get("top_p"),
            "min_p": p.get("min_p"),
            "repeat_penalty": p.get("repeat_penalty"),
            "n_predict": p.get("n_predict"),
            "n_keep": p.get("n_keep"),
            "reasoning_format": p.get("reasoning_format"),
            "seed": p.get("seed"),
        }));
    }

    let processing = !active.is_empty();
    let decoded: u64 = active
        .iter()
        .map(|x| {
            x.pointer("/next_token/0/n_decoded")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
        })
        .sum();
    let task_id = if processing {
        s.get("id_task").and_then(|v| v.as_i64())
    } else {
        None
    };

    let prev_ctx = r.ctx_used;
    if let Some(npt) = s.get("n_prompt_tokens").and_then(|v| v.as_u64()) {
        r.ctx_used = npt;
    }

    let mut finished = None;
    let should_end = r
        .sortie
        .as_ref()
        .is_some_and(|so| !processing || (task_id.is_some() && task_id != so.task_id));
    if should_end {
        finished = end_sortie(r, now, gpu_j, cpu_j);
    }

    if processing && r.sortie.is_none() {
        start_sortie(r, now, task_id, decoded, gpu_j, cpu_j);
    }

    if processing && let Some(so) = r.sortie.as_mut() {
        if let Some(pt) = s.get("n_prompt_tokens_processed").and_then(|v| v.as_u64()) {
            r.prompt_tokens = pt;
        }
        r.cached = s
            .get("n_prompt_tokens_cache")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        if decoded > 0 && so.t_first.is_none() {
            so.t_first = Some(now);
            so.dec_first = decoded;
            let pp = r.prompt_tokens.saturating_sub(r.cached);
            let dt = ((now - so.t0).max(0) as f64) / 1000.0;
            so.pp_rate = if !so.partial && dt > 0.05 && pp > 0 {
                Some(pp as f64 / dt)
            } else {
                None
            };
        }

        let dt = ((now - r.last_t).max(0) as f64) / 1000.0;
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

        if decoded > 0 && r.ctx_used < prev_ctx {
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
    }

    r.processing = processing;
    finished
}
