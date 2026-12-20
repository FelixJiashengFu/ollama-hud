use std::convert::Infallible;
use std::net::SocketAddr;

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::header::{CONTENT_TYPE, COOKIE};
use axum::http::{Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tower::ServiceExt;

use ollama_hud::server::{bind_free_port, build_router};
use ollama_hud::state::AppState;
use ollama_hud::storage::FlightStore;

// Use a real HTTP connection to exercise the Ollama client and a local
// Router for the HUD so tests can also model unpaired LAN requests.
async fn ollama() -> (u16, UnboundedReceiver<Value>) {
    let (listener, port) = bind_free_port(false, 0).await.unwrap();
    let (sent, calls) = unbounded_channel();
    let upstream = Router::new().route(
        "/api/generate",
        post(move |Json(body): Json<Value>| async move {
            let prompt = body["prompt"].as_str().unwrap_or_default().to_owned();
            sent.send(body).unwrap();
            match prompt.as_str() {
                "error" => return Body::from("{\"error\":\"out of memory\"}\n"),
                "truncated" => return Body::from("{\"response\":\"partial\"}\n"),
                _ => {}
            }

            // Split inside a UTF-8 code point, deliver multiple lines together,
            // then finish on a stats line without a terminating newline.
            let suffix = prompt.chars().last().unwrap_or_default();
            let lines = [
                json!({"thinking":"考"}),
                json!({"thinking":"虑","response":"答"}),
                json!({"response":suffix, "done":true, "prompt_eval_count":100,
                       "prompt_eval_cached_count":80, "eval_count":4}),
            ];
            let bytes = Bytes::from(lines.map(|v| v.to_string()).join("\n"));
            let cut = bytes.iter().position(|b| !b.is_ascii()).unwrap() + 1;
            Body::from_stream(stream::iter([
                Ok::<_, Infallible>(bytes.slice(..cut)),
                Ok(bytes.slice(cut..)),
            ]))
        }),
    );
    tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    (port, calls)
}

async fn fixture(replay: bool) -> (Router, UnboundedReceiver<Value>) {
    let (port, calls) = ollama().await;
    let state = AppState::new(
        format!("http://127.0.0.1:{port}"),
        "server.log".into(),
        true,
        "test-key".into(),
        String::new(),
        replay,
        FlightStore::in_memory(),
    );
    (build_router(state), calls)
}

fn request(path: &str, data: Value) -> Request<Body> {
    Request::post(path)
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(data.to_string()))
        .unwrap()
}

