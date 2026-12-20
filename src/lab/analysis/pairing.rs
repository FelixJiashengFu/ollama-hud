//! Join only by the scheduler's pair ID, never completion order or closest
//! timestamp. Verify each axis before computing any speedup.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::groups::{energy, success};
use super::stats::{context_matches, describe, divide, finite, pct, positive, reading};
use super::{advisor, dependent_source, header, segment, text};

pub(super) fn draft(row: &Value, paired: bool) -> Option<(u64, u64)> {
    let (accepted, proposed) = if paired {
        (row["accepted"].as_u64()?, row["proposed"].as_u64()?)
    } else {
        let d = &row["drafts"];
        if d["status"] != "measured" || row["arm"] != "on" || row["verified"] != true {
            return None;
        }
        let accepted = d["accepted"].as_u64()?;
        let proposed = d["generated"].as_u64()?;
        if let Some(rejected) = d["rejected"].as_u64()
            && accepted.checked_add(rejected) != Some(proposed)
        {
            return None;
        }
        (accepted, proposed)
    };
    (accepted <= proposed).then_some((accepted, proposed))
}

pub(super) fn draft_summary(out: &mut Value, rows: &[&Value], independent: bool, paired: bool) {
    let valid: Vec<_> = rows.iter().filter_map(|r| draft(r, paired)).collect();
    let totals = (!valid.is_empty())
        .then(|| {
            valid
                .iter()
                .try_fold((0u64, 0u64), |(sum_a, sum_p), &(a, p)| {
                    Some((sum_a.checked_add(a)?, sum_p.checked_add(p)?))
                })
        })
        .flatten();
    out["accepted"] = json!(totals.map(|(a, _)| a));
    out["proposed"] = json!(totals.map(|(_, p)| p));
    out["rejected"] = json!(totals.map(|(a, p)| p - a));
    out["weighted_acceptance_pct"] = json!(totals.and_then(|(a, p)| pct(a as f64, p as f64)));
    out["acceptance_pct"] = describe(
        valid.iter().filter_map(|&(a, p)| pct(a as f64, p as f64)),
        independent,
    );
    out["no_draft"] = json!(valid.iter().filter(|(_, p)| *p == 0).count());
    let expected = rows.iter().filter(|r| paired || r["arm"] == "on").count();
    out["missing_draft"] = json!(expected - valid.len());
}

fn present_and_different(a: &Value, b: &Value, field: &str) -> bool {
    !a[field].is_null() && !b[field].is_null() && a[field] != b[field]
}

fn eligible(off: &Value, on: &Value) -> Result<(), &'static str> {
    if dependent_source(off) || dependent_source(on) {
        return Err("config_mismatch");
    }
    if segment(off).is_none() || segment(off) != segment(on) {
        return Err("interrupted");
    }
    if off["status"] != "ok" || on["status"] != "ok" {
        return Err("failed");
    }
    if !success(off) || !success(on) {
        return Err("invalid_timing");
    }
    if [off, on].iter().any(|r| {
        r["verified"] != true
            || r["context_shifted"] == true
            || r["unverified_fields"]
                .as_array()
                .is_some_and(|f| !f.is_empty())
    }) || off["implementation"] != "none"
        || on["implementation"] != "ngram-simple"
        || off["drafts"]["generated"].as_u64().is_some_and(|n| n > 0)
    {
        return Err("unverified");
    }
    if [off, on].iter().any(|r| {
        [
            "id",
            "model",
            "digest",
            "workload",
            "prompt_hash",
            "quantization",
        ]
        .iter()
        .any(|k| text(r, k).is_none())
            || ["ctx", "parallel", "max_tokens"]
                .iter()
                .any(|k| positive(&r[*k]).is_none())
            || r["seed"].as_i64().is_none()
            || finite(&r["temperature"]).is_none()
            || !r["params"].is_object()
    }) {
        return Err("missing_identity");
    }
    if !context_matches(off)
        || !context_matches(on)
        || header(off) != header(on)
        || [
            "round",
            "order",
            "lane",
            "cache_action",
            "prompt_tokens",
            "cached_tokens",
            "offloaded_layers",
            "total_layers",
            "sampling_observed",
            "thinking_policy",
        ]
        .iter()
        .any(|k| present_and_different(off, on, k))
        || [
            "n_threads",
            "n_batch",
            "n_ubatch",
            "n_ctx_slot",
            "kv_types",
            "flash",
            "load_mode",
            "build",
        ]
        .iter()
        .any(|k| present_and_different(&off["observed"], &on["observed"], k))
        || off["params"]["speculative"] == true
        || on["params"]["speculative"] == false
    {
        return Err("config_mismatch");
    }
    Ok(())
}

