use std::convert::Infallible;
use std::future::IntoFuture;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::Result;
use axum::Extension;
use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Query, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_TYPE, COOKIE, LOCATION, REFERRER_POLICY, SET_COOKIE,
};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{get, post};
use axum::serve::ListenerExt;
use chrono::Utc;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_stream::wrappers::BroadcastStream;

use crate::auth::{DENIED_PAGE, extract_cookie_key, is_loopback, lan_addresses, render_qr_svg};
use crate::batch::{Batch, BatchRequest, MAX_INPUT_BYTES};
use crate::metrics::render_prometheus;
use crate::models::{FlightRecord, HistoryPoint, Snapshot};
use crate::playback::{PlaybackCommand, PlaybackStatus};
use crate::state::AppState;
use crate::tune::{Calibration, TuneRequest};

#[derive(Debug, Deserialize)]
struct KeyQuery {
    key: Option<String>,
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .merge(crate::lab::api::routes())
        .merge(crate::request::draft_routes())
        .route("/", get(serve_index))
        .route("/index.html", get(serve_index))
        .route("/guides.js", get(serve_guides))
        .route("/api/stream", get(sse_stream))
        .route("/api/history", get(get_history))
        .route("/api/replay", get(replay_trace).post(control_replay))
        .route("/api/snapshot", get(get_snapshot))
        .route("/api/health", get(get_health))
        .route(
            "/api/batch",
            post(run_batch).layer(DefaultBodyLimit::max(MAX_INPUT_BYTES)),
        )
        .route(
            "/api/batch/tune",
            post(run_tune).layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route("/api/lan", get(get_lan))
        .route(
            "/api/flights",
            get(get_flights)
                .post(post_flight)
                .delete(delete_flights)
                .layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route("/api/stats", get(get_stats))
        .route("/api/record/start", post(record_start))
        .route("/api/record/stop", post(record_stop))
        .route("/api/record/status", get(record_status))
        .route("/api/record/export", get(record_export))
        .route("/metrics", get(get_metrics))
        .route("/ollama/api/tags", get(proxy_ollama))
        .route("/ollama/api/ps", get(proxy_ollama))
        .route("/ollama/api/generate", post(proxy_ollama))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            lan_auth_guard,
        ))
        .with_state(state)
}

async fn lan_auth_guard(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    if !req.method().is_safe()
        && req
            .headers()
            .get("sec-fetch-site")
            .is_some_and(|site| site == "cross-site" || site == "same-site")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let remote_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));

    if is_loopback(remote_ip) || !state.lan {
        return next.run(req).await;
    }

    if req.method() == Method::GET
        && matches!(req.uri().path(), "/" | "/index.html")
        && let Ok(Query(q)) = Query::<KeyQuery>::try_from_uri(req.uri())
        && q.key.as_deref() == Some(state.access_key.as_str())
    {
        let cookie = format!(
            "cockpit_key={}; Path=/; Max-Age=31536000; SameSite=Strict; HttpOnly",
            state.access_key
        );
        return (
            StatusCode::FOUND,
            [
                (LOCATION, "/"),
                (SET_COOKIE, cookie.as_str()),
                (CACHE_CONTROL, "no-store"),
                (REFERRER_POLICY, "no-referrer"),
            ],
        )
            .into_response();
    }

    let cookie_hdr = req.headers().get(COOKIE).and_then(|v| v.to_str().ok());
    if extract_cookie_key(cookie_hdr) != Some(state.access_key.as_str()) {
        return (StatusCode::FORBIDDEN, Html(DENIED_PAGE)).into_response();
    }

    next.run(req).await
}

async fn serve_index(State(state): State<Arc<AppState>>) -> Response {
    (
        [
            (CONTENT_TYPE, "text/html; charset=utf-8"),
            (CACHE_CONTROL, "no-store"),
        ],
        state.ui_html.clone(),
    )
        .into_response()
}

