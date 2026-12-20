use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

use super::stats::{context_matches, describe, divide, median, pct, positive, reading};
use super::{dependent_source, header, records, segment, text};

pub(super) fn success(row: &Value) -> bool {
    row["status"] == "ok" && positive(&row["wall_ms"]).is_some()
}

pub(super) fn energy(row: &Value) -> Option<f64> {
    // A device integral across simultaneous requests is not per-request energy.
    (row["parallel"] == 1 && text(row, "energy_source").is_some())
        .then(|| positive(&row["energy_j"]))
        .flatten()
}

fn source(rows: &[&Value]) -> Option<String> {
    let mut known = rows
        .iter()
        .filter(|r| energy(r).is_some())
        .filter_map(|r| text(r, "energy_source"));
    let first = known.next()?;
    known.all(|s| s == first).then(|| first.to_string())
}

pub(super) fn consistency(rows: &[&Value]) -> Option<f64> {
    let mut counts = BTreeMap::<&str, usize>::new();
    for hash in rows.iter().filter_map(|r| text(r, "output_hash")) {
        *counts.entry(hash).or_default() += 1;
    }
    let total = counts.values().sum::<usize>() as f64;
    let matches = counts.values().map(|&n| n as f64 * (n - 1) as f64).sum();
    pct(matches, total * (total - 1.0))
}

fn counts(rows: &[&Value], ok: &[&Value]) -> Value {
    let n = rows.len();
    let cancelled = rows.iter().filter(|r| r["status"] == "cancelled").count();
    let failed = rows
        .iter()
        .filter(|r| r["status"] == "error" || (r["status"] == "ok" && !success(r)))
        .count();
    let attempts = ok.len() + failed;
    let peak = |key: &str| ok.iter().filter_map(|r| reading(&r[key])).reduce(f64::max);
    json!({
        "total": n, "succeeded":ok.len(), "failed":failed,"cancelled":cancelled,
        "error_pct": pct(failed as f64,attempts as f64), "success_pct":pct(ok.len() as f64,attempts as f64),
        "peak_memory_mib":peak("peak_memory_mib"), "peak_gpu_mib":peak("peak_gpu_mib"),
    })
}

pub(super) fn overview(rows: &[Value]) -> Value {
    let all: Vec<_> = rows.iter().collect();
    let ok: Vec<_> = rows.iter().filter(|r| success(r)).collect();
    let mut out = counts(&all, &ok);
    for key in ["wall_ms", "ttft_ms", "decode_tps"] {
        out[key] = describe(ok.iter().filter_map(|r| reading(&r[key])), false);
    }
    let sensor = source(&ok);
    // Only present experiment totals for complete coverage of successful requests.
    let total = sensor
        .as_ref()
        .and_then(|_| ok.iter().map(|r| energy(r)).sum::<Option<f64>>());
    let decoded = ok
        .iter()
        .map(|r| reading(&r["decoded"]))
        .sum::<Option<f64>>();
    out["energy_j"] = json!(total);
    out["energy_source"] = json!(sensor);
    out["energy_n"] = json!(ok.iter().filter(|r| energy(r).is_some()).count());
    out["tokens_per_joule"] = json!(total.zip(decoded).and_then(|(j, n)| divide(n, j)));
    out
}

