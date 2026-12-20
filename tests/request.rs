//! Transport regression tests. The HTTP fixture supplies *fixed* counters,
//! and is deliberately independent of any installed model or real server log.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, State};
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use ollama_hud::models::{RunnerView, Snapshot, TaskInfo};
use ollama_hud::recorder::LoadedRecording;
use ollama_hud::server::{bind_free_port, build_router};
use ollama_hud::state::AppState;
use ollama_hud::storage::FlightStore;
use serde_json::{Value, json};
use tokio::process::Command;
use tower::ServiceExt;

struct Source {
    next: AtomicU64,
    path: PathBuf,
}

async fn generation(State(source): State<Arc<Source>>, Json(body): Json<Value>) -> Body {
    let id = source.next.fetch_add(1, Ordering::Relaxed);
    let prompt = body["prompt"].as_str().unwrap_or("");
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(&source.path)
        .unwrap();
    writeln!(
        file,
        "slot operator(): id 0 | task {id} | new prompt, task.n_tokens = 8"
    )
    .unwrap();
    if prompt == "concurrent" {
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    if prompt == "partial" {
        writeln!(file, "srv cancel task, id_task = {id}").unwrap();
        return Body::from("{\"done\":false,\"response\":\"incomplete\"}\n");
    }
    writeln!(
        file,
        "slot print_timing: id 0 | task {id} | eval time = 12.32 ms / 4 tokens"
    )
    .unwrap();
    if !matches!(prompt, "absent" | "zero") {
        writeln!(file,"slot print_timing: id 0 | task {id} | draft acceptance = 0.50000 ( 2 accepted / 4 generated)").unwrap();
    }
    writeln!(
        file,
        "slot release: id 0 | task {id} | stop processing: n_tokens = 11, truncated = 0"
    )
    .unwrap();
    let mut terminal = json!({
        "done":true,"done_reason":"length","eval_count":4,"prompt_eval_count":8,
        "prompt_eval_cached_count":2,"prompt_eval_duration":1_500_000,"eval_duration":12_320_000,
        "total_duration":16_210_000
    });
    if prompt == "zero" {
        terminal["timings"] = json!({"draft_n":0,"draft_n_accepted":0});
    }
    let text = json!({"response":"answer_value_must_stay_private"});
    Body::from(format!("{text}\n{terminal}\n"))
}

async fn tags() -> Json<Value> {
    Json(json!({"models":[{"name":"test:latest","details":{"quantization_level":"Q4_K_M"}}]}))
}

async fn fixture(path: &Path) -> String {
    let (listener, port) = bind_free_port(false, 0).await.unwrap();
    fs::write(
        path,
        concat!(
            "msg=\"starting llama-server\" args=\"--port 9000\"\n",
            "spec common_specu: adding speculative implementation 'ngram-simple'\n",
            "srv load_model: speculative decoding context initialized\n"
        ),
    )
    .unwrap();
    let router = Router::new()
        .route("/api/tags", get(tags))
        .route("/api/generate", post(generation))
        .with_state(Arc::new(Source {
            path: path.to_owned(),
            next: AtomicU64::new(10),
        }));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("127.0.0.1:{port}")
}

async fn send(app: &Router, route: &str, data: Option<Value>, expected: StatusCode) -> String {
    let request = if let Some(body) = data {
        Request::post(route)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    } else {
        Request::get(route).body(Body::empty()).unwrap()
    };
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), expected);
    String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

async fn generate(app: &Router, prompt: &str) -> Value {
    let body = json!({"model":"test","stream":true,"prompt":prompt});
    let response = send(app, "/ollama/api/generate", Some(body), StatusCode::OK).await;
    let lines: Vec<Value> = response
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert!(lines[0].get("drafts").is_none());
    lines.last().unwrap().clone()
}

