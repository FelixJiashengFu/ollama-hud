//! A transient comparison is a view, never a new run or a candidate for import.
use super::{analysis, config::MAX_ROWS, now, store::Store};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub fn combine(db: &Store, ids: &[String]) -> Result<Value> {
    ensure!(
        (2..=6).contains(&ids.len()) && ids.iter().collect::<HashSet<_>>().len() == ids.len(),
        "Choose 2 to 6 distinct experiments"
    );
    let mut all = Vec::new();
    let mut seen = HashSet::new();
    let mut pair_owners = BTreeMap::new();
    let mut models = BTreeMap::new();
    let mut contexts = BTreeSet::new();
    let mut tasks = BTreeMap::new();
    let mut names = Vec::new();
    let mut result = json!({"id":"comparison","name":"Ollama HUD","schema_version":1,"mode":"compare","source_ids":ids,
        "created_at":now(),"status":"completed","data_quality":"comparison","config":{"mode":"compare","source_ids":ids}});
    let mut bytes = 0u64;
    for (i, id) in ids.iter().enumerate() {
        bytes += db.dir(id)?.join("batches.jsonl").metadata()?.len();
        ensure!(
            bytes <= 48 * 1024 * 1024,
            "Select smaller experiments (48 MiB total journal limit)"
        );
        let mut v = db.load_raw(id)?;
        ensure!(
            analysis::finished(&v),
            "Combine only completed experiments with all scheduled requests recorded"
        );
        ensure!(
            v["hardware"]["fingerprint"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "Missing hardware identity"
        );
        for k in ["ollama_version", "backend_version", "hud_version"] {
            if i == 0 {
                result[k] = v[k].clone();
            } else {
                ensure!(
                    result[k] == v[k],
                    "Different software versions. Use Regression for a version change"
                );
            }
        }
        if i == 0 {
            result["hardware"] = v["hardware"].clone();
        } else {
            for k in ["fingerprint", "os", "driver", "gpu", "cpu", "ram_mib"] {
                ensure!(
                    result["hardware"][k] == v["hardware"][k],
                    "Hardware or driver mismatch"
                );
            }
        }
        names.push(v["name"].clone());
        for model in v["model_info"]
            .as_array()
            .context("Missing model metadata")?
        {
            let name = model["name"]
                .as_str()
                .context("Missing model name")?
                .to_string();
            let prior = models.entry(name).or_insert_with(|| model.clone());
            ensure!(
                prior["digest"] == model["digest"],
                "Same tag with different digests. Use Regression for a model change"
            );
        }
        for task in v["tasks"].as_array().context("Missing task metadata")? {
            let name = task["id"].as_str().context("Missing task ID")?.to_string();
            let prior = tasks.entry(name).or_insert_with(|| task.clone());
            ensure!(
                prior["prompt"] == task["prompt"],
                "Task templates do not match"
            );
        }
        let source_mode = v["mode"].clone();
        let rows = v["records"].as_array_mut().context("No records")?;
        ensure!(
            !rows.is_empty() && rows.len() + all.len() <= MAX_ROWS,
            "Choose non-empty studies with at most 4096 rows in total"
        );
        for mut row in rows.drain(..) {
            ensure!(
                seen.insert(
                    row["id"]
                        .as_str()
                        .context("Missing request identity")?
                        .to_owned()
                ),
                "Duplicate requests across studies, including reimports"
            );
            if let Some(pair) = row["pair"].as_str() {
                ensure!(
                    *pair_owners.entry(pair.to_owned()).or_insert(i) == i,
                    "A pair cannot span studies"
                );
            }
            if let Some(n) = row["ctx"].as_u64() {
                contexts.insert(n);
            }
            row["experiment_id"] = json!(id);
            row["source_mode"] = source_mode.clone();
            all.push(row);
        }
    }
    all.sort_by_key(|r| r["started_ms"].as_i64().unwrap_or_default());
    result["models"] = json!(models.keys().collect::<Vec<_>>());
    result["config"]["models"] = result["models"].clone();
    result["config"]["workloads"] = json!(tasks.keys().collect::<Vec<_>>());
    result["config"]["contexts"] = json!(contexts);
    result["model_info"] = Value::Array(models.into_values().collect());
    result["tasks"] = Value::Array(tasks.into_values().collect());
    result["progress"] = json!({"done":all.len(),"total":all.len(),"stage":"completed"});
    result["source_names"] = Value::Array(names);
    result["records"] = Value::Array(all);
    result["summary"] = analysis::summarize(&result);
    Ok(result)
}
