//! Compare homogeneous strata only. Permit a single changed factor, record
//! it, and require an interval beyond the practical threshold before alerting.
use super::stats::{context_matches, describe, finite, pct, positive, reading};
use super::{dependent_source, groups, records, text};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const METRICS: [&str; 8] = [
    "decode_tps",
    "ttft_ms",
    "wall_ms",
    "peak_memory_mib",
    "energy_j",
    "acceptance_pct",
    "consistent_pct",
    "error_pct",
];
const AXES: [&str; 12] = [
    "model",
    "ctx",
    "gpu_layers",
    "speculative",
    "parallel",
    "batch",
    "threads",
    "kv",
    "flash",
    "cache",
    "keep_alive_s",
    "warmups",
];

fn design(row: &Value) -> Option<Value> {
    if [
        "model",
        "digest",
        "architecture",
        "quantization",
        "workload",
        "prompt_hash",
        "arm",
    ]
    .iter()
    .any(|key| text(row, key).is_none())
        || ["ctx", "max_tokens", "parallel"]
            .iter()
            .any(|key| positive(&row[*key]).is_none())
        || row["seed"].as_i64().is_none()
        || finite(&row["temperature"]).is_none()
        || !row["params"].is_object()
    {
        return None;
    }
    let params = &row["params"];
    let mut rest = params.clone();
    let fields = rest.as_object_mut()?;
    for key in AXES.into_iter().chain(["ngram_n", "ngram_m", "ngram_hits"]) {
        fields.remove(key);
    }
    let mut factors = json!({
        "task":[row["workload"],row["prompt_hash"],row["template"],row["max_tokens"],row["seed"],row["temperature"],
                row["architecture"],row["parameters"],row["phase"],rest],
        "model":[row["model"],row["digest"],row["quantization"]],
        "ctx":row["ctx"],"parallel":row["parallel"],
        "speculative":[row["arm"],params["ngram_n"],params["ngram_m"],params["ngram_hits"]],
    });
    for key in &AXES[5..] {
        factors[*key] = params[*key].clone();
    }
    factors["gpu_layers"] = params["gpu_layers"].clone();
    Some(factors)
}

type Blocks<'a> = BTreeMap<String, Vec<&'a Value>>;

fn blocks<'a>(rows: &'a [Value], designs: &[Value], changes: &[&str]) -> Option<Blocks<'a>> {
    let mut by_key = Blocks::new();
    let mut controls = BTreeMap::new();
    for (row, factors) in rows.iter().zip(designs) {
        let mut fixed = factors.clone();
        if let Some(&key) = changes.first() {
            fixed.as_object_mut()?.remove(key);
        }
        let id = fixed.to_string();
        if let Some(prev) = controls.insert(id.clone(), factors)
            && prev != factors
        {
            // Two variants on the same side would make the reference ambiguous.
            return None;
        }
        by_key.entry(id).or_default().push(row);
    }
    Some(by_key)
}