fn task_state(replay: bool) -> Arc<AppState> {
    let state = AppState::new(
        "http://127.0.0.1:11434".into(),
        "fixture.log".into(),
        true,
        "test-session".into(),
        String::new(),
        replay,
        FlightStore::in_memory(),
    );
    {
        let mut inner = state.inner.write().unwrap();
        let log = &mut inner.log_parser;
        log.ingest_chunk("msg=\"starting llama-server\" args=\"--port 9000\"\n");
        for i in 0..502 {
            log.ingest_chunk(&format!(
                "task {i} | new prompt, n_ctx_slot = 512, task.n_tokens = 16\n"
            ));
        }
        log.ingest_chunk(
            "task 501 | draft acceptance = 0.5 (2 accepted / 4 generated)\n\
            task 501 | stop processing: n_tokens = 18, truncated = 0\n",
        );
    }
    state
}

#[tokio::test]
async fn draft_download_is_bounded_loopback_only_and_uses_fractional_csv_ratios() {
    let app = build_router(task_state(false));
    let raw = send(&app, "/api/drafts?limit=2", None, StatusCode::OK).await;
    let data: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(data["source"], "live");
    assert_eq!(data["total"], 500);
    assert_eq!(data["schema_version"], 1);
    assert_eq!(data["tasks"].as_array().unwrap().len(), 2);
    assert_eq!(data["tasks"][0]["id"], 501);
    assert_eq!(data["tasks"][1]["id"], 500);
    assert_eq!(data["tasks"][0]["drafts"]["acceptance"], 0.5);
    assert!(data["tasks"][1]["drafts"]["acceptance"].is_null());
    assert!(!raw.contains("fixture.log"));
    let csv = send(&app, "/api/drafts.csv?limit=2", None, StatusCode::OK).await;
    let mut lines = csv.lines();
    let headers: Vec<_> = lines.next().unwrap().split(',').collect();
    let i = headers
        .iter()
        .position(|k| *k == "acceptance_ratio")
        .unwrap();
    let first: Vec<_> = lines.next().unwrap().split(',').collect();
    let second: Vec<_> = lines.next().unwrap().split(',').collect();
    assert_eq!(first.len(), headers.len());
    assert_eq!(first[i], "0.5");
    assert_eq!(second[i], "");
    assert_eq!(lines.next(), None);
    for bad in [
        "/api/drafts?limit=501",
        "/api/drafts.csv?limit=0",
        "/api/drafts?limit=x",
    ] {
        send(&app, bad, None, StatusCode::BAD_REQUEST).await;
    }
    for path in ["/api/drafts", "/api/drafts.csv"] {
        let mut off_host = Request::get(path)
            .header("cookie", "cockpit_key=test-session")
            .body(Body::empty())
            .unwrap();
        off_host
            .extensions_mut()
            .insert(ConnectInfo(std::net::SocketAddr::from((
                [192, 168, 1, 20],
                3300,
            ))));
        let hostile_host = Request::get(path)
            .header("host", "example.org")
            .body(Body::empty())
            .unwrap();
        let cross_site = Request::get(path)
            .header("sec-fetch-site", "cross-site")
            .body(Body::empty())
            .unwrap();
        for req in [off_host, hostile_host, cross_site] {
            let response = app.clone().oneshot(req).await.unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
        let response = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.headers()["cache-control"], "no-store");
    }
}