async fn events(app: Router, data: Value) -> Vec<Value> {
    let response = app.oneshot(request("/api/batch", data)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/x-ndjson")
    );
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    std::str::from_utf8(&bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn batch() -> Value {
    let a = " Document A\n".repeat(40);
    let b = " 文档 B\n".repeat(40);
    json!({
        "model":"test", "ctx":4096, "max_tokens":32, "seed":17, "think":"low",
        "prompts":[format!("{a}1"), format!("{b}2"), format!("{a}3"), format!("{b}4")]
    })
}

#[tokio::test]
async fn prefix_scheduling_preserves_inputs_indices_and_streamed_fields() {
    for prefix in [true, false] {
        let (app, mut calls) = fixture(false).await;
        let mut data = batch();
        if !prefix {
            data["order"] = json!("input");
        }
        let mut rows = events(app, data.clone()).await;
        let summary = rows.pop().unwrap();
        assert_eq!(summary["done"], true);
        assert_eq!(summary["reordered"], prefix);
        assert!(summary["elapsed_ms"].is_number());
        let mut indices = Vec::new();
        for row in rows {
            let i = row["index"].as_u64().unwrap() as usize;
            indices.push(i);
            let call = calls.try_recv().unwrap();
            assert_eq!(call["prompt"], data["prompts"][i]);
            assert_eq!(call["model"], "test");
            assert_eq!(call["stream"], true);
            assert_eq!(call["think"], "low");
            assert_eq!(call["options"]["num_ctx"], 4096);
            assert_eq!(call["options"]["num_predict"], 32);
            assert_eq!(call["options"]["seed"], 17);
            assert_eq!(row["response"], format!("答{}", i + 1));
            assert_eq!(row["thinking"], "考虑");
            assert_eq!(row["prompt_tokens"], 100);
            assert_eq!(row["cached_tokens"], 80);
            assert_eq!(row["decoded"], 4);
            assert!(row["ttft_ms"].is_number());
            assert!(row["elapsed_ms"].is_number());
        }
        assert!(calls.is_empty());
        if prefix {
            assert_eq!(indices.len(), 4);
            assert_eq!(indices[0] % 2, indices[1] % 2);
            assert_eq!(indices[2] % 2, indices[3] % 2);
            indices.sort_unstable();
        }
        assert_eq!(indices, [0, 1, 2, 3]);
    }
}

#[tokio::test]
async fn upstream_errors_end_the_batch_without_a_success_summary_or_further_calls() {
    for failure in ["error", "truncated"] {
        let (app, mut calls) = fixture(false).await;
        let mut data = batch();
        data["order"] = json!("input");
        data["prompts"] = json!(["first", failure, "last"]);
        let rows = events(app, data).await;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["index"], 0);
        assert!(rows[1]["error"].is_string());
        assert_ne!(rows[1]["done"], true);
        assert_eq!(calls.try_recv().unwrap()["prompt"], "first");
        assert_eq!(calls.try_recv().unwrap()["prompt"], failure);
        assert!(calls.is_empty());
    }
}

#[tokio::test]
async fn dropping_the_batch_stream_stops_the_queue_and_releases_its_slot() {
    let (app, mut calls) = fixture(false).await;
    let start = || app.clone().oneshot(request("/api/batch", batch()));
    let response = start().await.unwrap();
    let mut stream = response.into_body().into_data_stream();
    let first = stream.next().await.unwrap().unwrap();
    assert!(serde_json::from_slice::<Value>(&first).unwrap()["index"].is_number());
    assert_eq!(
        start().await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    drop(stream);
    assert_eq!(start().await.unwrap().status(), StatusCode::OK);
    assert!(calls.try_recv().is_ok());
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), calls.recv())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn rejects_invalid_batches_before_starting_inference() {
    let (app, calls) = fixture(false).await;
    for (key, bad) in [
        ("model", json!(" ")),
        ("prompts", json!([])),
        ("prompts", json!(["valid", " \n"])),
        ("prompts", json!(vec!["test"; 65])),
        ("max_tokens", json!(0)),
        ("max_tokens", json!(8193)),
        ("ctx", json!(0)),
        ("think", json!("unknown")),
    ] {
        let mut data = batch();
        data[key] = bad;
        let response = app
            .clone()
            .oneshot(request("/api/batch", data))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{key}");
    }
    let mut large = batch();
    large["prompts"] = json!(["x".repeat(8 * 1024 * 1024)]);
    let response = app.oneshot(request("/api/batch", large)).await.unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert!(calls.is_empty());
}

#[tokio::test]
async fn replay_lan_and_cross_site_guards_cover_batch_generation() {
    let (replay, replay_calls) = fixture(true).await;
    let response = replay
        .oneshot(request("/api/batch", batch()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(replay_calls.is_empty());

    let (app, mut calls) = fixture(false).await;
    let remote = ConnectInfo(SocketAddr::from(([192, 168, 1, 9], 3456)));
    let mut unpaired = request("/api/batch", batch());
    unpaired.extensions_mut().insert(remote);
    let mut cross_site = request("/api/batch", batch());
    cross_site
        .headers_mut()
        .insert("sec-fetch-site", "cross-site".parse().unwrap());
    for req in [unpaired, cross_site] {
        let response = app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    assert!(calls.is_empty());

    // Existing proxy operations such as explicit unload must pass through unchanged.
    let unload = json!({"model":"test", "keep_alive":0, "stream":false});
    let mut paired = request("/ollama/api/generate", unload.clone());
    paired.extensions_mut().insert(remote);
    paired
        .headers_mut()
        .insert(COOKIE, "cockpit_key=test-key".parse().unwrap());
    let response = app.oneshot(paired).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(calls.try_recv().unwrap(), unload);
}

#[tokio::test]
async fn shutdown_stops_remaining_work() {
    let (app, mut calls) = fixture(false).await;
    let (stop, notice) = tokio::sync::watch::channel(false);
    let response = app
        .layer(axum::Extension(notice))
        .oneshot(request("/api/batch", batch()))
        .await
        .unwrap();
    let mut stream = response.into_body().into_data_stream();
    stream.next().await.unwrap().unwrap();
    stop.send(true).unwrap();
    assert!(stream.next().await.is_none());
    assert!(calls.try_recv().is_ok());
    assert!(calls.is_empty());
}

#[tokio::test]
async fn cli_preserves_completed_items_on_error_and_returns_nonzero() {
    let (port, mut calls) = ollama().await;
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("prompts.json");
    std::fs::write(&input, r#"["first","error","last"]"#).unwrap();
    let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_ollama-hud"))
        .args([
            "batch",
            "--model",
            "test",
            "--ollama",
            &format!("127.0.0.1:{port}"),
            "--input",
        ])
        .arg(input)
        .output()
        .await
        .unwrap();
    assert!(!output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["summary"]["done"], false);
    assert!(
        report["summary"]["error"]
            .as_str()
            .unwrap()
            .contains("prompt #2")
    );
    assert_eq!(report["results"].as_array().unwrap().len(), 1);
    assert_eq!(report["results"][0]["index"], 0);
    assert_eq!(calls.try_recv().unwrap()["prompt"], "first");
    assert_eq!(calls.try_recv().unwrap()["prompt"], "error");
    assert!(calls.is_empty());
}
