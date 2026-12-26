//! Exercise the real Rust router and embedded, public, measured data. No GPU.
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use ollama_hud::{server::build_router, state::AppState, storage::FlightStore};
use serde_json::{Value, json};
use std::net::SocketAddr;
use tower::ServiceExt;

fn router(replay: bool) -> (tempfile::TempDir, Router) {
    let dir = tempfile::tempdir().unwrap();
    let store = FlightStore::load(dir.path().join("flights.jsonl"));
    let state = AppState::new(
        "http://127.0.0.1:1".into(),
        dir.path().join("no.log"),
        false,
        String::new(),
        String::new(),
        replay,
        store,
    );
    (dir, build_router(state))
}
async fn request(app: &Router, path: &str, data: Option<Value>, expected: u16) -> Value {
    let mut b = Request::builder()
        .uri(format!("/api/lab{path}"))
        .header("host", "127.0.0.1:8812");
    let body = if let Some(d) = data {
        b = b
            .method("POST")
            .header("origin", "http://127.0.0.1:8812")
            .header("content-type", "application/json");
        Body::from(d.to_string())
    } else {
        Body::empty()
    };
    let res = app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = to_bytes(res.into_body(), 64 * 1024 * 1024).await.unwrap();
    assert_eq!(
        status.as_u16(),
        expected,
        "{path} {}",
        String::from_utf8_lossy(&bytes[..bytes.len().min(250)])
    );
    if path.ends_with("/csv") {
        return json!(String::from_utf8(bytes.into()).unwrap());
    }
    serde_json::from_slice(&bytes).unwrap()
}

fn example() -> Value {
    single_pair(0)
}

fn single_pair(index: usize) -> Value {
    let mut v: Value =
        serde_json::from_str(include_str!("../docs/benchmarks/rtx2080-ab.json")).unwrap();
    // Represent one complete, independent two-request schedule.
    let pair = v["summary"]["pairs"][index]["pair"].clone();
    v["records"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r["pair"] == pair);
    v["config"]["workloads"] = json!([v["records"][0]["workload"]]);
    v["config"]["repeats"] = json!(1);
    v["progress"]["done"] = json!(2);
    v["progress"]["total"] = json!(2);
    v["summary"] = json!({"pairs":[{"speedup":999999}]});
    v
}

#[tokio::test]
async fn interrupted_archives_stay_descriptive_across_reimports() {
    let (_dir, app) = router(false);
    let mut archive = example();
    let fingerprint = archive["id"].clone();
    archive["status"] = json!("interrupted");
    archive["data_quality"] = json!("partial");
    archive["source_status"] = json!("completed");
    archive["source_data_quality"] = json!("measured");
    for _ in 0..2 {
        let header = request(&app, "/import", Some(archive), 201).await;
        let id = header["id"].as_str().unwrap();
        archive = request(&app, &format!("/experiments/{id}/raw"), None, 200).await;
        assert_eq!(archive["source_id"], fingerprint);
        assert_eq!(archive["source_status"], "interrupted");
        assert_eq!(archive["source_data_quality"], "partial");
    }
}