#[tokio::test]
async fn replay_draft_export_never_falls_back_to_local_task_history() {
    let state = task_state(true);
    let app = build_router(state.clone());
    let empty = send(&app, "/api/drafts", None, StatusCode::OK).await;
    let empty: Value = serde_json::from_str(&empty).unwrap();
    assert_eq!(empty["source"], "replay");
    assert_eq!(empty["tasks"], json!([]));
    state.inner.write().unwrap().replay_snap = Some(Snapshot {
        runners: vec![RunnerView {
            port: 6001,
            recent_tasks: vec![TaskInfo {
                port: 6001,
                id: 8,
                request_id: Some("=unsafe".into()),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    });
    let raw = send(&app, "/api/drafts", None, StatusCode::OK).await;
    let history: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(history["total"], 1);
    assert_eq!(history["tasks"][0]["id"], 8);
    assert_eq!(history["tasks"][0]["port"], 6001);
    let csv = send(&app, "/api/drafts.csv", None, StatusCode::OK).await;
    assert_eq!(csv.lines().count(), 2);
    assert!(csv.contains("\"'=unsafe\""));
    assert!(!csv.contains("9000"));
}

#[tokio::test]
async fn proxy_archive_preserves_zero_absence_and_distinct_parallel_ids_without_private_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let host = fixture(&path).await;
    let state = AppState::new(
        format!("http://{host}"),
        path,
        false,
        String::new(),
        String::new(),
        false,
        FlightStore::load(dir.path().join("flights.jsonl")),
    );
    let app = build_router(state.clone());
    let partial = generate(&app, "partial").await;
    assert_eq!(partial["done"], false);
    assert!(partial.get("request_id").is_none());
    let full = generate(&app, "private_question_omitted").await;
    assert_eq!(full["drafts"]["accepted"], 2);
    assert_eq!(full["drafts"]["task_id"], 11);
    let absent = generate(&app, "absent").await;
    assert_eq!(absent["drafts"]["status"], "unavailable");
    assert!(absent["drafts"]["generated"].is_null());
    let zero = generate(&app, "zero").await;
    assert_eq!(zero["drafts"]["generated"], 0);
    assert!(zero["drafts"]["acceptance"].is_null());
    let (a, b) = tokio::join!(generate(&app, "concurrent"), generate(&app, "concurrent"));
    assert_ne!(a["request_id"], b["request_id"]);
    assert_eq!(a["drafts"]["status"], "ambiguous");
    assert_eq!(b["drafts"]["status"], "ambiguous");
    for row in [&full, &absent, &zero, &a, &b] {
        let mut record = json!({"start":1000,"model":"test","requestId":row["request_id"],
            "drafts":row["drafts"],"port":row["runner_port"],"speculative":row["speculative"],"decoded":4});
        send(
            &app,
            "/api/flights",
            Some(record.clone()),
            StatusCode::CREATED,
        )
        .await;
        record["drafts"]["acceptance"] = json!(2.0);
        send(&app, "/api/flights", Some(record), StatusCode::BAD_REQUEST).await;
    }
    let rows = send(&app, "/api/flights", None, StatusCode::OK).await;
    assert_eq!(
        serde_json::from_str::<Value>(&rows)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        5
    );
    let snapshot = state.build_snapshot();
    {
        let mut inner = state.inner.write().unwrap();
        inner.recorder.start(0);
        inner.recorder.push(snapshot);
    }
    let archive = send(&app, "/api/record/export", None, StatusCode::OK).await;
    assert!(!archive.contains("private_question_omitted"));
    assert!(!archive.contains("answer_value_must_stay_private"));
    let replay = dir.path().join("session.json");
    fs::write(&replay, archive).unwrap();
    let loaded = LoadedRecording::from_file(&replay).unwrap();
    assert_eq!(loaded.flights.len(), 5);
    assert_eq!(
        loaded
            .flights
            .iter()
            .filter(|r| r.drafts.as_ref().unwrap().generated == Some(0))
            .count(),
        1
    );
}

fn cli(subcommand: &str, host: &str, log: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ollama-hud"));
    cmd.args([subcommand, "--ollama", host, "--model", "test", "--log"])
        .arg(log);
    cmd
}

#[tokio::test]
async fn bench_binds_request_ids_to_csv_and_json_and_never_saves_private_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let json_path = dir.path().join("run.json");
    let csv_path = dir.path().join("run.csv");
    let host = fixture(&path).await;
    let output = cli("bench", &host, &path)
        .args([
            "--prompt",
            "private_question_omitted",
            "--repeat",
            "2",
            "--json",
        ])
        .arg(&json_path)
        .arg("--csv")
        .arg(&csv_path)
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let raw = fs::read_to_string(json_path).unwrap();
    let csv = fs::read_to_string(csv_path).unwrap();
    for text in [&raw, &csv] {
        assert!(!text.contains("private_question_omitted"));
        assert!(!text.contains("answer_value_must_stay_private"));
        assert!(!text.contains("server.log"));
    }
    let report: Value = serde_json::from_str(&raw).unwrap();
    let runs = report["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2);
    assert_ne!(
        runs[0]["record"]["requestId"],
        runs[1]["record"]["requestId"]
    );
    let mut lines = csv.lines();
    let header = lines.next().unwrap().split(',').collect::<Vec<_>>();
    for (i, row) in runs.iter().enumerate() {
        let rec = &row["record"];
        assert_eq!(rec["drafts"]["task_id"], 10 + i);
        assert_eq!(rec["drafts"]["slot_id"], 0);
        assert_eq!(rec["drafts"]["acceptance"], 0.5);
        assert_eq!(rec["drafts"]["rejected"], 2);
        assert_eq!(rec["speculative"], "ngram-simple");
        assert_eq!(rec["quantization"], "Q4_K_M");
        assert_eq!(rec["cached"], 2);
        assert_eq!(rec["ppRate"], 4000.0);
        assert_eq!(rec["port"], 9000);
        assert!(rec["wallMs"].is_number());
        let row = lines.next().unwrap().split(',').collect::<Vec<_>>();
        assert_eq!(row.len(), header.len());
        let cell =
            |label: &str| row[header.iter().position(|x| *x == label).unwrap()].trim_matches('"');
        assert_eq!(cell("request_id"), rec["requestId"].as_str().unwrap());
        assert_eq!(cell("acceptance_pct"), "50.000000");
        assert_eq!(cell("draft_accepted"), "2");
        assert_eq!(cell("contribution_pct"), "");
        assert_eq!(cell("verification_steps"), "");
    }
    assert_eq!(lines.next(), None);
}

#[tokio::test]
async fn serial_batch_reports_attribution_duplicate_reuse_is_not_a_second_measurement() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let input = dir.path().join("input.json");
    fs::write(&input, r#"["a","b","a"]"#).unwrap();
    let host = fixture(&path).await;
    let output = cli("batch", &host, &path)
        .args([
            "--seed",
            "42",
            "--ctx",
            "512",
            "--merge-duplicates",
            "--input",
        ])
        .arg(&input)
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows = report["results"].as_array().unwrap();
    assert_eq!(rows[0]["drafts"]["status"], "measured");
    assert_eq!(rows[0]["ctx"], 512);
    assert_eq!(rows[0]["model"], "test");
    assert!(rows[0]["started_ms"].is_number());
    assert_eq!(rows[0]["runner_port"], 9000);
    assert_eq!(rows[1]["drafts"]["task_id"], 11);
    assert_ne!(rows[0]["request_id"], rows[1]["request_id"]);
    assert_eq!(rows[2]["reused_from"], 0);
    for k in [
        "drafts",
        "request_id",
        "speculative",
        "runner_port",
        "started_ms",
    ] {
        assert!(rows[2].get(k).is_none());
    }
}

#[tokio::test]
async fn concurrent_batch_refuses_to_guess_http_identity_from_log_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let input = dir.path().join("input.json");
    fs::write(&input, r#"["concurrent","concurrent"]"#).unwrap();
    let host = fixture(&path).await;
    let output = cli("batch", &host, &path)
        .args(["--parallel", "2", "--input"])
        .arg(&input)
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows = report["results"].as_array().unwrap();
    for row in rows {
        assert_eq!(row["drafts"]["status"], "ambiguous");
        assert_eq!(row["drafts"]["accepted"], Value::Null);
        assert_eq!(row["drafts"]["task_id"], Value::Null);
    }
}
