use super::*;

/// Deliberately synthetic fixtures. Keep the test data out of the product and
/// all exported studies.
fn request(i: usize, on: bool) -> Value {
    let arm = if on { "on" } else { "off" };
    let ms = if on { 500.0 } else { 1_000.0 };
    let mut r = json!({
        "id":format!("{arm}-{i}"),"model":"fixture","digest":"abc","architecture":"test",
        "quantization":"Q4","parameters":100,"workload":"copy","ctx":2048,
        "parallel":1,"max_tokens":128,"seed":42,"temperature":0,
        "params":{"ctx":2048,"cache":"cold","parallel":1,"speculative":on,"backend":"fixture","batch":512},
        "round":i,"pair":format!("pair-{i}"),"arm":arm,"order":if i.is_multiple_of(2) {"AB"} else {"BA"},
        "implementation":if on {"ngram-simple"} else {"none"},"verified":true,
        "started_ms":i*5000+if on{2000}else{0},"status":"ok","wall_ms":ms,"ttft_ms":if on{80}else{100},
        "load_ms":50,"request_load_ms":2,"prefill_ms":10,"prompt_tokens":32,"cached_tokens":0,
        "decoded":100,"decode_tps":if on{240}else{120},"output_hash":"a","prompt_hash":"b",
        "quality":{"passed":true},"peak_memory_mib":300,"energy_j":if on {45}else{60},
        "energy_source":"fixture","chars_per_s":100,"bytes_per_s":200
    });
    if on {
        r["drafts"] = json!({"status":"measured","generated":80,"accepted":60,"rejected":20,
                             "verification_steps":12});
    }
    r
}

fn experiment(n: usize) -> Value {
    let mut rows = Vec::new();
    for i in 1..=n {
        rows.extend([request(i, true), request(i, false)]);
    }
    json!({"config":{"mode":"ab"},"hardware":{"fingerprint":"test"},
        "status":"completed","data_quality":"measured",
        "progress":{"done":rows.len(),"total":rows.len()},"records":rows})
}

#[test]
fn measured_ratios_do_not_depend_on_acceptance_or_completion_order() {
    let data = summarize(&experiment(6));
    assert_eq!(data["pairs"].as_array().unwrap().len(), 6);
    let p = &data["pairs"][0];
    assert_eq!(p["on_id"], "on-1");
    assert_eq!(p["acceptance_pct"], 75.0);
    assert_eq!(p["rejection_pct"], 25.0);
    assert!(p["contribution_pct"].is_null());
    assert_eq!(p["accepted_per_step"], 5.0);
    assert_eq!(p["accepted_per_s"], 120.0);
    assert_eq!(p["speedup"], 2.0);
    assert_eq!(p["throughput_speedup"], 2.0);
    assert_eq!(p["saved_ms"], 500.0);
    assert_eq!(p["latency_reduction_pct"], 50.0);
    assert_eq!(p["ttft_change_ms"], -20.0);
    assert_eq!(p["ttft_change_pct"], -20.0);
    assert_eq!(p["energy_saving_pct"], 25.0);
    let c = &data["comparisons"][0];
    assert_eq!(c["n"], 6);
    assert_eq!(c["consistent_pct"], 100.0);
    assert_eq!(c["speedup"]["ci95"], json!([2.0, 2.0]));
    assert_eq!(c["recommendation"], "recommended");
    assert_eq!(data["policies"]["n"], 3);
    assert_eq!(data["policies"]["on_choices"], 3);
    assert_eq!(data["policies"]["always_off_ms"], 3000.0);
    assert_eq!(data["policies"]["adaptive_ms"], 1500.0);
}

#[test]
fn median_ratio_weighting_and_missing_counters_are_distinct() {
    let mut e = experiment(3);
    let rows = &mut e["records"];
    rows[0]["wall_ms"] = json!(50);
    rows[1]["wall_ms"] = json!(100);
    rows[2]["wall_ms"] = json!(150);
    rows[3]["wall_ms"] = json!(600);
    rows[4]["wall_ms"] = json!(200);
    rows[5]["wall_ms"] = json!(200);
    rows[0]["drafts"] = json!({"status":"measured","accepted":1,"generated":1});
    rows[2]["drafts"] = json!({"status":"measured","accepted":0,"generated":9});
    rows[4]["drafts"] = json!({"status":"measured","accepted":0,"generated":0});
    let s = summarize(&e);
    let c = &s["comparisons"][0];
    assert_eq!(c["speedup"]["median"], 2.0);
    assert_eq!(c["ratio_of_medians"], 200.0 / 150.0);
    assert_eq!(c["weighted_acceptance_pct"], 10.0);
    assert_eq!(c["acceptance_pct"]["mean"], 50.0);
    assert_eq!(c["acceptance_pct"]["n"], 2);
    assert_eq!(c["no_draft"], 1);
    assert_eq!(s["pairs"][0]["acceptance_pct"], 100.0);
    assert_eq!(s["pairs"][1]["acceptance_pct"], 0.0);
    assert!(s["pairs"][2]["acceptance_pct"].is_null());
    assert!(c["speedup"]["ci95"].is_null());
}