fn align<'a>(
    a: &'a Value,
    b: &'a Value,
    changes: &mut Vec<&'static str>,
) -> Result<(Blocks<'a>, Blocks<'a>), &'static str> {
    if records(a).is_empty() || records(b).is_empty() {
        return Err("no_samples");
    }
    let ha = text(&a["hardware"], "fingerprint");
    let hb = text(&b["hardware"], "fingerprint");
    if ha.is_none() || hb.is_none() {
        return Err("missing_identity");
    }
    if ha != hb
        || [
            "arch", "cpu", "gpu", "threads", "ram_mib", "vram_mib", "os", "driver",
        ]
        .iter()
        .any(|k| a["hardware"][*k] != b["hardware"][*k])
    {
        return Err("hardware_mismatch");
    }
    if a["config"]["mode"] != b["config"]["mode"]
        || a["config"]["backend"] != b["config"]["backend"]
        || text(a, "source_id")
            .or_else(|| text(a, "id"))
            .is_some_and(|id| text(b, "source_id").or_else(|| text(b, "id")) == Some(id))
        || records(a).iter().chain(records(b)).any(|r| {
            r["status"] == "ok"
                && (r["verified"] != true
                    || !context_matches(r)
                    || r["context_shifted"] == true
                    || r["unverified_fields"]
                        .as_array()
                        .is_some_and(|f| !f.is_empty()))
        })
    {
        return Err("config_mismatch");
    }
    if a["hud_version"] != b["hud_version"] {
        changes.push("hud_version");
    }
    if a["ollama_version"] != b["ollama_version"] || a["backend_version"] != b["backend_version"] {
        changes.push("backend_version");
    }
    let designs = |v: &Value| {
        records(v)
            .iter()
            .map(design)
            .collect::<Option<Vec<_>>>()
            .ok_or("missing_identity")
    };
    let (da, db) = (designs(a)?, designs(b)?);
    let values = |d: &[Value], axis: &str| {
        d.iter()
            .map(|f| f[axis].to_string())
            .collect::<BTreeSet<_>>()
    };
    if values(&da, "task") != values(&db, "task") {
        return Err("workload_mismatch");
    }
    for axis in AXES {
        if values(&da, axis) != values(&db, axis) {
            changes.push(axis);
        }
    }
    if changes.len() > 1 {
        return Err("multiple_changes");
    }
    let x = blocks(records(a), &da, changes).ok_or("config_mismatch")?;
    let y = blocks(records(b), &db, changes).ok_or("config_mismatch")?;
    if !x.keys().eq(y.keys()) {
        return Err("config_mismatch");
    }
    // Automatic placement can change even when the requested config did
    // not. Do not silently attribute an offload or cache change to a version.
    for (key, rows) in &x {
        if rows.iter().any(|r| groups::success(r)) && y[key].iter().any(|r| groups::success(r)) {
            for (control, field) in [
                ("gpu_layers", "/offloaded_layers"),
                ("cache", "/cached_tokens"),
                ("cache", "/cache_action"),
                ("threads", "/observed/n_threads"),
                ("batch", "/observed/n_batch"),
                ("flash", "/observed/flash"),
                ("kv", "/observed/kv_types"),
                ("load_mode", "/observed/load_mode"),
                ("backend_version", "/observed/build"),
                ("sampling", "/sampling_observed"),
            ] {
                if !changes.contains(&control) && !same_distribution(rows, &y[key], field) {
                    return Err("config_mismatch");
                }
            }
        }
    }
    Ok((x, y))
}

fn same_distribution(a: &[&Value], b: &[&Value], field: &str) -> bool {
    let frequencies = |rows: &[&Value]| {
        let mut counts = BTreeMap::<String, u64>::new();
        let mut n = 0u64;
        for r in rows.iter().filter(|r| groups::success(r)) {
            let key = r.pointer(field).unwrap_or(&Value::Null).to_string();
            *counts.entry(key).or_default() += 1;
            n += 1;
        }
        (counts, n)
    };
    let ((x, n), (y, m)) = (frequencies(a), frequencies(b));
    x.len() == y.len()
        && x.iter()
            .all(|(key, &count)| y.get(key).is_some_and(|v| v * n == count * m))
}

#[derive(Default)]
struct Estimate {
    n: usize,
    center: Option<f64>,
    interval: Option<[f64; 2]>,
}

// Wilson score intervals behave sensibly even when no requests fail.
fn proportion(count: usize, n: usize, independent: bool) -> Estimate {
    let Some(p) = pct(count as f64, n as f64) else {
        return Estimate::default();
    };
    let interval = (independent && n >= 6).then(|| {
        let z = 1.959963984540054;
        let m = n as f64;
        let q = p / 100.0;
        let c = q + z * z / (2.0 * m);
        let e = z * ((q * (1.0 - q) + z * z / (4.0 * m)) / m).sqrt();
        let scale = 100.0 / (1.0 + z * z / m);
        [((c - e) * scale).max(0.0), ((c + e) * scale).min(100.0)]
    });
    Estimate {
        n,
        center: Some(p),
        interval,
    }
}