fn observation(off: &Value, on: &Value) -> Value {
    // eligibility has already established finite, positive durations.
    let a = off["wall_ms"].as_f64().unwrap();
    let b = on["wall_ms"].as_f64().unwrap();
    let tps = positive(&on["decode_tps"]).zip(positive(&off["decode_tps"]));
    let ttft = reading(&off["ttft_ms"]).zip(reading(&on["ttft_ms"]));
    let same_text = text(off, "output_hash")
        .zip(text(on, "output_hash"))
        .map(|(a, b)| a == b);
    let same_length = off["decoded"]
        .as_u64()
        .zip(on["decoded"].as_u64())
        .map(|(a, b)| a == b);
    let d = &on["drafts"];
    let counts = draft(on, false);
    let accepted = counts.map(|(a, _)| a);
    let proposed = counts.map(|(_, p)| p);
    let rejected = counts.map(|(a, p)| p - a);
    let verification = counts.and_then(|_| d["verification_steps"].as_u64());
    let contribution = counts.and_then(|(a, _)| {
        let declared = reading(&d["contribution"])?;
        let n = on["decoded"].as_u64()?;
        let ratio = divide(a as f64, n as f64)?;
        (a <= n && (declared - ratio).abs() < 1e-6).then_some(100.0 * ratio)
    });
    let energy_delta = energy(off)
        .zip(energy(on))
        .filter(|_| off["energy_source"] == on["energy_source"]);
    let mut warnings = Vec::new();
    match same_length {
        Some(false) => warnings.push("length_changed"),
        None => warnings.push("missing_length"),
        _ => {}
    }
    if same_text == Some(false) {
        warnings.push("output_changed");
    }
    if [off, on]
        .iter()
        .any(|r| r["quality"]["passed"] == false || r["quality"]["constraints_met"] == false)
    {
        warnings.push("quality_failed");
    }
    if [off, on]
        .iter()
        .any(|r| r["limit_reached"] == true && r["quality"]["passed"] != true)
    {
        warnings.push("output_capped");
    }
    if off["cached_tokens"].as_u64().is_none() || on["cached_tokens"].as_u64().is_none() {
        warnings.push("unknown_cache");
    }
    if proposed == Some(0) {
        warnings.push("zero_candidates");
    } else if proposed.is_none() {
        warnings.push(if d["status"] == "ambiguous" {
            "ambiguous"
        } else {
            "missing_draft"
        });
    }
    let mut pair = header(on);
    for k in ["pair", "round", "order", "implementation", "segment_id"] {
        pair[k] = on[k].clone();
    }
    pair["started_ms"] = json!(
        off["started_ms"]
            .as_i64()
            .zip(on["started_ms"].as_i64())
            .map(|(a, b)| a.min(b))
    );
    // Both observations must have ended before a held-out decision can use
    // them. The first request in a paired block does not reveal the second.
    pair["ended_ms"] = json!(
        off["started_ms"]
            .as_i64()
            .zip(on["started_ms"].as_i64())
            .map(|(ta, tb)| ta
                .saturating_add(a.ceil() as i64)
                .max(tb.saturating_add(b.ceil() as i64)))
    );
    for (key, r) in [("off", off), ("on", on)] {
        pair[format!("{key}_id")] = r["id"].clone();
        pair[format!("{key}_tps")] = json!(reading(&r["decode_tps"]));
        pair[format!("{key}_decoded")] = r["decoded"].clone();
        pair[format!("{key}_quality")] = r["quality"]["passed"].clone();
        pair[format!("{key}_constraints")] = r["quality"]["constraints_met"].clone();
        pair[format!("{key}_capped")] = r["limit_reached"].clone();
        pair[format!("{key}_load_ms")] = json!(positive(&r["load_ms"]));
    }
    pair["off_ms"] = json!(a);
    pair["on_ms"] = json!(b);
    pair["speedup"] = json!(divide(a, b));
    pair["throughput_speedup"] = json!(tps.and_then(|(on, off)| divide(on, off)));
    pair["saved_ms"] = json!(a - b);
    pair["latency_reduction_pct"] = json!(pct(a - b, a));
    pair["ttft_change_ms"] = json!(ttft.map(|(a, b)| b - a));
    pair["ttft_change_pct"] = json!(ttft.and_then(|(a, b)| pct(b - a, a)));
    pair["same_text"] = json!(same_text);
    pair["same_length"] = json!(same_length);
    pair["accepted"] = json!(accepted);
    pair["proposed"] = json!(proposed);
    pair["rejected"] = json!(rejected);
    pair["acceptance_pct"] = json!(counts.and_then(|(a, p)| pct(a as f64, p as f64)));
    pair["rejection_pct"] = json!(counts.and_then(|(a, p)| pct((p - a) as f64, p as f64)));
    pair["contribution_pct"] = json!(contribution);
    pair["verification_steps"] = json!(verification);
    pair["accepted_per_step"] = json!(
        verification
            .zip(accepted)
            .and_then(|(n, a)| divide(a as f64, n as f64))
    );
    pair["accepted_per_s"] = json!(accepted.and_then(|n| divide(n as f64 * 1000.0, b)));
    pair["energy_saving_pct"] = json!(energy_delta.and_then(|(a, b)| pct(a - b, a)));
    pair["energy_source"] = json!(energy_delta.and_then(|_| text(on, "energy_source")));
    pair["energy_per_token_saving_pct"] = json!(energy_delta.and_then(|(a, b)| {
        let base = divide(a, positive(&off["decoded"])?)?;
        let candidate = divide(b, positive(&on["decoded"])?)?;
        pct(base - candidate, base)
    }));
    pair["prompt_repetition_pct"] = on["quality"]["prompt_repetition_pct"].clone();
    pair["source_similarity_pct"] = on["quality"]["source_similarity_pct"].clone();
    pair["thermal_pressure"] = json!(
        [off, on]
            .iter()
            .filter_map(|r| r["thermal_pressure"].as_bool())
            .reduce(|x, y| x || y)
    );
    pair["min_available_mib"] = json!(
        [off, on]
            .iter()
            .filter_map(|r| reading(&r["min_available_mib"]))
            .reduce(f64::min)
    );
    pair["warning_codes"] = json!(warnings);
    pair
}