#[test]
fn excludes_mismatched_or_unconfirmed_arms_without_cross_pairing() {
    let mut e = experiment(8);
    let rows = e["records"].as_array_mut().unwrap();
    rows[0]["verified"] = json!(false);
    rows[2]["params"]["batch"] = json!(32);
    rows[4]["cached_tokens"] = json!(4);
    rows[6]["digest"] = json!("different");
    rows[8]["status"] = json!("cancelled");
    rows[10]["wall_ms"] = json!(0);
    rows[12]["prompt_hash"] = Value::Null;
    rows.pop();
    let s = summarize(&e);
    assert_eq!(s["pairs"], json!([]));
    assert_eq!(s["excluded_pairs"].as_array().unwrap().len(), 8);
    let mut e = experiment(1);
    e["records"].as_array_mut().unwrap().push(request(1, true));
    assert_eq!(summarize(&e)["excluded_pairs"][0]["reason"], "ambiguous");
}

#[test]
fn interval_attribution_and_response_timing_have_independent_validity() {
    let mut e = experiment(3);
    let rows = &mut e["records"];
    rows[0]["drafts"]["status"] = json!("ambiguous");
    rows[2]["drafts"]["accepted"] = json!(1000);
    rows[4]["drafts"] = Value::Null;
    let s = summarize(&e);
    let c = &s["comparisons"][0];
    assert_eq!(c["missing_draft"], 3);
    assert_eq!(c["speedup"]["median"], 2.0);
    assert_eq!(c["no_draft"], 0);
    assert!(c["proposed"].is_null());
    assert!(c["weighted_acceptance_pct"].is_null());
    assert!(s["pairs"][0]["accepted_per_step"].is_null());
    assert_eq!(s["pairs"][0]["warning_codes"][0], "ambiguous");
    assert_eq!(
        summarize(&json!({"records":[{"status":"ok","wall_ms":1}]}))["pairs"],
        json!([])
    );
}

#[test]
fn parallel_lanes_do_not_count_as_independent_trials_or_duplicate_energy() {
    let mut e = experiment(8);
    for row in e["records"].as_array_mut().unwrap() {
        row["parallel"] = json!(2);
        row["params"]["parallel"] = json!(2);
    }
    let s = summarize(&e);
    assert!(s["comparisons"][0]["speedup"]["ci95"].is_null());
    assert_eq!(
        s["comparisons"][0]["recommendation"],
        "insufficient_evidence"
    );
    assert!(s["energy_j"].is_null());
    assert!(s["pairs"][0]["energy_saving_pct"].is_null());
    assert!(s["policies"].is_null());
}

#[test]
fn loss_of_output_quality_and_length_gate_the_recommendation() {
    let mut e = experiment(6);
    e["records"][0]["quality"]["passed"] = json!(false);
    let s = summarize(&e);
    assert_eq!(s["comparisons"][0]["conclusion"], "beneficial");
    assert_eq!(
        s["comparisons"][0]["recommendation"],
        "insufficient_evidence"
    );
    e["records"][0]["decoded"] = json!(95);
    e["records"][0]["output_hash"] = json!("x");
    let s = summarize(&e);
    assert_eq!(s["comparisons"][0]["conclusion"], "inconclusive");
    assert_eq!(s["comparisons"][0]["same_text"], 5);
    assert_eq!(s["pairs"][0]["same_length"], false);
}

