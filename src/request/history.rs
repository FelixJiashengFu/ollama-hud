//! On-demand, bounded task history. Keep the high-frequency snapshot small.
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::log_parser::MAX_TASKS;
use crate::models::TaskInfo;
use crate::state::AppState;

pub(crate) fn draft_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/drafts", get(history_json))
        .route("/api/drafts.csv", get(history_csv))
        .route_layer(middleware::from_fn(crate::lab::api::local))
}

#[derive(Deserialize)]
struct Filter {
    limit: Option<usize>,
}

#[derive(Serialize)]
struct History {
    schema_version: u8,
    source: &'static str,
    status: &'static str,
    total: usize,
    tasks: Vec<TaskInfo>,
}

fn history(state: &AppState, query: Filter) -> Option<History> {
    let limit = query.limit.unwrap_or(MAX_TASKS);
    if !(1..=MAX_TASKS).contains(&limit) {
        return None;
    }
    let mut history = History {
        schema_version: 1,
        source: if state.replay_mode { "replay" } else { "live" },
        status: "unavailable",
        total: 0,
        tasks: Vec::new(),
    };
    let enabled = super::matching_log(state);
    let inner = state.inner.read().expect("state lock");
    if state.replay_mode {
        // Never fall back to live logs, even while the first frame is loading.
        if let Some(snap) = &inner.replay_snap {
            let mut tasks: Vec<_> = snap
                .runners
                .iter()
                .flat_map(|r| &r.recent_tasks)
                .take(MAX_TASKS)
                .collect();
            tasks.sort_by_key(|t| std::cmp::Reverse(t.observed_at));
            history.total = tasks.len();
            history.tasks = tasks.into_iter().take(limit).cloned().collect();
            if !history.tasks.is_empty() {
                history.status = "recorded";
            }
        }
    } else if enabled {
        let log = &inner.log_parser;
        history.status = log
            .current_port
            .map_or("unavailable", |port| log.draft_status(port));
        history.total = log.tasks.len().min(MAX_TASKS);
        history.tasks = log.task_history(limit);
    }
    Some(history)
}

fn bad_limit() -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error":"limit must be an integer from 1 to 500"})),
    )
        .into_response()
}

async fn history_json(State(state): State<Arc<AppState>>, Query(query): Query<Filter>) -> Response {
    match history(&state, query) {
        Some(data) => Json(data).into_response(),
        None => bad_limit(),
    }
}

fn text(s: Option<&str>) -> String {
    let Some(s) = s else { return String::new() };
    let prefix =
        if s.trim_start().starts_with(['=', '+', '-', '@']) || s.starts_with(['\r', '\n', '\t']) {
            "'"
        } else {
            ""
        };
    format!("\"{prefix}{}\"", s.replace('"', "\"\""))
}

fn field(n: Option<impl ToString>) -> String {
    n.map(|v| v.to_string()).unwrap_or_default()
}

fn render_csv(history: &History) -> String {
    let mut csv = String::from(concat!(
        "source,request_id,runner_port,task_id,slot_id,observed_ms,finished_observed_ms,ctx,",
        "prompt_tokens,cached_tokens,prefill_tokens,prefill_ms,decoded_tokens,decode_ms,runner_ms,",
        "context_tokens,truncated,cancelled,implementation,draft_status,draft_source,draft_confidence,",
        "draft_reason,proposed_tokens,accepted_tokens,rejected_tokens,acceptance_ratio,rejection_ratio,",
        "contribution_ratio,attempts,generated_sequences,accepted_sequences,verification_steps,",
        "mean_accepted_length,draft_ms,accept_ms\r\n"
    ));
    for t in &history.tasks {
        let d = t.drafts.as_ref();
        let row = [
            history.source.to_string(),
            text(t.request_id.as_deref()),
            t.port.to_string(),
            t.id.to_string(),
            field(t.slot_id),
            field(t.observed_at),
            field(t.finished_observed_at),
            field(t.ctx),
            field(t.prompt_tokens),
            field(t.cached),
            field(t.pp_tokens),
            field(t.pp_ms),
            field(t.tg_tokens),
            field(t.tg_ms),
            field(t.total_ms),
            field(t.final_tokens),
            field(t.truncated),
            field(t.cancelled),
            text(d.and_then(|d| d.implementation.as_deref())),
            text(d.map(|d| d.status.as_str())),
            text(d.map(|d| d.source.as_str())),
            text(d.map(|d| d.confidence.as_str())),
            text(d.and_then(|d| d.reason.as_deref())),
            field(d.and_then(|d| d.generated)),
            field(d.and_then(|d| d.accepted)),
            field(d.and_then(|d| d.rejected)),
            field(d.and_then(|d| d.acceptance)),
            field(d.and_then(|d| d.rejection)),
            field(d.and_then(|d| d.contribution)),
            field(d.and_then(|d| d.attempts)),
            field(d.and_then(|d| d.generated_sequences)),
            field(d.and_then(|d| d.accepted_sequences)),
            field(d.and_then(|d| d.verification_steps)),
            field(d.and_then(|d| d.mean_accepted_length)),
            field(d.and_then(|d| d.draft_ms)),
            field(d.and_then(|d| d.accept_ms)),
        ];
        csv.push_str(&row.join(","));
        csv.push_str("\r\n");
    }
    csv
}

async fn history_csv(State(state): State<Arc<AppState>>, Query(query): Query<Filter>) -> Response {
    let Some(data) = history(&state, query) else {
        return bad_limit();
    };
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"ollama-hud-drafts.csv\"",
            ),
        ],
        render_csv(&data),
    )
        .into_response()
}