async fn serve_guides() -> impl IntoResponse {
    (
        [
            (CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../guides.js"),
    )
}

async fn sse_stream(
    State(state): State<Arc<AppState>>,
    shutdown: Option<Extension<watch::Receiver<bool>>>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let rx = state.tx.subscribe();
    let initial = serde_json::to_string(&state.build_snapshot()).unwrap_or_else(|_| "{}".into());

    let first = futures_util::stream::once(async move {
        Ok::<Event, Infallible>(Event::default().retry(Duration::from_secs(2)).data(initial))
    });
    let live = BroadcastStream::new(rx).filter_map(|res| async move {
        match res {
            Ok(data) => Some(Ok::<Event, Infallible>(Event::default().data(data))),
            Err(_) => None,
        }
    });

    Sse::new(first.chain(live).take_until(wait_for_shutdown(shutdown)))
        .keep_alive(KeepAlive::default().interval(Duration::from_secs(5)))
}

async fn wait_for_shutdown(shutdown: Option<Extension<watch::Receiver<bool>>>) {
    if let Some(Extension(mut shutdown)) = shutdown {
        let _ = shutdown.wait_for(|done| *done).await;
    } else {
        std::future::pending::<()>().await;
    }
}

async fn replay_trace(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<(i64, f64)>>, StatusCode> {
    let inner = state.inner.read().expect("state lock");
    let player = inner.playback.as_ref().ok_or(StatusCode::CONFLICT)?;
    Ok(Json(player.trace()))
}

async fn control_replay(
    State(state): State<Arc<AppState>>,
    Json(command): Json<PlaybackCommand>,
) -> Result<Json<PlaybackStatus>, StatusCode> {
    let mut inner = state.inner.write().expect("state lock");
    let player = inner.playback.as_ref().ok_or(StatusCode::CONFLICT)?;
    if command
        .position_ms
        .is_some_and(|p| !(0..player.status.duration_ms).contains(&p))
        || command.speed.is_some_and(|s| !(0.125..=16.0).contains(&s))
        || (command.paused.is_none() && command.position_ms.is_none() && command.speed.is_none())
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    inner.advance_replay(std::time::Instant::now(), Some(command));
    state.replay_changed.notify_one();
    Ok(Json(inner.playback.as_ref().expect("active replay").status))
}

async fn get_history(State(state): State<Arc<AppState>>) -> Json<Vec<HistoryPoint>> {
    let hist = state
        .inner
        .read()
        .expect("state lock")
        .history
        .iter()
        .cloned()
        .collect::<Vec<_>>();
    Json(hist)
}

async fn get_snapshot(State(state): State<Arc<AppState>>) -> Json<Snapshot> {
    Json(state.build_snapshot())
}

async fn get_health(
    State(state): State<Arc<AppState>>,
    ext: axum::http::Extensions,
) -> Json<Value> {
    let now = Utc::now().timestamp_millis();
    let inner = state.inner.read().expect("state lock");
    let rec = inner.recorder.status(now);
    Json(json!({
        "ok": true,
        "engine": "rust",
        "lab":crate::lab::api::loopback(&ext),
        "batch": !state.replay_mode,
        "batchParallel": !state.replay_mode,
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "uptimeSec": state.started_at.elapsed().as_secs(),
        "ollamaOk": inner.replay_snap.as_ref().map_or(inner.link.ok, |snap| snap.link.ok),
        "replay": state.replay_mode,
        "recording": rec,
    }))
}

async fn get_lan(State(state): State<Arc<AppState>>, ext: axum::http::Extensions) -> Json<Value> {
    let local = ext
        .get::<ConnectInfo<SocketAddr>>()
        .is_none_or(|ci| is_loopback(ci.0.ip()));
    if !local {
        return Json(json!({ "lan": state.lan, "remote": true }));
    }
    let port = state.listen_port();
    let urls: Vec<String> = if state.lan {
        lan_addresses()
            .into_iter()
            .map(|a| format!("http://{a}:{port}/?key={}", state.access_key))
            .collect()
    } else {
        Vec::new()
    };
    let qr_svg = urls.first().and_then(|u| render_qr_svg(u));
    Json(json!({
        "lan": state.lan,
        "port": port,
        "urls": urls,
        "qrSvg": qr_svg,
    }))
}

async fn get_flights(State(state): State<Arc<AppState>>) -> Json<Vec<FlightRecord>> {
    let list = state
        .inner
        .read()
        .expect("state lock")
        .flight_store
        .list()
        .to_vec();
    Json(list)
}

async fn post_flight(
    State(state): State<Arc<AppState>>,
    Json(rec): Json<FlightRecord>,
) -> (StatusCode, Json<Value>) {
    match state.record_flight(rec) {
        Ok(()) => (StatusCode::CREATED, Json(json!({ "ok": true }))),
        Err(err) => flight_store_error(err),
    }
}

async fn delete_flights(State(state): State<Arc<AppState>>) -> (StatusCode, Json<Value>) {
    let result = state
        .inner
        .write()
        .expect("state lock")
        .flight_store
        .clear();
    match result {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(err) => flight_store_error(err),
    }
}

fn flight_store_error(err: std::io::Error) -> (StatusCode, Json<Value>) {
    if err.kind() == std::io::ErrorKind::InvalidInput {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"Invalid flight telemetry"})),
        );
    }
    tracing::warn!(%err, "failed to update the flight log");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": "Could not update the flight log." })),
    )
}

async fn get_stats(State(state): State<Arc<AppState>>) -> Json<Value> {
    let stats = state
        .inner
        .read()
        .expect("state lock")
        .flight_store
        .compute_stats();
    Json(json!(stats))
}