fn estimate(rows: &[&Value], metric: &str, independent: bool) -> Estimate {
    if metric == "error_pct" {
        let attempts = rows
            .iter()
            .filter(|r| matches!(r["status"].as_str(), Some("ok" | "error")))
            .count();
        let errors = rows.iter().filter(|r| r["status"] == "error").count();
        return proportion(errors, attempts, independent);
    }
    let mut ok: Vec<_> = rows
        .iter()
        .copied()
        .filter(|r| groups::success(r))
        .collect();
    if metric == "consistent_pct" {
        ok.sort_by_key(|r| r["started_ms"].as_i64());
        let matches: Vec<_> = ok
            .as_chunks::<2>()
            .0
            .iter()
            .filter_map(|p| Some(text(p[0], "output_hash")? == text(p[1], "output_hash")?))
            .collect();
        return proportion(
            matches.iter().filter(|m| **m).count(),
            matches.len(),
            independent,
        );
    }
    let metric_values = ok.iter().filter_map(|r| match metric {
        "energy_j" => groups::energy(r),
        "acceptance_pct" => {
            let (a, p) = super::pairing::draft(r, false)?;
            pct(a as f64, p as f64)
        }
        _ => reading(&r[metric]),
    });
    let stats = describe(metric_values, independent);
    let bounds = &stats["ci95"];
    Estimate {
        n: stats["n"].as_u64().unwrap_or_default() as usize,
        center: finite(&stats["median"]),
        interval: finite(&bounds[0])
            .zip(finite(&bounds[1]))
            .map(|(x, y)| [x, y]),
    }
}

fn metric_row(
    key: &str,
    a: &[&Value],
    b: &[&Value],
    threshold: f64,
    independent: bool,
    same_length: bool,
) -> Value {
    let pp = key.ends_with("_pct");
    let increasing_is_bad = !matches!(key, "decode_tps" | "acceptance_pct" | "consistent_pct");
    let sensor_match = key != "energy_j"
        || a.iter()
            .chain(b)
            .filter(|r| groups::energy(r).is_some())
            .filter_map(|r| text(r, "energy_source"))
            .collect::<BTreeSet<_>>()
            .len()
            == 1;
    // Different generation lengths can change all post-prefill timings. A
    // request that finished early is not automatically a throughput win.
    let count_sensitive = matches!(
        key,
        "wall_ms" | "decode_tps" | "energy_j" | "acceptance_pct"
    );
    let equal_work = !count_sensitive || same_length;
    let (x, y) = if sensor_match {
        (
            estimate(a, key, independent && equal_work),
            estimate(b, key, independent && equal_work),
        )
    } else {
        (Estimate::default(), Estimate::default())
    };
    let change = |v: f64, w: f64| if pp { Some(w - v) } else { pct(w - v, v) };
    let delta = x
        .center
        .zip(y.center)
        .filter(|_| sensor_match)
        .and_then(|(x, y)| change(x, y));
    let interval = x
        .interval
        .zip(y.interval)
        .filter(|_| sensor_match)
        .and_then(|([a, b], [c, d])| Some([change(b, c)?, change(a, d)?]));
    let status = match (delta, interval) {
        (None, _) => "unavailable",
        (_, None) => "inconclusive",
        (_, Some([lo, _])) if lo > threshold => {
            if increasing_is_bad {
                "regression"
            } else {
                "improvement"
            }
        }
        (_, Some([_, hi])) if hi < -threshold => {
            if increasing_is_bad {
                "improvement"
            } else {
                "regression"
            }
        }
        (_, Some([lo, hi])) if lo >= -threshold && hi <= threshold => "stable",
        _ => "inconclusive",
    };
    json!({
        "baseline_model":a[0]["model"], "baseline_ctx":a[0]["ctx"], "baseline_arm":a[0]["arm"],
        "model":b[0]["model"],"workload":b[0]["workload"],"ctx":b[0]["ctx"],"arm":b[0]["arm"],
        "metric":key,"baseline":x.center,"candidate":y.center,"change_pct":delta,"unit":if pp{"pp"}else{"%"},
        "n_baseline":x.n,"n_candidate":y.n,"status":status,
        "baseline_ci95":x.interval,"candidate_ci95":y.interval,"change_bounds":interval,
        "workload_matched":equal_work
    })
}