#[tokio::test]
async fn history_recomputes_ignoring_imported_claims_and_bounds_csv() {
    let (_dir, app) = router(false);
    let imported = example();
    let header = request(&app, "/import", Some(imported.clone()), 201).await;
    assert_eq!(header["status"], "imported");
    let id = header["id"].as_str().unwrap();
    let path = format!("/experiments/{id}");
    let v = request(&app, &path, None, 200).await;
    let pair = &v["summary"]["pairs"][0];
    let ratio = pair["off_ms"].as_f64().unwrap() / pair["on_ms"].as_f64().unwrap();
    assert_eq!(pair["speedup"], ratio);
    assert_eq!(v["records"].as_array().unwrap().len(), 2);
    let raw = request(&app, &format!("{path}/raw"), None, 200).await;
    assert_eq!(raw["records"], v["records"]);
    assert!(raw.get("summary").is_none());
    let csv = request(&app, &format!("{path}/csv"), None, 200).await;
    assert_eq!(csv.as_str().unwrap().lines().count(), 3);
    assert!(csv.as_str().unwrap().contains("drafts.accepted"));
    let edited = request(
        &app,
        &path,
        Some(json!({"action":"edit","name":"试验","notes":"Local","threshold_pct":13.5})),
        200,
    )
    .await;
    assert_eq!(edited["name"], "试验");
    let favorite = request(&app, &path, Some(json!({"action":"favorite"})), 200).await;
    assert_eq!(favorite["favorite"], true);
    let reread = request(&app, "/experiments", None, 200).await;
    assert_eq!(reread[0]["favorite"], true);
    let baseline = request(&app, &path, Some(json!({"action":"baseline"})), 200).await;
    assert_eq!(baseline["baseline"], true);
    assert_eq!(baseline["threshold_pct"], 13.5);
    let alt = request(&app, "/import", Some(imported), 201).await;
    assert_ne!(alt["id"], header["id"]);
    let c = request(
        &app,
        "/compare",
        Some(json!({"baseline":id,"candidate":alt["id"]})),
        200,
    )
    .await;
    assert_eq!(c["comparable"], false);
    request(&app, "/combine", Some(json!({"ids":[id,alt["id"]]})), 400).await;
    let list = request(&app, "/experiments", None, 200).await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert!(list[0].get("records").is_none());
    request(&app, &path, Some(json!({"action":"resume"})), 400).await;
}

#[tokio::test]
async fn unverified_import_never_becomes_a_regression_baseline() {
    let (_dir, app) = router(false);
    let mut archive = example();
    archive["records"][1]["verified"] = json!(false);
    let header = request(&app, "/import", Some(archive), 201).await;
    let path = format!("/experiments/{}", header["id"].as_str().unwrap());
    assert_eq!(header["coverage"]["complete"], false);
    request(&app, &path, Some(json!({"action":"baseline"})), 400).await;
    let old = serde_json::from_str(include_str!("../docs/benchmarks/m2-parallel.json")).unwrap();
    let h = request(&app, "/import", Some(old), 201).await;
    assert_eq!(h["coverage"]["valid_pairs"], 0);
    assert_eq!(h["coverage"]["excluded_pairs"], 15);
}

#[tokio::test]
async fn input_validation_never_starts_bad_experiments() {
    let (_dir, app) = router(false);
    request(
        &app,
        "/experiments",
        Some(json!({"models":["../model"]})),
        400,
    )
    .await;
    request(
        &app,
        "/experiments",
        Some(json!({"models":["cloud:cloud"]})),
        400,
    )
    .await;
    request(
        &app,
        "/experiments",
        Some(json!({"models":["x"],"repeats":0})),
        400,
    )
    .await;
    request(&app, "/experiments/not-an-id", None, 400).await;
    let mut bad = example();
    bad["records"][1]["drafts"] =
        json!({"status":"measured","accepted":12,"generated":11,"rejected":0});
    request(&app, "/import", Some(bad), 400).await;
    let mut dup = example();
    dup["records"][1]["id"] = dup["records"][0]["id"].clone();
    request(&app, "/import", Some(dup), 400).await;
    assert_eq!(request(&app, "/experiments", None, 200).await, json!([]));
}

#[tokio::test]
async fn replay_and_lan_do_not_allow_local_history_or_engine_writes() {
    let (_dir, app) = router(true);
    request(
        &app,
        "/experiments",
        Some(json!({"models":["qwen3:8b"]})),
        409,
    )
    .await;
    request(&app, "/import", Some(example()), 409).await;
    let caps = request(&app, "/capabilities", None, 200).await;
    assert_eq!(caps["enabled"], false);
    let (_dir2, app) = router(false);
    for (ip, host, origin) in [
        ("192.168.1.42:6000", "localhost", "http://localhost"),
        ("127.0.0.1:6000", "example.org", "http://example.org"),
        ("127.0.0.1:6000", "127.0.0.1:8812", "https://other.invalid"),
    ] {
        let mut req = Request::builder()
            .uri("/api/lab/experiments")
            .header("host", host)
            .header("origin", origin)
            .body(Body::empty())
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(ip.parse::<SocketAddr>().unwrap()));
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }
}