async fn record_start(State(state): State<Arc<AppState>>) -> Json<Value> {
    let now = Utc::now().timestamp_millis();
    let mut inner = state.inner.write().expect("state lock");
    inner.recorder.start(now);
    Json(json!({ "ok": true, "status": inner.recorder.status(now) }))
}

async fn record_stop(State(state): State<Arc<AppState>>) -> Json<Value> {
    let now = Utc::now().timestamp_millis();
    let mut inner = state.inner.write().expect("state lock");
    inner.recorder.stop();
    Json(json!({ "ok": true, "status": inner.recorder.status(now) }))
}

async fn record_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let now = Utc::now().timestamp_millis();
    let inner = state.inner.read().expect("state lock");
    Json(json!(inner.recorder.status(now)))
}

async fn record_export(State(state): State<Arc<AppState>>) -> Response {
    // Clone only frame handles under the read lock. Bound concurrent exports,
    // including jobs whose client disconnected during serialization or sanitization.
    let Ok(slot) = state.export_slots.clone().try_acquire_owned() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"error":"An export is in progress."})),
        )
            .into_response();
    };
    let (recorder, history, flights) = {
        let inner = state.inner.read().expect("state lock");
        if inner.recorder.frame_count() == 0 {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "error": "The recorder has not captured any frames." })),
            )
                .into_response();
        }
        (
            inner.recorder.clone(),
            inner.history.iter().cloned().collect::<Vec<_>>(),
            inner.flight_store.list().to_vec(),
        )
    };
    let output = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        serde_json::to_vec(&recorder.export_bundle(&history, &flights))
    })
    .await;
    match output {
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Ok(Ok(body)) => (
            StatusCode::OK,
            [
                (CONTENT_TYPE, "application/json; charset=utf-8"),
                (CACHE_CONTROL, "no-store"),
            ],
            body,
        )
            .into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn get_metrics(State(state): State<Arc<AppState>>) -> Response {
    let snap = state.build_snapshot();
    let body = render_prometheus(&snap);
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")],
        body,
    )
        .into_response()
}

enum Work {
    Generate(Box<Batch>),
    Tune(Calibration),
}

impl Work {
    async fn event(&mut self, state: &AppState) -> anyhow::Result<(String, bool)> {
        let http = &state.http;
        let url = &state.ollama_url;
        Ok(match self {
            Self::Generate(batch) => match batch.next(http, url).await? {
                Some(item) => (serde_json::to_string(&item)?, false),
                None => (serde_json::to_string(&batch.summary())?, true),
            },
            Self::Tune(tune) => match tune.next(http, url).await? {
                Some(trial) => (serde_json::to_string(trial)?, false),
                None => (tune.report().to_string(), true),
            },
        })
    }
}

async fn run_tune(
    State(state): State<Arc<AppState>>,
    shutdown: Option<Extension<watch::Receiver<bool>>>,
    Json(request): Json<TuneRequest>,
) -> Response {
    stream_work(state, shutdown, || {
        Calibration::new(request).map(Work::Tune)
    })
}

async fn run_batch(
    State(state): State<Arc<AppState>>,
    shutdown: Option<Extension<watch::Receiver<bool>>>,
    Json(request): Json<BatchRequest>,
) -> Response {
    stream_work(state.clone(), shutdown, || {
        Batch::new(request)
            .map(|batch| Box::new(batch.with_state(state)))
            .map(Work::Generate)
    })
}

