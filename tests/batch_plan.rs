//! Exercise the offline CLI against archived measurements, without Ollama or a GPU.
use ollama_hud::lab::Config;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const ARCHIVE: &str = include_str!("../docs/benchmarks/rtx2080-ab.json");

fn invoke(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ollama-hud"))
        .current_dir(dir)
        .env("OLLAMA_HOST", "127.0.0.1:1")
        .env("COCKPIT_DATA_DIR", dir.join("data"))
        .args(["lab", "--plan", "study.json"])
        .args(args)
        .output()
        .unwrap()
}

fn plan(dir: &Path, args: &[&str]) -> Value {
    let out = invoke(dir, args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn group<'a>(plan: &'a Value, workload: &str) -> &'a Value {
    plan["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["workload"] == workload)
        .unwrap()
}

fn close(value: &Value, expected: f64) {
    assert!(
        (value.as_f64().unwrap() - expected).abs() < 0.001,
        "{value} vs {expected}"
    );
}

#[test]
fn paired_savings_cover_one_reload_only_for_a_long_enough_batch() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("study.json"), ARCHIVE).unwrap();
    let short = plan(dir, &["--requests", "1"]);
    assert_eq!(short["options"]["start"], "off");
    assert_eq!(group(&short, "json")["decision"], "off");

    let medium = plan(dir, &["--requests", "100", "--start", "off"]);
    assert_eq!(group(&medium, "json")["decision"], "off");
    close(&group(&medium, "json")["net_saved_ms"], -6024.37585);
    let uncertain = plan(dir, &["--requests", "216"]);
    assert_eq!(group(&uncertain, "json")["decision"], "retest");
    let long = plan(dir, &["--requests", "217"]);
    let g = group(&long, "json");
    assert_eq!(g["n"], 6);
    assert_eq!(g["decision"], "on");
    // Median of the six paired differences, not the difference of medians.
    close(&g["saving_per_request_ms"], 446.66015);
    close(&g["on"]["load_ms"], 33478.70925);
    close(&g["extra_load_ms"], 50690.39085);
    close(&g["net_saved_ms"], 217. * 446.66015 - 50690.39085);
    assert_eq!(g["break_even_requests"], 114);
    // Max ON startup plus warmups 91934.5027 ms, minimum paired saving 425.225 ms.
    assert_eq!(g["conservative_requests"], 217);
    assert_eq!(group(&long, "mutate_5")["decision"], "retest");

    let cold = plan(dir, &["--start", "cold", "--requests", "100"]);
    // Cold starts pay setup on both arms. Minimum OFF setup is 33831.7696 ms.
    assert_eq!(group(&cold, "json")["conservative_requests"], 137);
}

#[test]
fn recomputes_deadline_counts_and_rejects_failed_pairs_despite_imported_advice() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut study: Value = serde_json::from_str(ARCHIVE).unwrap();
    study["summary"] = json!({"comparisons":[{"workload":"json","recommendation":"recommended",
        "speedup":{"median":999999}}],"groups":[{"workload":"json","on":{"passed":999}}]});
    fs::write(dir.join("study.json"), study.to_string()).unwrap();
    let report = plan(
        dir,
        &["--requests", "100", "--ttft-ms", "150", "--wall-ms", "600"],
    );
    let g = group(&report, "json");
    assert_eq!(g["off"]["passed"], 0);
    assert_eq!(g["on"]["passed"], 6);
    for arm in ["off", "on"] {
        assert_eq!(g[arm]["total"], 6);
        assert_eq!(g[arm]["unknown"], 0);
    }
    let strict = plan(dir, &["--ttft-ms", "63", "--wall-ms", "600"]);
    assert_eq!(group(&strict, "json")["on"]["passed"], 4);
    let failed = study["records"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["workload"] == "json" && r["arm"] == "on")
        .unwrap();
    failed["status"] = json!("error");
    fs::write(dir.join("study.json"), study.to_string()).unwrap();
    let report = plan(dir, &["--requests", "500"]);
    assert_eq!(group(&report, "json")["decision"], "retest");
    assert_eq!(group(&report, "markdown")["decision"], "on");
}

#[test]
fn retest_exports_a_scoped_config_without_personal_notes_or_output_capture() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut study: Value = serde_json::from_str(ARCHIVE).unwrap();
    for key in ["description", "notes"] {
        study[key] = json!("private metadata");
        study["config"][key] = json!("private metadata");
    }
    study["config"]["save_outputs"] = json!(true);
    fs::write(dir.join("study.json"), study.to_string()).unwrap();
    let args = ["--retest", "mutate_5", "--output", "retest.json"];
    let out = invoke(dir, &args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let path = dir.join("retest.json");
    let raw = fs::read_to_string(&path).unwrap();
    assert!(!raw.contains("private metadata"));
    let config: Config = serde_json::from_str(&raw).unwrap();
    config.validate().unwrap();
    assert_eq!(config.mode, "ab");
    assert_eq!(config.models, ["qwen3:8b"]);
    assert_eq!(config.workloads, ["mutate_5"]);
    assert_eq!(config.contexts, [2048]);
    assert!(!config.save_outputs);
    fs::write(&path, "existing file").unwrap();
    assert!(!invoke(dir, &args).status.success());
    assert_eq!(fs::read_to_string(path).unwrap(), "existing file");
}

#[test]
fn refuses_a_non_ab_export_before_creating_output() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut study: Value = serde_json::from_str(ARCHIVE).unwrap();
    study["mode"] = json!("compare");
    study["config"]["mode"] = json!("compare");
    fs::write(dir.join("study.json"), study.to_string()).unwrap();
    let out = invoke(dir, &["--output", "plan.json"]);
    assert!(!out.status.success());
    assert!(!dir.join("plan.json").exists());
}

#[test]
fn missing_warmup_or_latency_and_cross_round_drift_cannot_win() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for case in [
        "warmup", "ttft", "round", "cache", "threads", "segment", "cap", "load",
    ] {
        let mut study: Value = serde_json::from_str(ARCHIVE).unwrap();
        for row in study["records"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter(|r| r["workload"] == "json" && r["round"] == 1)
        {
            match case {
                "warmup" => row["observed"]["warmups"] = json!([]),
                "ttft" => row["ttft_ms"] = Value::Null,
                "round" => row["round"] = json!(3),
                "cache" => row["cached_tokens"] = json!(9999),
                "threads" => row["observed"]["n_threads"] = json!(1),
                "segment" => row["segment_id"] = json!("resumed"),
                "cap" => row["limit_reached"] = json!(true),
                "load" => row["load_id"] = json!("reused"),
                _ => unreachable!(),
            }
        }
        fs::write(dir.join("study.json"), study.to_string()).unwrap();
        let report = plan(dir, &["--requests", "500", "--ttft-ms", "150"]);
        let target = group(&report, "json");
        assert_eq!(target["decision"], "retest", "{case}");
        if case == "ttft" {
            assert_eq!(target["on"]["unknown"], 1);
        }
        if case == "cap" {
            assert_eq!(target["retest_config"]["max_tokens"], 256);
        }
        if case == "warmup" {
            assert!(target["net_saved_ms"].is_null());
        }
    }
}