#[tokio::test]
async fn published_controls_are_read_only_and_embedded_in_the_binary() {
    let (_dir, app) = router(true);
    for (path, count) in [
        ("/docs/benchmarks/m2-planner.json", 24),
        ("/docs/benchmarks/rtx2080-input.json", 24),
        ("/docs/benchmarks/rtx2080-format.json", 24),
        ("/docs/benchmarks/rtx2080-edits.json", 48),
        ("/docs/benchmarks/rtx2080-rejected.json", 48),
    ] {
        let r = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["content-type"], "application/json");
        let data: Value =
            serde_json::from_slice(&to_bytes(r.into_body(), 2 * 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(data["records"].as_array().unwrap().len(), count * 2);
        assert_eq!(data["summary"]["pairs"].as_array().unwrap().len(), count);
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), 405);
    }
}

#[tokio::test]
async fn embedded_modules_do_not_depend_on_runtime_files() {
    let (_dir, app) = router(true);
    for path in [
        "app.mjs",
        "studio.mjs",
        "export.mjs",
        "analytics.mjs",
        "planner.mjs",
        "inspect.mjs",
        "ui.mjs",
        "data.mjs",
        "charts.mjs",
        "views.mjs",
        "lab.css",
        "unknown.mjs",
    ] {
        let req = Request::builder()
            .uri(format!("/web/lab/{path}"))
            .body(Body::empty())
            .unwrap();
        let r = app.clone().oneshot(req).await.unwrap();
        if path == "unknown.mjs" {
            assert_eq!(r.status(), 404);
            continue;
        }
        assert_eq!(r.status(), 200);
        assert!(
            r.headers()["content-type"]
                .to_str()
                .unwrap()
                .contains(if path.ends_with("css") {
                    "text/css"
                } else {
                    "javascript"
                })
        );
        assert!(
            !to_bytes(r.into_body(), 2 * 1024 * 1024)
                .await
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn failed_and_incomplete_archives_remain_viewable_but_cannot_be_pooled() {
    let (_dir, app) = router(false);
    let good = request(&app, "/import", Some(example()), 201).await;
    assert_eq!(good["coverage"]["schedule_complete"], true);
    let original = single_pair(1);
    for mode in ["failed", "stopped", "no_source", "short", "wrong_total"] {
        let mut data = original.clone();
        match mode {
            "no_source" => {
                data["status"] = json!("imported");
                data["source_status"] = Value::Null;
            }
            "short" => data["config"]["repeats"] = json!(2),
            "wrong_total" => data["progress"]["total"] = json!(4),
            _ => {
                data["status"] = json!(mode);
                data["source_status"] = json!("completed");
            }
        }
        for _ in 0..2 {
            let header = request(&app, "/import", Some(data), 201).await;
            let id = header["id"].as_str().unwrap();
            assert_eq!(
                header["coverage"]["schedule_complete"],
                !matches!(mode, "short" | "wrong_total")
            );
            data = request(&app, &format!("/experiments/{id}"), None, 200).await;
            assert_eq!(data["summary"]["pairs"].as_array().unwrap().len(), 1);
            assert_eq!(data["records"], original["records"]);
            request(&app, "/combine", Some(json!({"ids":[good["id"],id]})), 400).await;
        }
    }
}

#[tokio::test]
async fn combining_disjoint_record_sets_is_transient_and_provenance_preserving() {
    let (_dir, app) = router(false);
    let mut ids = Vec::<Value>::new();
    for i in 0..2 {
        let header = request(&app, "/import", Some(single_pair(i)), 201).await;
        ids.push(header["id"].clone());
    }
    let view = request(&app, "/combine", Some(json!({"ids":ids})), 200).await;
    assert_eq!(view["summary"]["pairs"].as_array().unwrap().len(), 2);
    assert_eq!(view["records"].as_array().unwrap().len(), 4);
    for row in view["records"].as_array().unwrap() {
        assert!(ids.contains(&row["experiment_id"]));
    }
    request(&app, "/import", Some(view), 400).await;
    assert_eq!(
        request(&app, "/experiments", None, 200)
            .await
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let mut archive = single_pair(2);
    archive["hardware"]["driver"] = json!("different");
    let other = request(&app, "/import", Some(archive), 201).await;
    request(
        &app,
        "/combine",
        Some(json!({"ids":[ids[0],other["id"]]})),
        400,
    )
    .await;
}

#[tokio::test]
async fn planner_shares_local_guards_and_never_enqueues_work() {
    let (_dir, app) = router(false);
    for bad in [
        json!({}),
        json!({"id":"invalid","example":"ab"}),
        json!({"example":"missing"}),
        json!({"example":"ab","requests":0}),
        json!({"example":"ab","requests":1000001}),
        json!({"example":"ab","wall_ms":-2}),
        json!({"example":"ab","ttft_ms":0}),
        json!({"example":"ab","start":"auto"}),
        json!({"example":"ab","config":{}}),
    ] {
        request(&app, "/plan", Some(bad), 400).await;
    }
    for name in ["ab", "edits", "rejected", "format", "input"] {
        let v = request(
            &app,
            "/plan",
            Some(json!({"example":name,"requests":250})),
            200,
        )
        .await;
        assert_eq!(v["options"]["requests"], 250);
        let groups = v["groups"].as_array().unwrap();
        assert!(!groups.is_empty());
        if name == "rejected" {
            assert!(groups.iter().all(|g| g["decision"] == "retest"));
        } else {
            assert!(groups.iter().any(|g| g["decision"] == "on"), "{name}");
        }
    }
    assert_eq!(request(&app, "/experiments", None, 200).await, json!([]));
    let study = request(&app, "/import", Some(example()), 201).await;
    let v = request(&app, "/plan", Some(json!({"id":study["id"]})), 200).await;
    assert_eq!(v["groups"][0]["decision"], "retest");
    assert_eq!(v["groups"][0]["retest_config"]["repeats"], 6);
    assert_eq!(
        request(&app, "/experiments", None, 200)
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let (_replay, replay) = router(true);
    request(&replay, "/plan", Some(json!({"example":"ab"})), 409).await;
}

#[tokio::test]
async fn public_m2_plans_match_recomputation_from_measured_rows() {
    let (_dir, app) = router(false);
    let example: Value =
        serde_json::from_str(include_str!("../docs/benchmarks/m2-planner.json")).unwrap();
    let plans = example["demo_plans"].as_array().unwrap();
    assert_eq!(plans.len(), 3);
    for (recorded, (n, choice)) in plans.iter().zip([(1, "off"), (20, "retest"), (100, "on")]) {
        let current = request(
            &app,
            "/plan",
            Some(json!({"example":"m2","requests":n})),
            200,
        )
        .await;
        assert_eq!(current["options"], recorded["options"]);
        assert_eq!(current["groups"].as_array().unwrap().len(), 4);
        for (actual, saved) in current["groups"]
            .as_array()
            .unwrap()
            .iter()
            .zip(recorded["groups"].as_array().unwrap())
        {
            for key in [
                "workload",
                "n",
                "decision",
                "break_even_requests",
                "conservative_requests",
                "retest_config",
            ] {
                assert_eq!(actual[key], saved[key], "{key} for {n}");
            }
            if actual["workload"] == "correction" {
                assert_eq!(actual["decision"], choice);
                assert!(
                    (actual["net_saved_ms"].as_f64().unwrap()
                        - saved["net_saved_ms"].as_f64().unwrap())
                    .abs()
                        < 1e-6
                );
            } else {
                assert_eq!(actual["decision"], "retest");
            }
        }
    }
}
