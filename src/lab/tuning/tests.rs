use super::*;

fn base(goal: &str) -> Config {
    Config {
        objective: goal.into(),
        mode: "tune".into(),
        models: vec!["test:small".into()],
        workloads: vec!["correction".into()],
        repeats: 3,
        max_trials: 2,
        ..Config::default()
    }
}

fn variants(c: &Config) -> Vec<Config> {
    vec![
        c.clone(),
        Config {
            speculative: true,
            ..c.clone()
        },
    ]
}

fn batch(c: &Config, phase: &str, i: usize, round: usize, ms: f64) -> Vec<Value> {
    let batch = format!("{phase}-{i}-{round}");
    let (arm, implementation) = if c.speculative {
        ("on", "ngram-simple")
    } else {
        ("off", "none")
    };
    let second = (i != 0) != round.is_multiple_of(2);
    let start = if phase == "search" {
        10_000 * (2 * i + round)
    } else {
        1_000_000 + round * 20_000 + usize::from(second) * 10_000
    };
    (0..c.parallel).map(|lane| json!({
        "id":format!("{batch}-{lane}"),"trial":i,"phase":phase,"round":round,"batch_id":batch,
        "load_id":format!("load-{batch}"),"lane":lane,"started_ms":start,"ctx":c.contexts[0],
        "arm":arm,"implementation":implementation,"limit_reached":false,"cached_tokens":3,
        "drafts":{"status":"measured","generated":if c.speculative {12}else{0},"accepted":if c.speculative {10}else{0}},
        "batch_tps":100.0*1000.*c.parallel as f64/ms,"batch_wall_ms":ms, "parallel":c.parallel,
        "params":config_params(c),"model":"test:small","digest":"abc","workload":"correction",
        "seed":42,"temperature":0.0,"max_tokens":128,"prompt_hash":"q","prompt_tokens":90,
        "status":"ok","decoded":100,"output_hash":"text","quality":{"kind":"correction","passed":true},
        "verified":true,"wall_ms":ms,"ttft_ms":80,"peak_memory_mib":512,
        "energy_source":"fixture","energy_j":ms*0.1
    })).collect()
}

fn data(v: &[Config], retest: bool) -> Vec<Value> {
    let mut rows = Vec::new();
    for (i, c) in v.iter().enumerate() {
        let wall = if i == 0 { 1000.0 } else { 500.0 };
        for r in 1..=2 {
            rows.extend(batch(c, "search", i, r, wall));
        }
        if retest {
            for r in 1..=3 {
                rows.extend(batch(c, "validation", i, r, wall));
            }
        }
    }
    rows
}

#[test]
fn bounded_supported_profiles_preserve_workload_and_sampler() {
    let mut c = base("balanced");
    c.max_trials = 24;
    c.backend = "llama-server".into();
    let model = json!({"size_bytes":512000000,"context_length":4096,"block_count":24});
    let features = [
        "ctx",
        "parallel",
        "batch",
        "flash",
        "kv",
        "threads",
        "gpu_layers",
        "cache",
        "speculative",
        "ngram_m",
        "ngram_n",
        "ngram_hits",
    ]
    .map(String::from);
    let v = candidates(&c, &model, &features);
    assert_eq!(v[0], c);
    assert!(v.len() <= 24);
    assert!(v.iter().any(|p| p.gpu_layers == 22));
    assert!(v.iter().any(|p| p.speculative && p.ngram_m != c.ngram_m));
    assert!(v.iter().any(|p| p.flash == "on" && p.kv == "q8_0"));
    for (index, p) in v.iter().enumerate() {
        p.validate().unwrap();
        assert_eq!(p.models, c.models);
        assert_eq!(p.workloads, c.workloads);
        assert_eq!(p.seed, c.seed);
        assert_eq!(p.temperature, c.temperature);
        assert_eq!(p.max_tokens, c.max_tokens);
        assert_eq!(p.keep_alive_s, c.keep_alive_s);
        assert!(!v[..index].contains(p));
    }
    assert_eq!(candidates(&c, &model, &[]), vec![c.clone()]);
    let large = json!({"size_bytes":6000000000u64,"context_length":8192});
    assert!(
        candidates(&c, &large, &features)
            .iter()
            .all(|p| p.parallel == 1 && p.contexts[0] <= 2048)
    );
    c.max_trials = 3;
    assert_eq!(candidates(&c, &model, &features).len(), 3);
}

#[test]
fn never_promotes_a_search_winner_without_holdout() {
    let c = base("throughput");
    let v = variants(&c);
    let mut rows = data(&v, false);
    assert_eq!(finalist(&c, &rows), Some(1));
    let report = report(&c, &v, &rows);
    assert_eq!(report["verified"], false);
    assert!(report["recommended"].is_null());
    assert!(report["command"].is_null());
    rows.pop();
    assert_eq!(finalist(&c, &rows), None);
}

