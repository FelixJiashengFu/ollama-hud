//! Local search over measured profiles. A search winner is never itself a
//! recommendation. The scheduler runs fresh, paired validation batches first.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::Config;
use super::analysis::{
    segment,
    stats::{describe, divide, positive},
};
use score::{Issue, Profile, measure};

mod planner;
mod score;
pub use planner::candidates;

fn maximize(c: &Config) -> bool {
    matches!(c.objective.as_str(), "throughput" | "energy" | "balanced")
}

fn search(c: &Config, records: &[Value]) -> Vec<Profile> {
    let excluded = BTreeSet::new();
    let base = measure(c, records, 0, "search", &excluded);
    let mut trials = vec![base];
    for index in 1..c.max_trials.min(24) {
        let mut p = measure(c, records, index, "search", &excluded);
        p.guard(c, &trials[0]);
        trials.push(p);
    }
    trials
}

/// A holdout pair must have run within one uninterrupted worker session.
/// Exclude both arms of a broken pair, preserving the other complete rounds.
fn interrupted_rounds(records: &[Value], candidate: Option<usize>) -> BTreeSet<u64> {
    let mut segments = BTreeMap::<u64, &str>::new();
    let mut excluded = BTreeSet::new();
    let Some(trial) = candidate else {
        return excluded;
    };
    for row in records
        .iter()
        .filter(|r| r["phase"] == "validation" && (r["trial"] == 0 || r["trial"] == trial))
    {
        let Some(round) = row["round"].as_u64() else {
            continue;
        };
        let Some(id) = segment(row) else {
            excluded.insert(round);
            continue;
        };
        if segments
            .insert(round, id)
            .is_some_and(|previous| previous != id)
        {
            excluded.insert(round);
        }
    }
    excluded
}

fn select(c: &Config, profiles: &[Profile]) -> Option<usize> {
    let mut best = None;
    for p in profiles.iter().skip(1) {
        let Some(value) = p.usable(c) else { continue };
        let rank = if maximize(c) { value } else { -value };
        if best.is_none_or(|(_, v)| rank > v) {
            best = Some((p.index, rank));
        }
    }
    best.map(|(i, _)| i)
}

pub fn finalist(c: &Config, records: &[Value]) -> Option<usize> {
    select(c, &search(c, records))
}

fn config_params(c: &Config) -> Value {
    c.contexts
        .first()
        .map_or(Value::Null, |&ctx| c.params(ctx, c.speculative))
}

fn present(c: &Config, profile: &Profile, phase: &str, variants: &[Config]) -> Value {
    json!({"trial":profile.index,"phase":phase,"n":profile.n,"valid":profile.usable(c).is_some(),
        "score":profile.metrics.objective(&c.objective),
        "reason":profile.issue.map(Issue::label),"metrics":profile.metrics.export(),
        "params":variants.get(profile.index).map(config_params),"energy_source":profile.sensor})
}

// The execution-parameter projection does not carry the task, sampler or
// privacy and safety options. Verify them independently before exporting.
fn same_protocol(c: &Config, trial: &Config) -> bool {
    c.mode == "tune"
        && trial.mode == c.mode
        && trial.models == c.models
        && trial.workloads == c.workloads
        && trial.backend == c.backend
        && trial.objective == c.objective
        && trial.max_tokens == c.max_tokens
        && trial.seed == c.seed
        && trial.temperature == c.temperature
        && trial.warmups == c.warmups
        && trial.repeats == c.repeats
        && trial.trace == c.trace
        && trial.save_outputs == c.save_outputs
        && trial.memory_limit_mib == c.memory_limit_mib
        && trial.keep_alive_s == c.keep_alive_s
        && trial.budget_s == c.budget_s
}

fn matches_profile(row: &Value, trial: &Config) -> bool {
    let ([model], [workload], [ctx]) = (
        trial.models.as_slice(),
        trial.workloads.as_slice(),
        trial.contexts.as_slice(),
    ) else {
        return false;
    };
    let (arm, implementation) = if trial.speculative {
        ("on", "ngram-simple")
    } else {
        ("off", "none")
    };
    row["model"] == model.as_str()
        && row["workload"] == workload.as_str()
        && row["ctx"] == *ctx
        && row["parallel"] == trial.parallel
        && row["max_tokens"] == trial.max_tokens
        && row["temperature"].as_f64() == Some(trial.temperature)
        && row["seed"] == trial.seed
        && row["arm"] == arm
        && row["implementation"] == implementation
        && config_params(trial) == row["params"]
}

