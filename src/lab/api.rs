//! The local experiment API is intentionally not part of LAN sharing.
use super::{Config, analysis, export};
use crate::state::AppState;
use anyhow::{Context, Result, ensure};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;

pub fn routes() -> Router<Arc<AppState>> {
    let api = Router::new()
        .route("/capabilities", get(capabilities))
        .route("/experiments", get(list).post(start))
        .route("/experiments/{id}", get(detail).post(action))
        .route("/experiments/{id}/raw", get(raw))
        .route("/experiments/{id}/csv", get(csv))
        .route("/plan", post(plan))
        .route("/compare", post(compare))
        .route("/combine", post(combine))
        .route(
            "/import",
            post(import).layer(DefaultBodyLimit::max(48 * 1024 * 1024)),
        )
        .route_layer(middleware::from_fn(local));
    let mut routes = Router::new()
        .nest("/api/lab", api)
        .route("/web/lab/{name}", get(asset));
    for &(name, bytes) in EXAMPLES {
        let file = match name {
            "m2" => "m2-planner".to_string(),
            key => format!("rtx2080-{key}"),
        };
        routes = routes.route(
            &format!("/docs/benchmarks/{file}.json"),
            get(move || async move { example_json(bytes) }),
        );
    }
    routes
}
pub fn loopback(ext: &axum::http::Extensions) -> bool {
    ext.get::<ConnectInfo<SocketAddr>>()
        .is_none_or(|a| a.0.ip().to_canonical().is_loopback())
}
pub(crate) async fn local(req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok());
    let trusted_host = host.is_none_or(|s| {
        s.parse::<axum::http::uri::Authority>()
            .is_ok_and(|h| matches!(h.host(), "127.0.0.1" | "[::1]" | "localhost"))
    });
    let origin = req.headers().get(header::ORIGIN);
    let origin_ok =
        origin.is_none_or(|s| host.is_some_and(|h| s == format!("http://{h}").as_str()));
    if !loopback(req.extensions())
        || !trusted_host
        || !origin_ok
        || req
            .headers()
            .get("sec-fetch-site")
            .is_some_and(|s| s == "cross-site" || s == "same-site")
    {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error":"Research Lab is available only on this computer"})),
        )
            .into_response();
    }
    let mut response = next.run(req).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn asset(Path(name): Path<String>) -> Response {
    macro_rules! files {
        ($($file:literal),+) => {match name.as_str() {
            $($file=>include_str!(concat!("../../web/lab/",$file)),)+
            _=>return StatusCode::NOT_FOUND.into_response(),
        }};
    }
    let content = files!(
        "app.mjs",
        "ui.mjs",
        "charts.mjs",
        "views.mjs",
        "data.mjs",
        "studio.mjs",
        "export.mjs",
        "analytics.mjs",
        "planner.mjs",
        "inspect.mjs",
        "lab.css"
    );
    let typ = if name.ends_with(".css") {
        "text/css; charset=utf-8"
    } else {
        "text/javascript; charset=utf-8"
    };
    (
        [
            (header::CONTENT_TYPE, typ),
            (header::CACHE_CONTROL, "no-cache"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        content,
    )
        .into_response()
}
// Fixed, public, in-binary assets. Never map route input to a file path.
const EXAMPLES: &[(&str, &[u8])] = &[
    (
        "m2",
        include_bytes!("../../docs/benchmarks/m2-planner.json"),
    ),
    (
        "ab",
        include_bytes!("../../docs/benchmarks/rtx2080-ab.json"),
    ),
    (
        "input",
        include_bytes!("../../docs/benchmarks/rtx2080-input.json"),
    ),
    (
        "format",
        include_bytes!("../../docs/benchmarks/rtx2080-format.json"),
    ),
    (
        "edits",
        include_bytes!("../../docs/benchmarks/rtx2080-edits.json"),
    ),
    (
        "rejected",
        include_bytes!("../../docs/benchmarks/rtx2080-rejected.json"),
    ),
];
fn example_json(bytes: &'static [u8]) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        bytes,
    )
}
fn failure(e: anyhow::Error) -> Response {
    let msg = if e.is::<std::io::Error>() {
        "Local experiment storage unavailable".to_owned()
    } else {
        e.to_string()
    };
    (StatusCode::BAD_REQUEST, Json(json!({"error":msg}))).into_response()
}
fn readonly() -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({"error":"Read-only replay. Switch to a local live HUD for experiments."})),
    )
        .into_response()
}
async fn capabilities(State(st): State<Arc<AppState>>) -> Response {
    if st.replay_mode || !st.ollama_local {
        return Json(
            json!({"enabled":false,"reason":"Local live mode required","models":[],"features":[]}),
        )
        .into_response();
    }
    Json(st.lab.capabilities().await).into_response()
}