fn stream_work(
    state: Arc<AppState>,
    shutdown: Option<Extension<watch::Receiver<bool>>>,
    build: impl FnOnce() -> Result<Work>,
) -> Response {
    let error = |code, message: &str| (code, Json(json!({"error": message}))).into_response();
    if state.replay_mode {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Batch is unavailable in replay mode",
        );
    }
    let Ok(slot) = state.batch_slots.clone().try_acquire_owned() else {
        return error(StatusCode::TOO_MANY_REQUESTS, "Another batch is running");
    };
    let work = match build() {
        Ok(work) => work,
        Err(e) => return error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    // Both endpoints hold a single permit. Dropping the response cancels
    // every in-flight generation as well as any outstanding calibration.
    let events = futures_util::stream::unfold(Some((work, state, slot)), |cursor| async move {
        let (mut work, state, slot) = cursor?;
        let (mut line, done) = work
            .event(&state)
            .await
            .unwrap_or_else(|e| (json!({"error":format!("{e:#}")}).to_string(), true));
        line.push('\n');
        Some((
            Ok::<_, Infallible>(line),
            (!done).then_some((work, state, slot)),
        ))
    });
    (
        [
            (CONTENT_TYPE, "application/x-ndjson"),
            (CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(events.take_until(wait_for_shutdown(shutdown))),
    )
        .into_response()
}

/// Streaming pass-through proxy to Ollama; dropping the browser stream immediately cancels upstream generation.
async fn proxy_ollama(State(state): State<Arc<AppState>>, req: Request) -> Response {
    if state.replay_mode {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "Ollama is unavailable in replay mode." })),
        )
            .into_response();
    }
    let path_and_query = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    let tail = path_and_query
        .strip_prefix("/ollama")
        .unwrap_or(path_and_query);
    let target = format!("{}{}", state.ollama_url, tail);
    let generating = req.uri().path() == "/ollama/api/generate";

    let method = req.method().clone();
    let body_bytes = match axum::body::to_bytes(req.into_body(), 32 * 1024 * 1024).await {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let mut upstream = state
        .http
        .request(method.clone(), &target)
        .header("content-type", "application/json");
    if method != axum::http::Method::GET
        && method != axum::http::Method::HEAD
        && !body_bytes.is_empty()
    {
        upstream = upstream.body(body_bytes);
    }

    let capture = generating
        .then(|| crate::request::Capture::start(&state.ollama_url, None, Some(state.clone())));
    match upstream.send().await {
        Ok(resp) => {
            let status = resp.status();
            let ct = resp
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/json")
                .to_string();
            let stream = resp.bytes_stream();
            let body = if let Some(capture) = capture.filter(|_| status.is_success()) {
                Body::from_stream(crate::proxy::annotate(stream, capture))
            } else {
                Body::from_stream(stream)
            };
            let mut out = Response::new(body);
            *out.status_mut() = status;
            if let Ok(hv) = HeaderValue::from_str(&ct) {
                out.headers_mut().insert(CONTENT_TYPE, hv);
            }
            out.headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            out
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

pub async fn bind_free_port(lan: bool, base_port: u16) -> Result<(TcpListener, u16)> {
    let host = if lan { "0.0.0.0" } else { "127.0.0.1" };
    let last_port = base_port.saturating_add(19);
    for port in base_port..=last_port {
        match TcpListener::bind((host, port)).await {
            Ok(listener) => {
                let actual_port = listener.local_addr()?.port();
                return Ok((listener, actual_port));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => continue,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("no free port found in range {base_port}..={last_port}")
}

pub async fn serve(
    state: Arc<AppState>,
    listener: TcpListener,
    port: u16,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<()> {
    state.port.store(port, Ordering::Relaxed);
    let (stopped, mut stop_notice) = watch::channel(false);
    let owner = state.clone();
    let app = build_router(state).layer(Extension(stop_notice.clone()));
    // Generation and SSE send short, time-sensitive records. Don't wait for
    // acknowledgements of earlier tokens before forwarding the next one.
    let server = axum::serve(
        listener.tap_io(|socket| {
            if let Err(err) = socket.set_nodelay(true) {
                tracing::debug!(%err, "Unable to set TCP_NODELAY");
            }
        }),
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown.await;
        let _ = stopped.send(true);
    })
    .into_future();
    tokio::pin!(server);
    let result = tokio::select! {
        result = &mut server => result,
        _ = async { let _ = stop_notice.wait_for(|done| *done).await; } => {
            tokio::time::timeout(Duration::from_secs(3), server).await.unwrap_or(Ok(()))
        }
    };
    owner.draft_reader.clear();
    result?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;
    use tower::ServiceExt;

    use crate::storage::FlightStore;

    #[tokio::test]
    async fn health_metrics_and_flights_endpoints_work() {
        let state = AppState::new(
            "http://127.0.0.1:11434".into(),
            "server.log".into(),
            false,
            "testkey12345".into(),
            "<html>hud</html>".into(),
            false,
            FlightStore::in_memory(),
        );
        let app = build_router(state);

        // /api/health
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 64)
            .await
            .unwrap();
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(val["engine"], "rust");
        assert_eq!(val["ok"], true);

        // /metrics
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let mbytes = axum::body::to_bytes(resp.into_body(), 1024 * 64)
            .await
            .unwrap();
        let mtext = String::from_utf8(mbytes.to_vec()).unwrap();
        assert!(mtext.contains("ollama_hud_up"));

        // POST /api/flights then GET /api/stats
        let flight = json!({
            "start": 1000,
            "end": 2000,
            "model": "qwen3:8b",
            "promptTokens": 40,
            "decoded": 120,
            "ttft": 0.25,
            "ppRate": 160.0,
            "tgRate": 45.5,
            "energyJ": 240.0
        });
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/flights")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(flight.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/stats")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let sbytes = axum::body::to_bytes(resp.into_body(), 1024 * 64)
            .await
            .unwrap();
        let stats: Value = serde_json::from_slice(&sbytes).unwrap();
        assert_eq!(stats[0]["model"], "qwen3:8b");
        assert_eq!(stats[0]["totalDecodedTokens"], 120);

        // Recorder start -> stop -> export
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/record/start")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/record/export")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
    }
}