#[test]
fn retested_candidate_exports_replayable_config_in_physical_units() {
    let c = base("latency");
    let v = variants(&c);
    let rows = data(&v, true);
    let out = report(&c, &v, &rows);
    assert_eq!(out["verified"], true);
    assert_eq!(out["unit"], "ms");
    assert_eq!(out["default_score"], 1000.0);
    assert_eq!(out["best_score"], 500.0);
    assert_eq!(out["validation_pairs"], 3);
    assert_eq!(out["validation_stats"]["median"], 2.0);
    let r = serde_json::from_value::<Config>(out["recommended"].clone()).unwrap();
    r.validate().unwrap();
    assert_eq!(r.mode, "compare");
    assert!(r.speculative);
}

#[test]
fn balanced_measurement_counts_batches_not_lanes_and_rejects_large_tradeoffs() {
    let c = base("balanced");
    let mut v = variants(&c);
    v[1].parallel = 2;
    let mut rows = data(&v, true);
    let winner = report(&c, &v, &rows);
    assert_eq!(winner["best_score"], 400.0);
    assert_eq!(winner["candidates"][1]["n"], 2);
    for r in rows.iter_mut().filter(|r| r["trial"] == 1) {
        r["ttft_ms"] = json!(200);
    }
    assert_eq!(finalist(&c, &rows), None);
    assert_eq!(report(&c, &v, &rows)["verified"], false);
}

#[test]
fn mixed_energy_unsupported_settings_and_failed_checks_disqualify() {
    let c = base("energy");
    let v = variants(&c);
    let reference = data(&v, true);
    assert_eq!(report(&c, &v, &reference)["best_score"], 2.0);
    for (key, value) in [
        ("energy_source", json!("other")),
        ("verified", json!(false)),
        ("quality", json!({"passed":false})),
        ("energy_j", Value::Null),
        ("min_available_mib", json!(300)),
        ("unverified_fields", json!(["threads"])),
        ("prompt_hash", json!("different")),
        ("context_shifted", json!(true)),
        ("status", json!("error")),
    ] {
        let mut rows = reference.clone();
        rows[5][key] = value;
        assert_eq!(finalist(&c, &rows), None, "{key}");
    }
}

#[test]
fn refuses_reused_or_noisy_validation_and_fake_throughput() {
    let c = base("throughput");
    let v = variants(&c);
    let mut rows = data(&v, true);
    rows[7]["id"] = rows[5]["id"].clone();
    assert_eq!(report(&c, &v, &rows)["verified"], false);
    rows = data(&v, true);
    rows[7] = batch(&v[1], "validation", 1, 1, 1300.).remove(0);
    assert_eq!(report(&c, &v, &rows)["verified"], false);
    rows = data(&v, false);
    rows[2]["batch_tps"] = json!(1e6);
    assert_eq!(finalist(&c, &rows), None);
}

#[test]
fn cache_search_requires_changed_reuse_and_discloses_preparation_time() {
    let c = base("latency");
    let v = vec![
        c.clone(),
        Config {
            cache: "warm".into(),
            ..c.clone()
        },
    ];
    let mut rows = data(&v, true);
    assert_eq!(finalist(&c, &rows), None);
    for row in &mut rows {
        row["cached_tokens"] = json!(3);
    }
    assert_eq!(finalist(&c, &rows), None);
    for row in rows.iter_mut().filter(|r| r["trial"] == 1) {
        row["cached_tokens"] = json!(80);
        row["cache_prepare_ms"] = json!(820.);
    }
    let result = report(&c, &v, &rows);
    assert_eq!(result["verified"], true);
    assert_eq!(result["candidates"][1]["metrics"]["cache_prepare_ms"], 820.);
    assert!(result["reason"]["en"].as_str().unwrap().contains("primed"));
}

#[test]
fn ignored_explicit_controls_and_cross_scope_validation_are_not_winners() {
    let c = base("throughput");
    let v = vec![
        c.clone(),
        Config {
            flash: "on".into(),
            ..c.clone()
        },
    ];
    let mut rows = data(&v, true);
    for row in &mut rows {
        row["observed"] = json!({"flash":"on"});
    }
    assert_eq!(finalist(&c, &rows), None);
    let c = base("energy");
    let v = variants(&c);
    let mut rows = data(&v, true);
    for row in rows.iter_mut().filter(|r| r["phase"] == "validation") {
        row["energy_source"] = json!("changed");
    }
    assert_eq!(report(&c, &v, &rows)["verified"], false);
}

