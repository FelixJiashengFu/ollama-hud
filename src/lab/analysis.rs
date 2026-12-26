//! Analysis of local experiment schema v1. Recompute summaries from raw
//! observations when reading imports. Never trust an imported speedup.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

mod advisor;
mod diagnostics;
mod edits;
mod groups;
mod pairing;
pub(super) mod planner;
mod regression;
pub(crate) mod stats;

pub use regression::compare;

fn records(experiment: &Value) -> &[Value] {
    experiment["records"].as_array().map_or(&[], Vec::as_slice)
}

fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row[key].as_str().filter(|s| !s.trim().is_empty())
}

/// Legacy records have one implicit segment. A missing ID never matches an
/// explicitly named segment, and malformed IDs cannot certify a comparison.
pub(super) fn segment(row: &Value) -> Option<&str> {
    if row["segment_id"].is_null() {
        Some("")
    } else {
        text(row, "segment_id")
    }
}

fn config(row: &Value) -> Value {
    let mut params = row["params"].clone();
    if let Some(map) = params.as_object_mut() {
        map.remove("speculative");
    }
    params
}

/// In a temporary comparison the outer mode is always "compare". Continuous
/// requests and tuning trials keep their original study as a sampling unit.
fn dependent_source(row: &Value) -> bool {
    matches!(row["source_mode"].as_str(), Some("stress" | "tune"))
}

/// Keep different digests, prompts and parameter trials in separate strata.
/// The only parameter allowed to differ in a speculation pair is speculation.
/// Check segments within each pair, never split complete pairs by segment.
fn header(row: &Value) -> Value {
    let mut h = json!({"params":config(row)});
    if dependent_source(row) {
        h["source_mode"] = row["source_mode"].clone();
        h["experiment_id"] = row["experiment_id"].clone();
    }
    for key in [
        "model",
        "digest",
        "quantization",
        "architecture",
        "parameters",
        "size_bytes",
        "workload",
        "prompt_hash",
        "template",
        "edit_pct",
        "ctx",
        "parallel",
        "max_tokens",
        "seed",
        "temperature",
        "phase",
    ] {
        if let Some(v) = row.get(key) {
            h[key] = v.clone();
        }
    }
    h
}

fn partition<'a>(
    rows: impl Iterator<Item = &'a Value>,
    with_arm: bool,
) -> BTreeMap<String, Vec<&'a Value>> {
    let mut strata: BTreeMap<String, Vec<&'a Value>> = BTreeMap::new();
    for row in rows {
        let mut h = header(row);
        if with_arm {
            h["arm"] = row["arm"].clone();
        }
        strata.entry(h.to_string()).or_default().push(row);
    }
    strata
}

/// A pair rejected for conflicting controls can affect two strata. Count
/// each ID at most once per stratum, even when both arms failed.
fn excluded_counts(rows: &[Value], excluded: &[Value]) -> BTreeMap<String, usize> {
    if excluded.is_empty() {
        return BTreeMap::new();
    }
    let ids: BTreeSet<_> = excluded.iter().filter_map(|e| text(e, "pair")).collect();
    let mut affected = BTreeMap::<String, BTreeSet<&str>>::new();
    for row in rows {
        if let Some(id) = text(row, "pair").filter(|id| ids.contains(*id)) {
            affected
                .entry(header(row).to_string())
                .or_default()
                .insert(id);
        }
    }
    affected.into_iter().map(|(k, v)| (k, v.len())).collect()
}

pub(super) fn lang(en: impl Into<String>, zh: impl Into<String>) -> Value {
    json!({"en":en.into(), "zh":zh.into()})
}

/// Completion concerns attempted work. A finished study may still have
/// failed requests in a different workload. Keep those two checks separate.
pub(super) fn finished(study: &Value) -> bool {
    let completed = match study["status"].as_str() {
        Some("completed") => true,
        Some("imported") => study["source_status"] == "completed",
        _ => false,
    };
    completed
        && study["coverage"]["schedule_complete"] != false
        && ["done", "total"].iter().all(|key| {
            study["progress"]
                .get(*key)
                .is_none_or(|n| n == records(study).len())
        })
}

pub(super) fn coverage(rows: &[Value]) -> Value {
    let invalid = rows
        .iter()
        .filter(|r| r["status"] != "ok" || r["verified"] != true || !stats::context_matches(r))
        .count();
    let missing = rows
        .iter()
        .filter(|r| r["arm"] == "on" && r["drafts"]["status"] != "measured")
        .count();
    let (pairs, excluded) = pairing::matched(rows);
    json!({"complete":!rows.is_empty() && invalid==0 && missing==0 && excluded.is_empty(),
        "valid_pairs":pairs.len(),"excluded_pairs":excluded.len(),"unverified_or_failed":invalid,"unknown_draft_requests":missing})
}

pub fn summarize(experiment: &Value) -> Value {
    let rows = records(experiment);
    let finished = finished(experiment);
    let mut summary = groups::overview(rows);
    let mut groups: Vec<_> = partition(rows.iter(), true)
        .into_values()
        .map(|group| groups::describe_group(&group, experiment))
        .collect();
    groups::pareto(&mut groups);
    let (pairs, excluded) = pairing::matched(rows);
    let counts = excluded_counts(rows, &excluded);
    let comparisons: Vec<_> = partition(pairs.iter(), false)
        .into_iter()
        .map(|(key, group)| {
            let excluded_n = counts.get(&key).copied().unwrap_or_default();
            pairing::comparison(&group, finished, excluded_n)
        })
        .collect();
    let stress = groups::stress(experiment);
    let diagnostics = diagnostics::evaluate(experiment, &comparisons, &stress);
    summary["policies"] = advisor::policies(&pairs);
    summary["stress"] = stress;
    summary["diagnostics"] = Value::Array(diagnostics);
    if finished
        && excluded.is_empty()
        && let Some(change) = edits::transition(experiment, &comparisons)
    {
        summary["edit_transition"] = change;
    }
    summary["comparisons"] = Value::Array(comparisons);
    summary["groups"] = Value::Array(groups);
    summary["pairs"] = Value::Array(pairs);
    summary["excluded_pairs"] = Value::Array(excluded);
    summary
}

#[cfg(test)]
mod tests;

#[test]
fn slot_capacity_and_requested_budget_remain_separate() {
    let rows = [
        json!({"ctx":1024,"observed":{"slot_context":2048},"arm":"off",
        "status":"ok","wall_ms":500,"context_used":404,"remaining_tokens":619,
        "slot_remaining":620,"verified":true}),
    ];
    let r = groups::describe_group(&[&rows[0]], &json!({}));
    assert_eq!(r["slot_context"]["median"], 2048.);
    assert_eq!(r["slot_headroom"]["median"], 1644.);
    assert_eq!(r["remaining_tokens"]["median"], 619.);
    assert_eq!(r["ctx_mismatch_n"], 1);
    assert_eq!(r["verified_n"], 0);
    assert_eq!(coverage(&rows)["complete"], false);
}