/// Preserve descriptive comparisons for unfinished studies, without treating a
/// partial sample as the user's completed performance baseline. An imported
/// archive needs both its original final state and recomputed local coverage.
fn complete_source(study: &Value) -> bool {
    let rows = records(study);
    let coverage = &study["coverage"];
    let measured = match study["status"].as_str() {
        Some("completed") => study["data_quality"] == "measured",
        Some("imported") => {
            study["source_data_quality"] == "measured" && coverage["complete"] == true
        }
        _ => false,
    };
    if !super::finished(study)
        || !measured
        || rows.is_empty()
        || study["source_format"] == "perf_spec_v0.4"
        || rows.iter().any(|r| {
            !groups::success(r)
                || r["verified"] != true
                || (r["arm"] == "on" && r["drafts"]["status"] != "measured")
        })
    {
        return false;
    }
    // Current journals and imports already computed coverage once. Only
    // reconstruct the full pair accounting for older native captures.
    let legacy = coverage.is_null().then(|| super::coverage(rows));
    let checked = legacy.as_ref().unwrap_or(coverage);
    if checked["complete"] != true {
        return false;
    }
    if study["config"]["mode"] == "ab" {
        return rows.len().is_multiple_of(2)
            && rows.iter().all(|r| text(r, "pair").is_some())
            && checked
                .get("valid_pairs")
                .is_none_or(|v| v == rows.len() / 2);
    }
    true
}

pub fn compare(baseline: &Value, candidate: &Value, threshold_pct: f64) -> Value {
    let threshold = if threshold_pct.is_finite() && threshold_pct >= 0.0 {
        threshold_pct
    } else {
        10.0
    };
    let mut changes = Vec::new();
    let aligned = align(baseline, candidate, &mut changes);
    let mut metrics = Vec::new();
    let comparable = aligned.is_ok();
    let complete = comparable && complete_source(baseline) && complete_source(candidate);
    let independent = complete
        && !matches!(baseline["config"]["mode"].as_str(), Some("stress" | "tune"))
        && !records(baseline)
            .iter()
            .chain(records(candidate))
            .any(|r| dependent_source(r) || r["parallel"] != 1);
    let reason = match aligned {
        Ok((a, b)) => {
            for (k, rows) in a {
                let same_length = rows
                    .iter()
                    .chain(&b[&k])
                    .filter(|r| groups::success(r))
                    .all(|r| r["decoded"].as_u64().is_some())
                    && same_distribution(&rows, &b[&k], "/decoded");
                for key in METRICS {
                    metrics.push(metric_row(
                        key,
                        &rows,
                        &b[&k],
                        threshold,
                        independent,
                        same_length,
                    ));
                }
            }
            if complete { "comparable" } else { "incomplete" }
        }
        Err(e) => e,
    };
    let origin = |study: &Value| {
        let field = if study["status"] == "imported" {
            "source_id"
        } else {
            "id"
        };
        text(study, field).map(str::to_owned)
    };
    json!({"schema":"ollama-hud-regression-v1","baseline_id":baseline["id"],"candidate_id":candidate["id"],
           "baseline_source_id":origin(baseline),"candidate_source_id":origin(candidate),
           "comparable":comparable,"descriptive_only":comparable && !independent,"reason":reason,"threshold_pct":threshold,
           "changes":changes,"metrics":metrics})
}