#[test]
fn resumed_validation_keeps_whole_pairs_and_excludes_split_rounds() {
    let c = base("latency");
    let v = variants(&c);
    let mut rows = data(&v, true);
    for r in &mut rows {
        r["segment_id"] = json!(if r["round"] == 1 { "initial" } else { "next" });
    }
    let valid = report(&c, &v, &rows);
    assert_eq!(valid["verified"], true);
    assert_eq!(valid["interrupted_rounds"], json!([]));
    let changed = rows
        .iter_mut()
        .find(|r| r["phase"] == "validation" && r["round"] == 2 && r["trial"] == 1)
        .unwrap();
    changed["segment_id"] = json!("restart");
    changed["wall_ms"] = json!(20_000);
    let invalid = report(&c, &v, &rows);
    assert_eq!(invalid["verified"], false);
    assert_eq!(invalid["interrupted_rounds"], json!([2]));
    assert_eq!(invalid["validation_pairs"], 2);
    assert_eq!(invalid["validation_ratios"], json!([2., 2.]));
    assert_eq!(invalid["challenger_score"], 500.);
    assert!(invalid["recommended"].is_null());
}

#[test]
fn exported_winner_must_match_measured_target_and_privacy_controls() {
    let c = base("latency");
    let rows = data(&variants(&c), true);
    for field in [
        "models",
        "workloads",
        "temperature",
        "max_tokens",
        "seed",
        "save_outputs",
        "memory_limit_mib",
    ] {
        let mut v = variants(&c);
        match field {
            "models" => v[1].models = vec!["other:tag".into()],
            "workloads" => v[1].workloads = vec!["copy".into()],
            "temperature" => v[1].temperature = 0.8,
            "max_tokens" => v[1].max_tokens = 96,
            "seed" => v[1].seed = 123,
            "save_outputs" => v[1].save_outputs = true,
            "memory_limit_mib" => v[1].memory_limit_mib = 1024,
            _ => unreachable!(),
        }
        let result = report(&c, &v, &rows);
        assert_eq!(result["verified"], false, "{field}");
        assert!(result["recommended"].is_null());
        assert!(result["command"].is_null());
    }
}

#[test]
fn holdout_requires_fresh_loads_lanes_and_the_scheduled_order() {
    let c = base("latency");
    let v = variants(&c);
    let rows = data(&v, true);
    for (key, invalid) in [
        ("load_id", rows[5]["load_id"].clone()),
        ("lane", json!(1)),
        ("ctx", json!(512)),
        ("arm", json!("off")),
        ("started_ms", json!(1_010_000)),
        ("started_ms", Value::Null),
        ("round", json!(0)),
    ] {
        let mut changed = rows.clone();
        changed[7][key] = invalid;
        assert_eq!(report(&c, &v, &changed)["verified"], false, "{key}");
    }
}

#[test]
fn enabling_drafts_requires_attributable_acceptance_in_both_phases() {
    let c = base("latency");
    let v = variants(&c);
    for phase in ["search", "validation"] {
        let mut rows = data(&v, true);
        for r in rows
            .iter_mut()
            .filter(|r| r["phase"] == phase && r["trial"] == 1)
        {
            r["drafts"] = json!({"status": "measured", "generated": 12, "accepted": 0});
        }
        let result = report(&c, &v, &rows);
        assert_eq!(result["verified"], false);
        assert!(result["recommended"].is_null());
    }
    let mut rows = data(&v, true);
    rows[7]["drafts"] = json!({"status": "ambiguous"});
    assert_eq!(report(&c, &v, &rows)["verified"], false);
}

#[test]
fn equal_text_with_missing_or_censored_constraints_cannot_win() {
    let mut c = base("latency");
    c.workloads = vec!["summary".into()];
    let v = variants(&c);
    let mut rows = data(&v, true);
    for row in &mut rows {
        row["workload"] = json!("summary");
        row["quality"] = json!({"kind": "summary", "passed": null, "constraints_met": true});
    }
    assert_eq!(report(&c, &v, &rows)["verified"], true);
    rows[7]["quality"]["constraints_met"] = Value::Null;
    assert_eq!(report(&c, &v, &rows)["verified"], false);
    rows[7]["quality"]["constraints_met"] = json!(true);
    rows[7]["limit_reached"] = json!(true);
    assert_eq!(report(&c, &v, &rows)["verified"], false);
}

#[test]
fn a_context_change_requires_both_observed_slot_limits() {
    let c = base("latency");
    let v = vec![
        c.clone(),
        Config {
            contexts: vec![1024],
            ..c.clone()
        },
    ];
    let mut rows = data(&v, true);
    assert_eq!(finalist(&c, &rows), None);
    for row in &mut rows {
        row["observed"] = json!({"slot_context": 2048});
    }
    assert_eq!(finalist(&c, &rows), None);
    for row in rows.iter_mut().filter(|r| r["trial"] == 1) {
        row["observed"]["slot_context"] = json!(1024);
    }
    assert_eq!(report(&c, &v, &rows)["verified"], true);
    rows[7]["observed"]["slot_context"] = json!(2048);
    assert_eq!(report(&c, &v, &rows)["verified"], false);
}
