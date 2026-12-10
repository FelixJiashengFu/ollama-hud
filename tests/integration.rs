use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::header::{COOKIE, LOCATION, SET_COOKIE};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;

use ollama_hud::log_parser::LogParser;
use ollama_hud::models::{LinkStatus, Snapshot};
use ollama_hud::recorder::{FlightRecorder, LoadedRecording, summarize_recording};
use ollama_hud::server::{bind_free_port, build_router, serve};
use ollama_hud::state::AppState;
use ollama_hud::storage::FlightStore;
use ollama_hud::telemetry::spawn_replay_driver;

#[tokio::test]
async fn replay_server_end_to_end_and_lan_auth_flow() {
    let demo_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("demo/demo.json");
    let rec = LoadedRecording::from_file(&demo_path).expect("load demo.json");
    let state = AppState::new(
        "http://127.0.0.1:11434".into(),
        "server.log".into(),
        true,
        "secretkey123".into(),
        "<!doctype html><html><body>HUD</body></html>".into(),
        true,
        FlightStore::in_memory(),
    );
    spawn_replay_driver(state.clone(), rec, 1.0, 100);
    tokio::time::sleep(Duration::from_millis(200)).await;

    let app = build_router(state);

    // 1. Localhost bypasses LAN key and gets offline SVG QR from /api/lan
    let mut lan_req = Request::builder()
        .uri("/api/lan")
        .body(Body::empty())
        .unwrap();
    lan_req.extensions_mut().insert(ConnectInfo(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        55555,
    )));
    let resp = app.clone().oneshot(lan_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let lan_json: Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), 1024 * 128)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(lan_json["lan"], true);

    // 2. Remote client without key -> 403 Forbidden
    let remote_addr = ConnectInfo(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)),
        44444,
    ));
    let mut denied_req = Request::builder().uri("/").body(Body::empty()).unwrap();
    denied_req.extensions_mut().insert(remote_addr);
    let resp = app.clone().oneshot(denied_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 3. Remote client with ?key=... -> 302 redirect + HttpOnly cookie
    let mut pair_req = Request::builder()
        .uri("/?key=secretkey123")
        .body(Body::empty())
        .unwrap();
    pair_req.extensions_mut().insert(remote_addr);
    let resp = app.clone().oneshot(pair_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FOUND);
    assert_eq!(resp.headers().get(LOCATION).unwrap(), "/");
    let cookie = resp.headers().get(SET_COOKIE).unwrap().to_str().unwrap();
    assert!(cookie.contains("cockpit_key=secretkey123"));
    assert!(cookie.contains("HttpOnly"));

    // 4. Remote client with valid cookie -> 200 OK on /api/snapshot & /metrics
    let mut snap_req = Request::builder()
        .uri("/api/snapshot")
        .header(COOKIE, "cockpit_key=secretkey123")
        .body(Body::empty())
        .unwrap();
    snap_req.extensions_mut().insert(remote_addr);
    let resp = app.clone().oneshot(snap_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let snap: Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), 1024 * 512)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(snap["engine"]["kind"], "rust");
    assert_eq!(snap["engine"]["replay"], true);
    assert!(snap["models"].as_array().is_some_and(|a| !a.is_empty()));

    let mut met_req = Request::builder()
        .uri("/metrics")
        .header(COOKIE, "cockpit_key=secretkey123")
        .body(Body::empty())
        .unwrap();
    met_req.extensions_mut().insert(remote_addr);
    let resp = app.clone().oneshot(met_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mtext = String::from_utf8(
        axum::body::to_bytes(resp.into_body(), 1024 * 256)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(mtext.contains("ollama_hud_up 1"));
    assert!(mtext.contains("ollama_hud_replay 1"));
    assert!(mtext.contains("ollama_hud_gpu_memory_used_mib"));

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ollama/api/tags")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);

    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/ollama/api/delete")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn server_shutdown_closes_open_event_stream() {
    let (listener, port) = bind_free_port(false, 0).await.unwrap();
    assert_ne!(port, 0);
    let state = AppState::new(
        "http://127.0.0.1:11434".into(),
        "server.log".into(),
        false,
        String::new(),
        "<html>HUD</html>".into(),
        true,
        FlightStore::in_memory(),
    );
    let (stop, signal) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(serve(state, listener, port, async {
        let _ = signal.await;
    }));
    let mut sse = reqwest::get(format!("http://127.0.0.1:{port}/api/stream"))
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(sse.chunk().await.unwrap().is_some());
    stop.send(()).unwrap();
    let remaining = tokio::time::timeout(Duration::from_secs(2), sse.chunk())
        .await
        .unwrap()
        .unwrap();
    assert!(remaining.is_none());
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[test]
fn black_box_recorder_sanitizes_and_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let out_file = dir.path().join("flight.json");

    let mut rec = FlightRecorder::new(100);
    rec.start(1_000_000);
    for i in 0..3 {
        let mut s = Snapshot {
            t: 1_000_000 + i * 250,
            ollama: "http://127.0.0.1:11434".into(),
            link: LinkStatus {
                ok: true,
                version: Some("0.40.8".into()),
                err: None,
                since: 999_000,
            },
            ..Default::default()
        };
        s.log.path = r"C:\Users\SecretUsername\AppData\Local\Ollama\server.log".into();
        rec.push(s);
    }
    rec.stop();

    let count = rec.save_to_file(&out_file, &[], &[]).unwrap();
    assert_eq!(count, 3);

    let raw = std::fs::read_to_string(&out_file).unwrap();
    assert!(!raw.contains("SecretUsername"));
    assert!(raw.contains(r"C:\\Users\\you\\AppData"));

    let reloaded = LoadedRecording::from_file(&out_file).unwrap();
    assert_eq!(reloaded.frames.len(), 3);

    let summary = summarize_recording(&out_file).unwrap();
    assert_eq!(summary["frames"], 3);
}

#[test]
fn parses_macos_metal_and_linux_rocm_logs() {
    let mut p = LogParser::default();
    p.ingest_chunk(
        r#"
time=2026-12-05T10:00:00.000Z level=INFO msg="starting llama-server" args="--port=51234"
load_backend: loaded Metal backend from /Applications/Ollama.app/libggml-metal.dylib
ggml_metal_device_init: GPU name: Apple M2 Max
offloaded 40/40 layers to GPU
load_tensors: Metal0 model buffer size = 7100.00 MiB
llama-server started in 2.15 seconds
task 1 | new prompt, n_ctx_slot = 8192, task.n_tokens = 64
cancel task, id_task = 1
"#,
    );
    let load = p.get_load(51234).unwrap();
    assert_eq!(load.backends, vec!["Metal"]);
    assert_eq!(load.device.as_deref(), Some("Apple M2 Max (Metal)"));
    assert_eq!(load.layers_gpu, Some(40));
    assert_eq!(load.layers_total, Some(40));
    let task = p.get_task(51234, 1).unwrap();
    assert_eq!(task.cancelled, Some(true));
}