pub(super) fn describe_group(rows: &[&Value], experiment: &Value) -> Value {
    let ok: Vec<_> = rows.iter().copied().filter(|r| success(r)).collect();
    let mut out = counts(rows, &ok);
    let first = rows[0];
    if let Some(h) = header(first).as_object() {
        for (k, v) in h {
            out[k] = v.clone();
        }
    }
    out["first_id"] = first["id"].clone();
    out["arm"] = first["arm"].clone();
    out["verified_n"] = json!(
        ok.iter()
            .filter(|r| r["verified"] == true && context_matches(r))
            .count()
    );
    let observed_ctx = |r: &Value| r["observed"]["slot_context"].as_u64().filter(|n| *n > 0);
    out["slot_context"] = describe(
        ok.iter().filter_map(|r| observed_ctx(r).map(|n| n as f64)),
        false,
    );
    out["ctx_mismatch_n"] = json!(
        ok.iter()
            .filter(|r| observed_ctx(r).is_some_and(|n| r["ctx"] != n))
            .count()
    );
    out["slot_headroom"] = describe(
        ok.iter().filter_map(|r| {
            observed_ctx(r)?
                .checked_sub(r["context_used"].as_u64()?)
                .map(|n| n as f64)
        }),
        false,
    );
    let independent = first["parallel"] == 1
        && !dependent_source(first)
        && ok
            .iter()
            .all(|r| r["verified"] == true && context_matches(r))
        && !matches!(
            experiment["config"]["mode"].as_str(),
            Some("stress" | "tune")
        );
    for key in [
        "wall_ms",
        "ttft_ms",
        "decode_tps",
        "prefill_tps",
        "chars_per_s",
        "bytes_per_s",
        "request_load_ms",
        "cache_prepare_ms",
        "decoded",
        "prompt_tokens",
        "cached_tokens",
        "kv_mib",
        "compute_mib",
        "weights_mib",
        "offloaded_layers",
        "total_layers",
        "context_used",
        "remaining_tokens",
        "queue_ms",
        "cpu_w",
        "gpu_w",
    ] {
        out[key] = describe(ok.iter().filter_map(|r| reading(&r[key])), independent);
    }
    // The same load and batch values may appear on every lane. Counting them
    // independently would inflate both the sample count and the confidence.
    let mut loads = BTreeSet::new();
    out["load_ms"] = describe(
        ok.iter().filter_map(|r| {
            let ms = reading(&r["load_ms"])?;
            text(r, "load_id")
                .is_none_or(|id| loads.insert(id))
                .then_some(ms)
        }),
        independent,
    );
    let mut batches = BTreeMap::<&str, Vec<&Value>>::new();
    for row in &ok {
        if let Some(id) = text(row, "batch_id") {
            batches.entry(id).or_default().push(row);
        }
    }
    for key in ["batch_tps", "batch_wall_ms"] {
        out[key] = describe(
            batches.values().filter_map(|batch| {
                (batch[0]["parallel"] == batch.len()
                    && batch.iter().all(|r| r[key] == batch[0][key]))
                .then(|| positive(&batch[0][key]))
                .flatten()
            }),
            independent,
        );
    }
    let sensor = source(&ok);
    out["power_w"] = describe(
        ok.iter()
            .filter_map(|r| sensor.as_ref().and_then(|_| reading(&r["power_w"]))),
        independent,
    );
    let measured: Vec<_> = ok
        .iter()
        .filter_map(|r| {
            sensor
                .as_ref()
                .and_then(|_| energy(r))
                .map(|j| (j, positive(&r["decoded"])))
        })
        .collect();
    out["energy_source"] = json!(sensor);
    out["energy_j"] = describe(measured.iter().map(|(j, _)| *j), independent);
    out["tokens_per_joule"] = describe(
        measured.iter().filter_map(|(j, n)| divide((*n)?, *j)),
        independent,
    );
    for (key, scale) in [("joules_per_token", 1.0), ("joules_per_1k", 1000.0)] {
        out[key] = describe(
            measured
                .iter()
                .filter_map(|(j, n)| divide(*j * scale, (*n)?)),
            independent,
        );
    }
    let checks: Vec<_> = ok
        .iter()
        .filter_map(|r| r["quality"]["passed"].as_bool())
        .collect();
    out["quality_checked"] = json!(checks.len());
    out["quality_passed"] = json!(checks.iter().filter(|v| **v).count());
    out["capped"] = json!(ok.iter().filter(|r| r["limit_reached"] == true).count());
    out["completed_per_s"] = describe(
        batches.values().filter_map(|batch| {
            if batch[0]["parallel"] != batch.len()
                || !batch.iter().all(|r| {
                    r["quality"]["passed"] == true
                        && r["batch_wall_ms"] == batch[0]["batch_wall_ms"]
                })
            {
                return None;
            }
            divide(
                1000. * batch.len() as f64,
                positive(&batch[0]["batch_wall_ms"])?,
            )
        }),
        independent,
    );
    out["consistent_pct"] = json!(consistency(&ok));
    out["pareto"] = Value::Null;
    super::pairing::draft_summary(&mut out, &ok, independent, false);
    out
}

fn objectives(group: &Value) -> Option<[f64; 3]> {
    let rate = positive(&group["chars_per_s"]["median"])?;
    let memory = positive(&group["peak_memory_mib"])?;
    let latency = positive(&group["wall_ms"]["median"])?;
    Some([-rate, memory, latency])
}