/// Keep JSON loading, statistics and large exports off Tokio's I/O threads.
async fn blocking(
    st: Arc<AppState>,
    op: impl FnOnce() -> Result<Response> + Send + 'static,
) -> Response {
    if st.replay_mode {
        return readonly();
    }
    let Ok(permit) = st.lab_io.clone().try_acquire_owned() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"error":"Another large study operation is in progress"})),
        )
            .into_response();
    };
    match tokio::task::spawn_blocking(move || {
        let _slot = permit;
        op()
    })
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => failure(e),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
async fn list(State(st): State<Arc<AppState>>) -> Response {
    if st.replay_mode {
        return Json(json!([])).into_response();
    }
    let lab = st.lab.clone();
    blocking(st, move || {
        let mut rows = lab.store.list()?;
        for row in &mut rows {
            row["owned"] = json!(lab.owned(row["id"].as_str().unwrap_or("")));
        }
        Ok(Json(rows).into_response())
    })
    .await
}
async fn detail(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let db = st.lab.store.clone();
    blocking(st, move || Ok(Json(db.detail(&id)?).into_response())).await
}
async fn raw(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let db = st.lab.store.clone();
    blocking(st, move || Ok(Json(db.load_raw(&id)?).into_response())).await
}
async fn csv(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let db = st.lab.store.clone();
    blocking(st, move || {
        Ok((
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=measurements.csv",
                ),
            ],
            export::csv(&db.detail(&id)?),
        )
            .into_response())
    })
    .await
}
async fn start(State(st): State<Arc<AppState>>, Json(c): Json<Config>) -> Response {
    if st.replay_mode || !st.ollama_local {
        return readonly();
    }
    match st.lab.submit(&c) {
        Ok(h) => (StatusCode::ACCEPTED, Json(h)).into_response(),
        Err(e) => failure(e),
    }
}
async fn action(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(v): Json<Value>,
) -> Response {
    if st.replay_mode || !st.ollama_local {
        return readonly();
    }
    match st.lab.action(&id, &v) {
        Ok(h) => Json(h).into_response(),
        Err(e) => failure(e),
    }
}
async fn import(State(st): State<Arc<AppState>>, Json(v): Json<Value>) -> Response {
    let db = st.lab.store.clone();
    blocking(st, move || {
        let v = super::legacy::adapt(v)?;
        let c: Config = serde_json::from_value(v["config"].clone())?;
        let id = db.create(&c, Some(&v))?;
        Ok((StatusCode::CREATED, Json(db.header(&id)?)).into_response())
    })
    .await
}
async fn compare(State(st): State<Arc<AppState>>, Json(body): Json<Value>) -> Response {
    let db = st.lab.store.clone();
    blocking(st, move || {
        let a = body["baseline"].as_str().context("Select a baseline")?;
        let b = body["candidate"].as_str().context("Select a comparison")?;
        let limit = body["threshold_pct"].as_f64().unwrap_or(10.);
        ensure!(
            a != b && (0.0..=100.0).contains(&limit),
            "Select different studies and a percentage threshold"
        );
        let v = analysis::compare(&db.load_raw(a)?, &db.load_raw(b)?, limit);
        Ok(Json(v).into_response())
    })
    .await
}
async fn combine(State(st): State<Arc<AppState>>, Json(body): Json<Value>) -> Response {
    let db = st.lab.store.clone();
    blocking(st, move || {
        let ids: Vec<String> = serde_json::from_value(body["ids"].clone())?;
        Ok(Json(super::combine::combine(&db, &ids)?).into_response())
    })
    .await
}

/// Read-only planning shares the local origin guard, study size limits and
/// blocking work budget with comparisons. No paths, data uploads or commands.
async fn plan(State(st): State<Arc<AppState>>, Json(mut body): Json<Value>) -> Response {
    let db = st.lab.store.clone();
    blocking(st, move || {
        let map = body.as_object_mut().context("Expected planning options")?;
        let source = (map.remove("id"), map.remove("example"));
        let options: analysis::planner::Options = serde_json::from_value(body)?;
        options.validate()?;
        let study = match source {
            (Some(Value::String(id)), None) => db.load_raw(&id)?,
            (None, Some(Value::String(key))) => {
                let (_, bytes) = EXAMPLES
                    .iter()
                    .find(|(name, _)| *name == key)
                    .context("Unknown example")?;
                serde_json::from_slice(bytes)?
            }
            _ => anyhow::bail!("Select one local study or built-in example"),
        };
        Ok(Json(analysis::planner::plan(&study, &options)?).into_response())
    })
    .await
}
