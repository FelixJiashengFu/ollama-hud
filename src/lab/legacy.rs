//! Read v0.4 tests/perf_spec.py files and the packaged M2 report. Preserve
//! timed rows, but never invent individual counts or certify the server mode.
use super::{Config, fingerprint, tasks};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub fn adapt(archive: Value) -> Result<Value> {
    if archive.get("schema_version").is_some() {
        return Ok(archive);
    }
    let v = archive.get("speculative").unwrap_or(&archive);
    let tag = v["model"]
        .as_str()
        .context("Unsupported historical archive")?;
    let legacy = v["workloads"]
        .as_object()
        .context("No historical workload records")?;
    ensure!(
        !legacy.is_empty() && legacy.len() <= 3,
        "Expected a v0.4 speculation report"
    );
    let mut c = Config {
        models: vec![tag.into()],
        name: format!("v0.4 · {tag}"),
        workloads: vec![],
        repeats: 1,
        description:
            "perf_spec.py · Legacy timings, backend mode unverified / 历史计时，未核验运行模式"
                .into(),
        ..Config::default()
    };
    let archive_hash = fingerprint(v.to_string().as_bytes());
    let mut rows = Vec::new();
    for (name, group) in legacy {
        ensure!(
            matches!(name.as_str(), "copy" | "edit" | "free"),
            "Unknown historical task"
        );
        c.workloads.push(name.clone());
        let runs = group["runs"]
            .as_array()
            .context("Missing historical runs")?;
        ensure!(
            (1..=30).contains(&runs.len()),
            "Invalid v0.4 repetition count"
        );
        c.repeats = c.repeats.max(runs.len());
        for r in runs {
            let round = r["pair"]
                .as_u64()
                .filter(|&n| n > 0)
                .context("Missing historical pair ID")?;
            let id = format!("legacy-{}-{name}-{round}", &archive_hash[..24]);
            for (arm, k) in [("off", "baseline"), ("on", "ngram")] {
                let source = &r[k];
                let mut row = json!({"id":format!("{id}-{arm}"),"pair":id,"round":round,
                    "arm":arm,"model":tag,"workload":name,"status":"ok","verified":false,
                    "unverified_fields":["legacy_backend","model_digest","attribution"],
                    "implementation":null,"legacy_same_text":r["same_text"].as_bool(),
                    "drafts":{"status":"unavailable","source":"legacy","confidence":"none","reason":"no_task_report"},
                    "ctx":archive["ctx"].as_u64(),"seed":archive["seed"].as_u64(),
                    "cached_tokens":source["cached"].as_u64()});
                for field in ["wall_ms", "ttft_ms", "decoded", "decode_tps"] {
                    ensure!(
                        source[field]
                            .as_f64()
                            .is_some_and(|n| n.is_finite() && n >= 0.),
                        "Invalid v0.4 timing"
                    );
                    row[field] = source[field].clone();
                }
                rows.push(row);
            }
        }
    }
    c.validate()?;
    Ok(
        json!({"schema_version":1,"id":archive_hash,"source_format":"perf_spec_v0.4",
        "config":c,"tasks":tasks::select(&c.workloads),"hardware":{"legacy_label":archive["hardware"].as_str(),"os":archive["os"].as_str()},
        "hud_version":"0.4","ollama_version":archive["ollama"].as_str(),
        "model_info":[{"name":tag}],"records":rows}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn m2_rows_remain_unverified_and_never_supply_new_acceptance() {
        let old: Value =
            serde_json::from_str(include_str!("../../docs/benchmarks/m2-parallel.json")).unwrap();
        let study = adapt(old).unwrap();
        assert_eq!(study["records"].as_array().unwrap().len(), 30);
        let summary = super::super::analysis::summarize(&study);
        assert!(summary["pairs"].as_array().unwrap().is_empty());
        assert_eq!(summary["excluded_pairs"].as_array().unwrap().len(), 15);
        assert!(study["records"][0]["drafts"]["accepted"].is_null());
    }
}