fn independent(
    c: &Config,
    records: &[Value],
    variants: &[Config],
    candidate: Option<usize>,
) -> bool {
    let Some(best) = candidate else {
        return false;
    };
    let (Some(base), Some(alternative)) = (variants.first(), variants.get(best)) else {
        return false;
    };
    if !same_protocol(c, base)
        || !same_protocol(c, alternative)
        || config_params(base) != config_params(c)
        || config_params(alternative) == config_params(base)
    {
        return false;
    }
    let mut requests = BTreeSet::new();
    let mut batches = BTreeMap::new();
    let mut lanes = BTreeSet::new();
    let mut loads = BTreeMap::new();
    let mut last_end = i64::MIN;
    let mut holdout = BTreeMap::new();
    for row in records {
        if row["trial"] != 0 && row["trial"] != best {
            // A later successful trial could have informed the choice. A
            // failed unrelated profile should not block the other trials.
            if row["phase"] != "search" {
                return false;
            }
            if row["status"] == "ok" {
                let Some(start) = row["started_ms"].as_i64() else {
                    return false;
                };
                let Some(ms) = positive(&row["wall_ms"]) else {
                    return false;
                };
                last_end = last_end.max(start.saturating_add(ms.ceil() as i64));
            }
            continue;
        }
        let challenger = row["trial"] == best;
        let trial = if challenger { alternative } else { base };
        if !matches_profile(row, trial) || !requests.insert(row["id"].as_str()) {
            return false;
        }
        let (Some(batch), Some(load), Some(lane), Some(round)) = (
            row["batch_id"].as_str(),
            row["load_id"].as_str().filter(|s| !s.is_empty()),
            row["lane"].as_u64(),
            row["round"].as_u64(),
        ) else {
            return false;
        };
        let owner = (&row["phase"], challenger, round, load);
        if lane >= trial.parallel as u64
            || !lanes.insert((batch, lane))
            || batches.insert(batch, owner).is_some_and(|p| p != owner)
            || loads.insert(load, batch).is_some_and(|b| b != batch)
        {
            return false;
        }
        let (Some(start), Some(ms)) = (row["started_ms"].as_i64(), positive(&row["wall_ms"]))
        else {
            return false;
        };
        let end = start.saturating_add(ms.ceil() as i64);
        if row["phase"] == "search" {
            last_end = last_end.max(end);
        } else if row["phase"] == "validation" {
            // Match the scheduler's alternating order. Lanes can overlap
            // inside one batch, but a holdout cannot precede the search.
            let second = challenger != round.is_multiple_of(2);
            let span = holdout.entry((round, second)).or_insert((start, end));
            span.0 = span.0.min(start);
            span.1 = span.1.max(end);
        } else {
            return false;
        }
    }
    for (start, end) in holdout.into_values() {
        if start < last_end {
            return false;
        }
        last_end = end;
    }
    true
}

/// Ratios are oriented so that greater than one is always preferable.
/// For latency/memory, the ratio is baseline divided by candidate.
fn gains(c: &Config, a: &Profile, b: &Profile) -> Option<Vec<f64>> {
    a.usable(c)?;
    b.usable(c)?;
    if !a.rounds.keys().eq(b.rounds.keys()) {
        return None;
    }
    a.rounds
        .iter()
        .map(|(round, x)| {
            let v = x.objective(&c.objective)?;
            let w = b.rounds.get(round)?.objective(&c.objective)?;
            if maximize(c) {
                divide(w, v)
            } else {
                divide(v, w)
            }
        })
        .collect()
}

pub fn report(c: &Config, variants: &[Config], records: &[Value]) -> Value {
    let mut profiles = search(c, records);
    profiles.truncate(variants.len());
    let candidate = select(c, &profiles);
    let mut entries: Vec<_> = profiles
        .iter()
        .map(|p| present(c, p, "search", variants))
        .collect();
    let excluded = interrupted_rounds(records, candidate);
    let reference = measure(c, records, 0, "validation", &excluded);
    let validation = candidate.map(|i| {
        let mut p = measure(c, records, i, "validation", &excluded);
        p.guard(c, &reference);
        p
    });
    if let Some(p) = &validation {
        entries.push(present(c, &reference, "validation", variants));
        entries.push(present(c, p, "validation", variants));
    }
    let reference_score = reference.usable(c);
    let candidate_score = validation.as_ref().and_then(|p| p.usable(c));
    let ratios = validation
        .as_ref()
        .and_then(|challenger| gains(c, &reference, challenger))
        .unwrap_or_default();
    let improving = ratios.iter().filter(|&&r| r > 1.0).count();
    let ratio_stats = describe(ratios.iter().copied(), true);
    let lower = positive(&ratio_stats["ci95"][0]).or_else(|| positive(&ratio_stats["min"]));
    let reason = if records.is_empty() {
        Issue::Pending
    } else if validation.is_none() {
        Issue::Baseline
    } else if !excluded.is_empty() {
        Issue::Interrupted
    } else if ratios.len() < c.repeats.max(3) {
        Issue::Unconfirmed
    } else if !independent(c, records, variants, candidate) {
        Issue::Incomplete
    } else if c.objective == "energy" && profiles[0].sensor != reference.sensor {
        Issue::Sensor
    } else if positive(&ratio_stats["median"]).is_some_and(|r| r > 1.03)
        && lower.is_some_and(|v| v > 1.)
        && improving * 5 >= ratios.len() * 4
        && reference_score
            .zip(candidate_score)
            .is_some_and(|(a, b)| if maximize(c) { b > a } else { a > b })
    {
        Issue::Verified
    } else {
        Issue::NoGain
    };
    let verified = reason == Issue::Verified;
    let recommended = candidate
        .filter(|_| verified)
        .and_then(|i| variants.get(i))
        .map(|v| Config {
            mode: "compare".into(),
            name: c.name.clone(),
            description: c.description.clone(),
            notes: c.notes.clone(),
            repeats: c.repeats.max(3),
            ..v.clone()
        });
    let unit = match c.objective.as_str() {
        "latency" | "ttft" => "ms",
        "memory" => "MiB",
        "energy" => "tok/J",
        _ => "tok/s",
    };
    let reason = if recommended.as_ref().is_some_and(|r| r.cache == "warm") {
        Issue::Primed
    } else {
        reason
    };
    json!({"objective":c.objective,"unit":unit,"maximize":maximize(c),"candidates":entries,
        "challenger":candidate,"recommended":recommended,"verified":verified,
        "default_score":reference_score,"challenger_score":candidate_score,
        "best_score":if verified{candidate_score}else{reference_score},
        "validation_pairs":ratios.len(),"improved_pairs":improving,"interrupted_rounds":excluded,
        "validation_ratios":ratios,"validation_stats":ratio_stats,"reason":reason.label(),
        "command":verified.then_some("ollama-hud lab --config recommended.json")})
}

#[cfg(test)]
mod tests;
