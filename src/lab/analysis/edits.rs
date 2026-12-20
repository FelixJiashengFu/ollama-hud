//! A change of direction between two measured edit fractions is distinct
//! from the acceptance-rate interval estimated within one fixed prompt.
use super::{config, records, text};
use crate::lab::{fingerprint, tasks};
use serde_json::{Value, json};

const PCTS: [u64; 8] = [0, 5, 10, 20, 40, 60, 80, 100];

fn direction(g: &Value) -> i8 {
    match (text(g, "conclusion"), text(g, "recommendation")) {
        (Some("beneficial"), Some("recommended"))
            if g["speedup"]["ci95"][0].as_f64().is_some_and(|x| x > 1.) =>
        {
            1
        }
        (Some("slower"), Some("not_recommended"))
            if g["speedup"]["ci95"][1].as_f64().is_some_and(|x| x < 1.) =>
        {
            -1
        }
        _ => 0,
    }
}

/// A descriptive bracket, with no interpolation. Require the complete
/// single-model sweep and strictly correct, same-size outputs in both arms.
/// Do not bridge over a missing or inconclusive *endpoint*.
pub(super) fn transition(study: &Value, groups: &[Value]) -> Option<Value> {
    if study["config"]["mode"] != "ab"
        || groups.len() != PCTS.len()
        || !groups
            .iter()
            .all(|g| text(g, "workload").is_some_and(|s| s.starts_with("plain_")))
    {
        return None;
    }
    let repeats = study["config"]["repeats"].as_u64()?;
    let rows = records(study);
    if !(6..=30).contains(&repeats) || rows.len() != PCTS.len() * repeats as usize * 2 {
        return None;
    }
    let first = rows.first()?;
    let settings = config(first);
    let same = [
        "/segment_id",
        "/digest",
        "/template",
        "/model",
        "/ctx",
        "/sampling_observed",
        "/observed/slot_context",
        "/observed/n_threads",
        "/observed/build",
        "/observed/kv_types",
        "/observed/flash",
        "/offloaded_layers",
        "/cached_tokens",
        "/decoded",
    ];
    if !rows.iter().all(|r| {
        r["parallel"] == 1
            && r["quality"]["exact"] == true
            && r["quality"]["passed"] == true
            && r["limit_reached"] == false
            && config(r) == settings
            && same.iter().all(|key| {
                r.pointer(key)
                    .is_some_and(|v| !v.is_null() && Some(v) == first.pointer(key))
            })
    }) {
        return None;
    }
    let fixtures = tasks::catalog();
    let mut ordered = Vec::new();
    for pct in PCTS {
        let id = format!("plain_{pct}");
        let task = fixtures.iter().find(|t| t["id"] == id)?;
        let prompt = fingerprint(text(task, "prompt")?.as_bytes());
        let expected = fingerprint(text(task, "expected")?.as_bytes());
        let g = groups.iter().find(|g| g["workload"] == id)?;
        if g["n"] != repeats
            || g["edit_pct"] != pct
            || g["excluded_n"] != 0
            || g["quality_basis"] != "task_checks"
            || g["order_conflict"] != false
            || !g["proposed"].is_number()
            || rows
                .iter()
                .filter(|r| r["workload"] == id)
                .any(|r| r["prompt_hash"] != prompt || r["output_hash"] != expected)
        {
            return None;
        }
        ordered.push(g);
    }
    let signs = ordered.iter().map(|g| direction(g)).collect::<Vec<_>>();
    let left = signs.iter().rposition(|&v| v == 1)?;
    let right = signs.iter().position(|&v| v == -1)?;
    if right != left + 1 {
        return None;
    }
    let endpoints = [ordered[left], ordered[right]];
    let mut counts = rows
        .iter()
        .filter(|r| endpoints.iter().any(|g| r["workload"] == g["workload"]));
    let tokens = counts.next()?["prompt_tokens"].as_u64()?;
    if counts.any(|r| r["prompt_tokens"] != tokens) {
        return None;
    }
    Some(
        json!({"basis":"adjacent_validated_edit_fractions","model":first["model"],
        "ctx":first["ctx"],"input_tokens":tokens,"output_tokens":first["decoded"],
        "edit_pct":[PCTS[left],PCTS[right]],"pairs_per_endpoint":repeats,
        "observations":endpoints.map(|g|json!({"workload":g["workload"],"edit_pct":g["edit_pct"],
            "speedup":g["speedup"]["median"], "ci95":g["speedup"]["ci95"],
            "acceptance_pct":g["weighted_acceptance_pct"]}))}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sweep() -> (Value, Vec<Value>) {
        let mut data = Vec::new();
        let mut groups = Vec::new();
        for t in tasks::catalog()
            .iter()
            .filter(|t| t["id"].as_str().unwrap().starts_with("plain_"))
        {
            let fast = t["edit_pct"].as_u64().unwrap() < 80;
            let mut g = json!({"workload":t["id"],"n":6,"excluded_n":0,"edit_pct":t["edit_pct"],
                "quality_basis":"task_checks","order_conflict":false,"proposed":60,
                "conclusion":"beneficial","recommendation":"recommended","speedup":{"median":1.5,"ci95":[1.4,1.6]}});
            if !fast {
                g["conclusion"] = json!("slower");
                g["recommendation"] = json!("not_recommended");
                g["speedup"] = json!({"median":0.8,"ci95":[0.7,0.9]});
            }
            groups.push(g);
            for i in 0..12 {
                data.push(json!({"segment_id":"one","model":"example","digest":"digest",
                    "template":"template","ctx":2048,"prompt_tokens":180,"decoded":140,"parallel":1,
                    "workload":t["id"],"prompt_hash":fingerprint(text(t,"prompt").unwrap().as_bytes()),
                    "output_hash":fingerprint(text(t,"expected").unwrap().as_bytes()),
                    "params":{"cache":"cold","speculative":i%2==0},"sampling_observed":{"seed":42},
                    "observed":{"slot_context":2048,"n_threads":4,"build":"fixture","kv_types":"f16","flash":"off"},
                    "offloaded_layers":30,"cached_tokens":0,"quality":{"exact":true,"passed":true},"limit_reached":false}));
            }
        }
        (
            json!({"config":{"mode":"ab","repeats":6},"records":data}),
            groups,
        )
    }

    #[test]
    fn adjacent_points_do_not_create_a_universal_threshold() {
        let (e, g) = sweep();
        let crossing = transition(&e, &g).unwrap();
        assert_eq!(crossing["edit_pct"], json!([60, 80]));
        assert!(crossing.get("threshold").is_none());
        for k in [
            "digest",
            "output_hash",
            "cached_tokens",
            "segment_id",
            "decoded",
            "prompt_hash",
        ] {
            let mut changed = e.clone();
            changed["records"][1][k] = json!("different");
            assert!(transition(&changed, &g).is_none(), "{k}");
        }
        let mut changed = e.clone();
        changed["records"][72]["prompt_tokens"] = json!(181);
        assert!(transition(&changed, &g).is_none());
        for k in [
            "order_conflict",
            "quality_basis",
            "recommendation",
            "excluded_n",
            "n",
        ] {
            let mut bad = g.clone();
            bad[6][k] = Value::Null;
            assert!(transition(&e, &bad).is_none(), "{k}");
        }
        let mut reversed = g.clone();
        reversed[3]["conclusion"] = json!("slower");
        reversed[3]["recommendation"] = json!("not_recommended");
        reversed[3]["speedup"] = g[6]["speedup"].clone();
        assert!(transition(&e, &reversed).is_none());
    }
}