#[test]
fn declines_to_infer_unseen_sensors_or_unsupported_rate_crossings() {
    let s = summarize(&experiment(20));
    let diagnostic = |code: &str| {
        s["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["code"] == code)
            .unwrap()
    };
    assert_eq!(diagnostic("thermal")["status"], "unavailable");
    assert_eq!(diagnostic("bandwidth")["status"], "unavailable");
    assert!(s["comparisons"][0]["break_even_pct"].is_null());
    let mut e = experiment(12);
    for i in 0..6 {
        e["records"][2 * i]["drafts"] = json!({"status":"measured","accepted":2,"generated":10});
        e["records"][2 * i]["wall_ms"] = json!(1200);
    }
    let result = summarize(&e);
    assert_eq!(
        result["comparisons"][0]["break_even_pct"],
        json!([20.0, 75.0])
    );
}

#[test]
fn sustained_growth_and_failures_are_observations_not_leak_proof() {
    let mut e = experiment(7);
    e["config"]["mode"] = json!("stress");
    for (i, r) in e["records"].as_array_mut().unwrap().iter_mut().enumerate() {
        r["started_ms"] = json!(i);
        r["peak_memory_mib"] = json!(i * 50 + 100);
        r["swap_mib"] = json!(i * 30);
        r["pair"] = Value::Null;
        r["decode_tps"] = json!(100 - i);
    }
    e["records"][13]["status"] = json!("error");
    let s = summarize(&e);
    assert_eq!(s["failed"], 1);
    assert_eq!(s["stress"]["possible_leak"], true);
    assert_eq!(s["stress"]["memory_growth_mib"], 500.0);
    assert_eq!(s["stress"]["swap_growth_mib"], 300.0);
    assert_eq!(s["stress"]["wall_ms"]["n"], 13);
    assert!(s["stress"]["wall_ms"]["ci95"].is_null());
}

#[test]
fn regression_requires_one_controlled_change_and_evidence() {
    let mut a = experiment(6);
    a["id"] = json!("first");
    let mut b = a.clone();
    b["id"] = json!("second");
    b["hud_version"] = json!("new");
    for r in b["records"].as_array_mut().unwrap() {
        r["wall_ms"] = json!(r["wall_ms"].as_f64().unwrap() * 1.5);
    }
    let report = compare(&a, &b, 10.0);
    assert_eq!(report["baseline_id"], "first");
    assert_eq!(report["candidate_id"], "second");
    assert_eq!(report["baseline_source_id"], "first");
    let mut imported = b.clone();
    imported["status"] = json!("imported");
    imported["source_id"] = json!("archived");
    let report2 = compare(&a, &imported, 10.);
    assert_eq!(report2["candidate_id"], "second");
    assert_eq!(report2["candidate_source_id"], "archived");
    assert_eq!(
        report["metrics"][0]["baseline_arm"],
        report["metrics"][0]["arm"]
    );
    assert_eq!(report["comparable"], true);
    assert_eq!(report["changes"], json!(["hud_version"]));
    let metric = report["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["metric"] == "wall_ms")
        .unwrap();
    assert_eq!(metric["status"], "regression");
    assert_eq!(metric["change_pct"], 50.0);
    let small = compare(&experiment(2), &experiment(2), 10.0);
    assert_eq!(small["metrics"][0]["status"], "inconclusive");
    b["backend_version"] = json!("changed");
    assert_eq!(compare(&a, &b, 10.0)["reason"], "multiple_changes");
    b["hardware"]["fingerprint"] = json!("different");
    assert_eq!(compare(&a, &b, 10.0)["reason"], "hardware_mismatch");
    let mut b = a.clone();
    // A second import of the same capture cannot be its own control.
    assert_eq!(compare(&a, &b, 10.0)["reason"], "config_mismatch");
    b["id"] = json!("different-workload");
    b["records"][0]["prompt_hash"] = json!("different");
    assert_eq!(compare(&a, &b, 10.0)["reason"], "workload_mismatch");
}

#[test]
fn resource_comparisons_require_sensor_and_task_alignment() {
    let mut e = experiment(1);
    e["records"][1]["energy_source"] = json!("other");
    let mut second = request(2, true);
    second["digest"] = json!("different");
    second["model"] = json!("different");
    second["wall_ms"] = json!(2000);
    second["peak_memory_mib"] = json!(1000);
    second["pair"] = Value::Null;
    e["records"].as_array_mut().unwrap().push(second);
    let s = summarize(&e);
    assert!(s["energy_j"].is_null());
    assert!(s["pairs"][0]["energy_saving_pct"].is_null());
    let groups = s["groups"].as_array().unwrap();
    assert_eq!(
        groups.iter().find(|g| g["model"] == "different").unwrap()["pareto"],
        false
    );
    assert_eq!(
        groups.iter().find(|g| g["arm"] == "off").unwrap()["pareto"],
        Value::Null
    );
}

#[test]
fn arbitrary_incomplete_import_does_not_create_readings() {
    let s = summarize(&json!({"records":[null,false,{},{"status":"ok","wall_ms":"100"}]}));
    assert_eq!(s["succeeded"], 0);
    assert!(s["energy_j"].is_null());
    assert!(s["decode_tps"]["median"].is_null());
    assert_eq!(s["comparisons"], json!([]));
    let empty = summarize(&Value::Null);
    assert!(empty["success_pct"].is_null());
    assert_eq!(
        compare(&Value::Null, &Value::Null, 10.0)["comparable"],
        false
    );
}

#[test]
fn inactive_counter_reports_never_become_zero_candidate_observations() {
    let mut e = experiment(6);
    for r in e["records"].as_array_mut().unwrap() {
        r["drafts"] = json!({"status":"measured","generated":0,"accepted":0,"rejected":0});
    }
    let s = summarize(&e);
    let group = |arm: &str| {
        s["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["arm"] == arm)
            .unwrap()
    };
    assert_eq!(group("on")["no_draft"], 6);
    assert_eq!(group("off")["no_draft"], 0);
    assert_eq!(group("off")["missing_draft"], 0);
    assert!(group("off")["proposed"].is_null());
    assert!(s["comparisons"][0]["weighted_acceptance_pct"].is_null());
    assert_eq!(s["comparisons"][0]["conclusion"], "no_candidates");
    assert_eq!(s["policies"]["on_choices"], 0);
}

#[test]
fn recommendations_need_confirmed_drafts_cache_and_uncapped_open_text() {
    for (key, value) in [
        ("drafts", json!({"status":"ambiguous"})),
        ("cached_tokens", Value::Null),
        ("min_available_mib", json!(500)),
        ("thermal_pressure", json!(true)),
    ] {
        let mut e = experiment(6);
        e["records"][0][key] = value;
        let s = summarize(&e);
        assert_eq!(
            s["comparisons"][0]["recommendation"], "insufficient_evidence",
            "{key}"
        );
        assert_eq!(s["policies"]["on_choices"], 0, "{key}");
    }
    let mut e = experiment(6);
    for r in e["records"].as_array_mut().unwrap() {
        r["quality"] = json!({"kind":"free","passed":null});
        r["workload"] = json!("free");
        r["limit_reached"] = json!(true);
    }
    let s = summarize(&e);
    assert_eq!(s["comparisons"][0]["capped_pairs"], 6);
    assert_eq!(
        s["comparisons"][0]["recommendation"],
        "insufficient_evidence"
    );
    assert_eq!(s["policies"]["on_choices"], 0);
}

#[test]
fn runtime_controls_and_failure_status_are_checked_even_after_import() {
    let mut e = experiment(4);
    let rows = &mut e["records"];
    rows[0]["observed"] = json!({"flash":"on"});
    rows[1]["observed"] = json!({"flash":"off"});
    rows[2]["sampling_observed"] = json!({"seed":1});
    rows[3]["sampling_observed"] = json!({"seed":2});
    rows[4]["unverified_fields"] = json!(["ctx"]);
    rows[6]["status"] = json!("cancelled");
    let s = summarize(&e);
    assert_eq!(s["excluded_pairs"].as_array().unwrap().len(), 4);
    assert_eq!(s["failed"], 0);
    assert_eq!(s["cancelled"], 1);
    assert_eq!(s["success_pct"], 100.);
}

#[test]
fn disjoint_holdout_and_missing_switch_cost_avoid_lookahead() {
    let mut e = experiment(5);
    // A future observation cannot be used until both arms of each training
    // pair have ended, even if one arm of that pair started very early.
    e["records"][0]["started_ms"] = json!(25_000);
    let s = summarize(&e);
    assert!(s["policies"].is_null());
    let mut rows = experiment(5)["records"].as_array().unwrap().clone();
    for item in &mut rows {
        for k in ["id", "pair"] {
            item[k] = json!(format!("alternate-{}", item[k].as_str().unwrap()));
        }
        item["workload"] = json!("edit");
        item["started_ms"] = json!(30_000 + item["started_ms"].as_u64().unwrap());
        item["load_ms"] = Value::Null;
        if item["arm"] == "on" {
            item["wall_ms"] = json!(1500);
        }
    }
    let mut e = experiment(5);
    e["records"].as_array_mut().unwrap().extend(rows);
    let p = &summarize(&e)["policies"];
    assert_eq!(p["n"], 4);
    assert_eq!(p["switches"], 1);
    assert!(p["switch_cost_ms"].is_null());
    assert!(p["adaptive_with_switch_ms"].is_null());
}

#[test]
fn load_and_batch_samples_are_not_duplicated_across_lanes() {
    let mut e = experiment(4);
    for row in e["records"].as_array_mut().unwrap() {
        row["parallel"] = json!(2);
        row["batch_id"] = json!(row["round"].as_u64().unwrap().div_ceil(2).to_string());
        row["batch_tps"] = json!(400.);
        row["batch_wall_ms"] = json!(500.);
        row["load_id"] = json!("one");
    }
    let data = summarize(&e);
    for group in data["groups"].as_array().unwrap() {
        assert_eq!(group["load_ms"]["n"], 1);
        assert_eq!(group["batch_tps"]["n"], 2);
        assert_eq!(group["completed_per_s"]["median"], 4.);
    }
}

#[test]
fn regression_declines_to_blame_a_new_version_for_mismatched_work() {
    let a = experiment(6);
    let mut b = a.clone();
    b["hud_version"] = json!("changed");
    b["records"][0]["cached_tokens"] = json!(12);
    assert_eq!(compare(&a, &b, 10.)["reason"], "config_mismatch");
    b["records"][0]["cached_tokens"] = json!(0);
    b["records"][0]["verified"] = json!(false);
    assert_eq!(compare(&a, &b, 10.)["reason"], "config_mismatch");
    b["records"][0]["verified"] = json!(true);
    for row in b["records"].as_array_mut().unwrap() {
        row["decoded"] = json!(128);
        row["wall_ms"] = json!(50_000.);
    }
    let data = compare(&a, &b, 10.);
    for m in data["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["metric"] == "wall_ms")
    {
        assert_eq!(m["status"], "inconclusive");
        assert_eq!(m["workload_matched"], false);
    }
}

#[test]
fn heterogeneous_sensors_are_not_pooled_even_when_each_arm_matches() {
    let a = experiment(6);
    let mut b = a.clone();
    for row in &mut b["records"].as_array_mut().unwrap()[0..2] {
        row["energy_source"] = json!("another sensor");
    }
    let s = summarize(&b);
    assert_eq!(s["pairs"][0]["energy_saving_pct"], 25.);
    assert!(
        (s["pairs"][0]["energy_per_token_saving_pct"]
            .as_f64()
            .unwrap()
            - 25.)
            .abs()
            < 1e-9
    );
    assert!(s["energy_j"].is_null());
    assert_eq!(s["comparisons"][0]["energy_saving_pct"]["n"], 0);
    assert_eq!(s["groups"][0]["power_w"]["n"], 0);
    for m in compare(&a, &b, 10.)["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["metric"] == "energy_j")
    {
        assert_eq!(m["status"], "unavailable");
        assert!(m["change_pct"].is_null());
    }
    b["hardware"]["arch"] = json!("different");
    assert_eq!(compare(&a, &b, 10.)["reason"], "hardware_mismatch");
}

#[test]
fn changed_output_frequencies_and_reimported_captures_are_not_independent_evidence() {
    let mut a = experiment(6);
    let mut b = a.clone();
    a["records"][0]["decoded"] = json!(99);
    for r in b["records"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .take(8)
        .step_by(2)
    {
        r["decoded"] = json!(99);
    }
    let report = compare(&a, &b, 10.);
    let on = report["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["arm"] == "on" && m["metric"] == "wall_ms")
        .unwrap();
    assert_eq!(on["workload_matched"], false);
    assert_eq!(on["status"], "inconclusive");
    a["id"] = json!("archive-a");
    b["source_id"] = json!("archive-a");
    assert_eq!(compare(&a, &b, 10.)["comparable"], false);
}

#[test]
fn interrupted_pairs_are_excluded_but_complete_segments_share_one_comparison() {
    let mut e = experiment(5);
    let rows = e["records"].as_array_mut().unwrap();
    for (i, row) in rows.iter_mut().enumerate() {
        row["segment_id"] = json!(if i < 5 { "first" } else { "resumed" });
    }
    let s = summarize(&e);
    assert_eq!(s["excluded_pairs"][0]["pair"], "pair-3");
    assert_eq!(s["excluded_pairs"][0]["reason"], "interrupted");
    assert_eq!(s["comparisons"].as_array().unwrap().len(), 1);
    assert_eq!(s["comparisons"][0]["n"], 4);
    assert_eq!(s["groups"].as_array().unwrap().len(), 2);
    let mut legacy = experiment(2);
    legacy["records"][0]["segment_id"] = json!("explicit");
    let s = summarize(&legacy);
    assert_eq!(s["excluded_pairs"][0]["reason"], "interrupted");
    assert_eq!(s["pairs"].as_array().unwrap().len(), 1);
}

#[test]
fn growth_cannot_bridge_a_worker_or_legacy_runner_restart() {
    for field in ["segment_id", "load_id", "runner_port"] {
        let mut e = experiment(7);
        e["config"]["mode"] = json!("stress");
        for (i, row) in e["records"].as_array_mut().unwrap().iter_mut().enumerate() {
            row["pair"] = Value::Null;
            row["peak_memory_mib"] = json!(i * 100 + 1000);
            row["swap_mib"] = json!(i * 40);
            row[field] = if field == "runner_port" {
                json!(if i < 6 { 8100 } else { 8101 })
            } else {
                json!(if i < 6 { "a" } else { "b" })
            };
        }
        let s = &summarize(&e)["stress"];
        assert_eq!(s["continuous"], false);
        assert_eq!(s["wall_ms"]["n"], 14);
        for key in [
            "decay_pct",
            "first_tps",
            "last_tps",
            "possible_leak",
            "swap_growth_mib",
            "memory_growth_mib",
        ] {
            assert!(s[key].is_null(), "{field} {key}");
        }
    }
}

#[test]
fn order_medians_use_the_same_speedup_direction_and_flag_conflicts() {
    let mut e = experiment(6);
    for row in e["records"].as_array_mut().unwrap() {
        if row["order"] == "BA" && row["arm"] == "on" {
            row["wall_ms"] = json!(2000);
        }
    }
    let data = summarize(&e);
    let group = &data["comparisons"][0];
    assert_eq!(group["order_ab"]["n"], 3);
    assert_eq!(group["order_ba"]["n"], 3);
    assert_eq!(group["order_ab"]["median"], 2.);
    assert_eq!(group["order_ba"]["median"], 0.5);
    assert_eq!(group["order_ratio"], 4.);
    assert_eq!(group["order_conflict"], true);
    assert_eq!(group["recommendation"], "insufficient_evidence");
    for row in e["records"].as_array_mut().unwrap() {
        row["order"] = Value::Null;
    }
    let data = summarize(&e);
    assert_eq!(data["comparisons"][0]["n"], 6);
    assert_eq!(data["comparisons"][0]["order_ba"]["n"], 0);
    assert!(data["comparisons"][0]["order_ratio"].is_null());
    assert!(data["comparisons"][0]["order_conflict"].is_null());
}

#[test]
fn temporary_comparisons_isolate_every_dependent_source_and_suppress_its_intervals() {
    let mut records = Vec::new();
    for (i, mode) in ["stress", "stress", "tune", "tune", "compare", "ab"]
        .into_iter()
        .enumerate()
    {
        for k in 1..=6 {
            let mut row = request(i * 10 + k, false);
            row["source_mode"] = json!(mode);
            row["experiment_id"] = json!(format!("study-{i}"));
            row["pair"] = Value::Null;
            records.push(row);
        }
    }
    let s = summarize(&json!({"config":{"mode":"compare"},"records":records}));
    let groups = s["groups"].as_array().unwrap();
    // Four independent source labels plus one compatible serial group.
    assert_eq!(groups.len(), 5);
    let ordinary = groups.iter().find(|g| g["source_mode"].is_null()).unwrap();
    assert_eq!(ordinary["total"], 12);
    assert!(ordinary["wall_ms"]["ci95"].is_array());
    for i in 0..4 {
        let g = groups
            .iter()
            .find(|g| g["experiment_id"] == format!("study-{i}"))
            .unwrap();
        assert_eq!(g["source_mode"], if i < 2 { "stress" } else { "tune" });
        assert_eq!(g["total"], 6);
        assert!(g["wall_ms"]["ci95"].is_null());
        assert!(g["ttft_ms"]["ci95"].is_null());
        assert!(g["pareto"].is_null());
    }
}

#[test]
fn unfinished_sources_keep_measured_ab_timings_without_setting_advice() {
    for (status, source, eligible) in [
        ("completed", "", true),
        ("imported", "completed", true),
        ("imported", "stopped", false),
        ("imported", "failed", false),
        ("imported", "", false),
        ("failed", "completed", false),
        ("running", "", false),
        ("paused", "", false),
        ("interrupted", "", false),
        ("stopped", "", false),
        ("cancelled", "", false),
    ] {
        for (ms, verdict) in [(500, "recommended"), (2000, "not_recommended")] {
            let mut e = experiment(6);
            e["status"] = json!(status);
            e["source_status"] = json!(source);
            for row in e["records"].as_array_mut().unwrap() {
                if row["arm"] == "on" {
                    row["wall_ms"] = json!(ms);
                }
            }
            let s = summarize(&e);
            let group = &s["comparisons"][0];
            assert_eq!(group["n"], 6);
            assert_eq!(group["speedup"]["median"], 1000. / f64::from(ms));
            assert_eq!(
                group["recommendation"],
                if eligible {
                    verdict
                } else {
                    "insufficient_evidence"
                },
                "{status} {source} {ms}"
            );
        }
    }
}

#[test]
fn dropped_pairs_block_advice_only_in_the_affected_stratum() {
    let mut e = experiment(6);
    for row in &mut e["records"].as_array_mut().unwrap()[..2] {
        row["status"] = json!("error");
    }
    let s = summarize(&e);
    let c = &s["comparisons"][0];
    assert_eq!(c["n"], 5);
    assert_eq!(c["excluded_n"], 1);
    assert_eq!(c["speedup"]["median"], 2.);
    assert_eq!(c["recommendation"], "insufficient_evidence");
    for row in &mut e["records"].as_array_mut().unwrap()[..2] {
        row["ctx"] = json!(4096);
        row["params"]["ctx"] = json!(4096);
    }
    let s = summarize(&e);
    assert_eq!(s["comparisons"][0]["excluded_n"], 0);
    assert_eq!(s["comparisons"][0]["recommendation"], "recommended");
}

#[test]
fn failed_other_workload_is_distinct_from_a_shortened_schedule() {
    let mut e = experiment(7);
    e["status"] = json!("imported");
    e["source_status"] = json!("completed");
    e["source_data_quality"] = json!("partial");
    e["coverage"] = json!({"complete":false,"schedule_complete":true});
    for row in &mut e["records"].as_array_mut().unwrap()[..2] {
        row["workload"] = json!("code");
        row["status"] = json!("error");
    }
    let s = summarize(&e);
    assert_eq!(s["failed"], 2);
    assert_eq!(s["excluded_pairs"][0]["reason"], "failed");
    assert_eq!(s["comparisons"][0]["recommendation"], "recommended");
    e["coverage"]["schedule_complete"] = json!(false);
    assert_eq!(
        summarize(&e)["comparisons"][0]["recommendation"],
        "insufficient_evidence"
    );
    e["coverage"]["schedule_complete"] = json!(true);
    e["progress"]["total"] = json!(16);
    assert!(!finished(&e));
}

#[test]
fn incomplete_regression_sources_show_deltas_without_inferential_verdicts() {
    let a = experiment(6);
    let mut b = a.clone();
    for r in b["records"].as_array_mut().unwrap() {
        r["wall_ms"] = json!(r["wall_ms"].as_f64().unwrap() * 1.5);
    }
    for status in [
        "queued",
        "running",
        "paused",
        "interrupted",
        "stopped",
        "cancelled",
        "failed",
        "imported",
        "unknown",
    ] {
        b["status"] = json!(status);
        let report = compare(&a, &b, 10.);
        assert_eq!(report["comparable"], true, "{status}");
        assert_eq!(report["descriptive_only"], true, "{status}");
        assert_eq!(report["reason"], "incomplete", "{status}");
        let wall = report["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["metric"] == "wall_ms")
            .unwrap();
        assert_eq!(wall["change_pct"], 50.);
        assert_eq!(wall["status"], "inconclusive");
        assert!(wall["change_bounds"].is_null());
        assert!(wall["candidate_ci95"].is_null());
    }
    b["status"] = json!("completed");
    b["data_quality"] = json!("partial");
    assert_eq!(compare(&b, &a, 10.)["descriptive_only"], true);
    b["data_quality"] = json!("measured");
    b["progress"]["total"] = json!(14);
    assert_eq!(compare(&a, &b, 10.)["descriptive_only"], true);
    b["progress"]["total"] = json!(12);
    b["records"][0]["segment_id"] = json!("new");
    assert_eq!(compare(&a, &b, 10.)["descriptive_only"], true);
}

#[test]
fn imported_regression_source_requires_original_completion_and_recomputed_coverage() {
    let a = experiment(6);
    let mut b = a.clone();
    for r in b["records"].as_array_mut().unwrap() {
        r["wall_ms"] = json!(r["wall_ms"].as_f64().unwrap() * 1.5);
    }
    b["status"] = json!("imported");
    b["data_quality"] = json!("imported");
    b["source_status"] = json!("completed");
    b["source_data_quality"] = json!("measured");
    assert_eq!(compare(&a, &b, 10.)["descriptive_only"], true);
    b["coverage"] = json!({"complete":true,"valid_pairs":6});
    let good = compare(&a, &b, 10.);
    assert_eq!(good["descriptive_only"], false);
    assert!(
        good["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["metric"] == "wall_ms" && m["status"] == "regression")
    );
    for (key, value) in [
        ("source_status", json!("failed")),
        ("source_data_quality", json!("partial")),
        ("coverage", json!({"complete":false})),
        ("source_format", json!("perf_spec_v0.4")),
    ] {
        let mut bad = b.clone();
        bad[key] = value;
        assert_eq!(compare(&a, &bad, 10.)["descriptive_only"], true, "{key}");
    }
}

#[test]
fn zero_proposals_on_a_capped_prefix_do_not_decide_the_full_task() {
    let mut e = experiment(6);
    for row in e["records"].as_array_mut().unwrap() {
        row["workload"] = json!("free");
        row["limit_reached"] = json!(true);
        row["quality"] = json!({"passed": null, "constraints_met": false});
        row["drafts"] = json!({"status": "measured", "generated": 0, "accepted": 0});
    }
    let s = summarize(&e);
    let g = &s["comparisons"][0];
    assert_eq!(g["conclusion"], "no_candidates");
    assert_eq!(g["no_draft"], 6);
    assert!(g["weighted_acceptance_pct"].is_null());
    assert_eq!(g["quality_basis"], "unconfirmed");
    assert_eq!(g["recommendation"], "insufficient_evidence");
    assert_eq!(s["policies"]["checked_pairs"], 0);
    assert_eq!(s["policies"]["uncertain_pairs"], 3);
}

#[test]
fn slower_timing_also_requires_complete_evidence_before_advising() {
    let mut e = experiment(6);
    for row in e["records"].as_array_mut().unwrap() {
        if row["arm"] == "on" {
            row["wall_ms"] = json!(2000.);
        }
    }
    let s = summarize(&e);
    assert_eq!(s["comparisons"][0]["conclusion"], "slower");
    assert_eq!(s["comparisons"][0]["recommendation"], "not_recommended");
    for (field, invalid) in [
        ("drafts", json!({"status": "ambiguous"})),
        ("quality", json!({"passed": null})),
        ("cached_tokens", Value::Null),
        ("thermal_pressure", json!(true)),
    ] {
        let mut changed = e.clone();
        changed["records"][0][field] = invalid;
        let s = summarize(&changed);
        assert_eq!(s["comparisons"][0]["conclusion"], "slower");
        assert_eq!(
            s["comparisons"][0]["recommendation"], "insufficient_evidence",
            "{field}"
        );
    }
}

#[test]
fn writing_constraints_are_not_semantic_grades_and_holdout_choices_do_not_leak() {
    let mut e = experiment(6);
    for row in e["records"].as_array_mut().unwrap() {
        row["workload"] = json!("summary");
        row["limit_reached"] = json!(false);
        row["quality"] = json!({"passed": null, "constraints_met": true});
    }
    let s = summarize(&e);
    let g = &s["comparisons"][0];
    assert_eq!(g["quality_basis"], "constraints_and_consistency");
    assert_eq!(g["recommendation"], "recommended");
    assert!(s["pairs"][0]["on_quality"].is_null());
    assert_eq!(s["policies"]["checked_pairs"], 3);
    // The last outcome cannot change what the historical policy chose.
    e["records"][10]["quality"]["constraints_met"] = Value::Null;
    let s = summarize(&e);
    assert_eq!(s["comparisons"][0]["quality_basis"], "unconfirmed");
    assert_eq!(
        s["comparisons"][0]["recommendation"],
        "insufficient_evidence"
    );
    assert_eq!(s["policies"]["n"], 3);
    assert_eq!(s["policies"]["checked_pairs"], 2);
    assert_eq!(s["policies"]["uncertain_pairs"], 1);
    assert_eq!(s["policies"]["on_choices"], 3);
}

#[test]
fn matching_wrong_slot_contexts_cannot_become_verified_pairs_after_import() {
    let original = experiment(6);
    let mut imported = original.clone();
    for row in imported["records"].as_array_mut().unwrap() {
        row["ctx"] = json!(1024);
        row["params"]["ctx"] = json!(1024);
        row["observed"] = json!({"slot_context": 2048});
        row["context_used"] = json!(1000);
        assert_eq!(row["verified"], true);
    }
    let s = summarize(&imported);
    assert_eq!(s["pairs"], json!([]));
    assert_eq!(s["excluded_pairs"].as_array().unwrap().len(), 6);
    assert_eq!(s["excluded_pairs"][0]["reason"], "config_mismatch");
    let kv = s["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "kv")
        .unwrap();
    assert_eq!(kv["observed"], 100_000.0 / 2048.);
    assert_eq!(compare(&original, &imported, 10.)["comparable"], false);
    imported["records"][0]["observed"]["slot_context"] = json!(1024);
    assert_eq!(summarize(&imported)["pairs"], json!([]));
    imported["records"][1]["observed"]["slot_context"] = json!(1024);
    assert_eq!(summarize(&imported)["pairs"].as_array().unwrap().len(), 1);
}