pub(super) fn matched(rows: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let mut buckets = BTreeMap::<&str, Vec<&Value>>::new();
    let mut ids = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    for row in rows {
        if let Some(id) = text(row, "id")
            && !ids.insert(id)
        {
            duplicates.insert(id);
        }
        if let Some(id) = text(row, "pair") {
            buckets.entry(id).or_default().push(row);
        }
    }
    let mut pairs = Vec::new();
    let mut excluded = Vec::new();
    for (pair, members) in buckets {
        let off = members.iter().find(|r| r["arm"] == "off");
        let on = members.iter().find(|r| r["arm"] == "on");
        let result = if members
            .iter()
            .any(|r| text(r, "id").is_some_and(|id| duplicates.contains(id)))
        {
            Err("ambiguous")
        } else if members.len() > 2 || (members.len() == 2 && (on.is_none() || off.is_none())) {
            Err("duplicate_arm")
        } else if let (Some(off), Some(on)) = (off, on) {
            eligible(off, on).map(|_| observation(off, on))
        } else {
            Err("unpaired")
        };
        match result {
            Ok(value) => pairs.push(value),
            Err(reason) => excluded.push(json!({
                "pair":pair, "reason":reason, "request_ids": members.iter().map(|r| &r["id"]).collect::<Vec<_>>()
            })),
        }
    }
    pairs.sort_by_key(|p| (p["started_ms"].as_i64(), p["round"].as_u64()));
    (pairs, excluded)
}

pub(super) fn comparison(rows: &[&Value], finished: bool, excluded_n: usize) -> Value {
    let mut out = header(rows[0]);
    let independent = rows[0]["parallel"] == 1;
    out["n"] = json!(rows.len());
    out["excluded_n"] = json!(excluded_n);
    for key in [
        "speedup",
        "throughput_speedup",
        "saved_ms",
        "latency_reduction_pct",
        "ttft_change_ms",
        "ttft_change_pct",
        "off_ms",
        "on_ms",
        "off_tps",
        "on_tps",
        "off_decoded",
        "on_decoded",
        "rejection_pct",
        "contribution_pct",
        "accepted_per_step",
        "accepted_per_s",
        "prompt_repetition_pct",
        "source_similarity_pct",
    ] {
        out[key] = describe(rows.iter().filter_map(|r| finite(&r[key])), independent);
    }
    let sources: BTreeSet<_> = rows
        .iter()
        .filter_map(|r| text(r, "energy_source"))
        .collect();
    let scope = (sources.len() == 1)
        .then(|| sources.first().copied())
        .flatten();
    out["energy_source"] = json!(scope);
    for key in ["energy_saving_pct", "energy_per_token_saving_pct"] {
        out[key] = describe(
            rows.iter()
                .filter_map(|r| scope.and_then(|_| finite(&r[key]))),
            independent,
        );
    }
    out["ratio_of_medians"] = json!(
        positive(&out["off_ms"]["median"])
            .zip(positive(&out["on_ms"]["median"]))
            .and_then(|(a, b)| divide(a, b))
    );
    // AB and BA are the scheduler's actual arm order. Keep missing order
    // labels out of both subsets instead of inferring one from the round.
    for (order, key) in [("AB", "order_ab"), ("BA", "order_ba")] {
        out[key] = describe(
            rows.iter()
                .filter(|r| r["order"] == order)
                .filter_map(|r| positive(&r["speedup"])),
            independent,
        );
    }
    out["order_ratio"] = json!(
        positive(&out["order_ab"]["median"])
            .zip(positive(&out["order_ba"]["median"]))
            .and_then(|(ab, ba)| divide(ab, ba))
    );
    let known = rows.iter().filter(|r| r["same_text"].is_boolean()).count();
    let matches = rows.iter().filter(|r| r["same_text"] == true).count();
    out["same_text_n"] = json!(known);
    out["same_text"] = json!(matches);
    out["capped_pairs"] = json!(
        rows.iter()
            .filter(|r| r["on_capped"] == true || r["off_capped"] == true)
            .count()
    );
    out["consistent_pct"] = json!(pct(matches as f64, known as f64));
    draft_summary(&mut out, rows, independent, true);
    let mut codes: BTreeSet<_> = rows
        .iter()
        .filter_map(|r| r["warning_codes"].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if rows.len() < 5 {
        codes.insert("too_few_pairs");
    }
    out["warning_codes"] = json!(codes);
    advisor::assess(&mut out, rows, finished);
    out
}