/// Compare models on the same visible workload. Tokenizers do not share a
/// scale. This resource frontier does not make an output-quality claim.
pub(super) fn pareto(groups: &mut [Value]) {
    let mut sets = BTreeMap::<String, Vec<(usize, [f64; 3])>>::new();
    for (i, g) in groups.iter().enumerate() {
        if dependent_source(g)
            || g["failed"] != 0
            || g["verified_n"] != g["succeeded"]
            || text(g, "prompt_hash").is_none()
        {
            continue;
        }
        if let Some(o) = objectives(g) {
            let key = json!([
                g["workload"],
                g["prompt_hash"],
                g["arm"],
                g["ctx"],
                g["max_tokens"],
                g["parallel"],
                g["seed"],
                g["temperature"],
                g["params"]
            ]);
            sets.entry(key.to_string()).or_default().push((i, o));
        }
    }
    for set in sets.values().filter(|s| s.len() >= 2) {
        for &(i, p) in set {
            let dominated = set
                .iter()
                .any(|(_, q)| p != *q && q.iter().zip(p).all(|(a, b)| *a <= b));
            groups[i]["pareto"] = json!(!dominated);
        }
    }
}

fn window_change(rows: &[&Value], key: &str, width: usize) -> Option<(f64, f64)> {
    if rows.len() < width * 2 || width == 0 {
        return None;
    }
    let sample = |slice: &[&Value]| {
        let v: Vec<_> = slice.iter().filter_map(|r| reading(&r[key])).collect();
        (v.len() == slice.len())
            .then(|| median(v.into_iter()))
            .flatten()
    };
    Some((
        sample(&rows[..width])?,
        sample(&rows[rows.len() - width..])?,
    ))
}

pub(super) fn stress(experiment: &Value) -> Value {
    if experiment["config"]["mode"] != "stress" && experiment["mode"] != "stress" {
        return Value::Null;
    }
    let mut rows: Vec<_> = records(experiment).iter().filter(|r| success(r)).collect();
    rows.sort_by_key(|r| r["started_ms"].as_i64());
    // A fresh process breaks the sustained series, even on legacy journals
    // without segment IDs. Descriptive per-request percentiles remain useful.
    let segments: BTreeSet<_> = rows.iter().map(|row| segment(row)).collect();
    let loads: BTreeSet<_> = rows.iter().filter_map(|row| text(row, "load_id")).collect();
    let ports: BTreeSet<_> = rows
        .iter()
        .filter_map(|row| row["runner_port"].as_u64())
        .collect();
    let continuous =
        segments.len() == 1 && !segments.contains(&None) && loads.len() <= 1 && ports.len() <= 1;
    let width = if continuous {
        (rows.len() / 4).max(3)
    } else {
        0
    };
    let speed = window_change(&rows, "decode_tps", width);
    let growth = |key: &str| window_change(&rows, key, width).map(|(a, b)| b - a);
    let memory_growth = growth("peak_memory_mib");
    let memory: Vec<_> = rows
        .iter()
        .filter_map(|r| reading(&r["peak_memory_mib"]))
        .collect();
    // A growth warning is not a diagnosis of a leak. At least three increasing
    // windows and substantial growth are required even to flag the pattern.
    let possible_leak =
        (continuous && memory.len() >= 12 && memory.len() == rows.len()).then(|| {
            let bins: Vec<_> = memory
                .chunks_exact(width)
                .filter_map(|s| median(s.iter().copied()))
                .collect();
            bins.windows(2).all(|w| w[1] > w[0])
                && memory_growth.is_some_and(|delta| delta > 128.0_f64.max(bins[0] * 0.10))
        });
    json!({
        "continuous":continuous,"segments":segments.len(),"load_sessions":loads.len(),
        "wall_ms":describe(rows.iter().filter_map(|r| positive(&r["wall_ms"])),false),
        "ttft_ms":describe(rows.iter().filter_map(|r| reading(&r["ttft_ms"])),false),
        "window_n":width,"first_tps":speed.map(|v| v.0),"last_tps":speed.map(|v| v.1),
        "decay_pct": speed.and_then(|(a,b)| pct(a-b,a)), "memory_growth_mib":memory_growth,
        "swap_growth_mib":growth("swap_mib"), "possible_leak":possible_leak
    })
}
