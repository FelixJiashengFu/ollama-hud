//! Cost-aware decisions for repeated, homogeneous A/B workloads. This path
//! consumes the raw schedule, never a client-supplied summary or executable.
//! See docs/batch-planner.md for assumptions, equations and upstream sources.
use super::stats::{median, positive, reading};
use super::{finished, header, lang, pairing, text};
use crate::lab::{Config, evidence, runtime, store, tasks};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Start {
    Off,
    Cold,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub requests: u32,
    pub start: Start,
    pub ttft_ms: Option<f64>,
    pub wall_ms: Option<f64>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            requests: 100,
            start: Start::Off,
            ttft_ms: None,
            wall_ms: None,
        }
    }
}
impl Options {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=1_000_000).contains(&self.requests),
            "Expected 1 to 1000000 requests per batch"
        );
        for limit in [self.ttft_ms, self.wall_ms].into_iter().flatten() {
            ensure!(
                limit > 0. && limit <= 86_400_000.,
                "Expected a positive latency target of at most 86400000 ms"
            );
        }
        Ok(())
    }

    // A known failure wins over another missing measurement. No positive
    // credit for open-ended text or a truncated prefix that merely agrees.
    fn passes(&self, r: &Value) -> Option<bool> {
        if r["status"] != "ok"
            || r["quality"]["passed"] == false
            || r["quality"]["constraints_met"] == false
        {
            return Some(false);
        }
        let mut known =
            r["quality"]["passed"] == true && r["verified"] == true && r["limit_reached"] == false;
        for (key, target) in [("ttft_ms", self.ttft_ms), ("wall_ms", self.wall_ms)] {
            if let Some(ms) = target {
                match reading(&r[key]) {
                    None => known = false,
                    Some(t) if t > ms => return Some(false),
                    _ => {}
                }
            }
        }
        known.then_some(true)
    }
}

#[derive(Default, Serialize)]
struct Arm {
    passed: usize,
    unknown: usize,
    total: usize,
    load_ms: Option<f64>,
    ready_ms: Option<f64>,
    #[serde(skip)]
    setup: Vec<f64>,
}

// A native preload is part of startup. Ollama reports load_duration inside
// its first warmup. Adding either a second time overstates preparation cost.
fn setup_ms(row: &Value) -> Option<f64> {
    let warmups = row["observed"]["warmups"].as_array()?;
    if warmups.len() as u64 != row["params"]["warmups"].as_u64()? {
        return None;
    }
    let setup = warmups
        .iter()
        .try_fold(positive(&row["startup_ms"])?, |sum, w| {
            Some(sum + positive(&w["wall_ms"])?)
        })?;
    (setup <= 86_400_000.).then_some(setup)
}

impl Arm {
    fn measure(rows: &[&Value], arm: &str, opts: &Options) -> Self {
        let mut counts = Self::default();
        let mut loads = vec![];
        let mut seen = BTreeSet::new();
        for &r in rows.iter().filter(|r| r["arm"] == arm) {
            counts.total += 1;
            match opts.passes(r) {
                Some(true) => counts.passed += 1,
                None => counts.unknown += 1,
                _ => {}
            }
            // A load can appear on many different tasks. Within one serial
            // task, each round must have its own distinct load cycle.
            if let Some(id) = text(r, "load_id")
                && seen.insert(id)
                && let Some(t) = positive(&r["load_ms"]).filter(|&t| t <= 86_400_000.)
            {
                loads.push(t);
                if let Some(ready) = setup_ms(r) {
                    counts.setup.push(ready);
                }
            }
        }
        if loads.len() == counts.total {
            counts.load_ms = median(loads.into_iter());
        }
        if counts.setup.len() == counts.total {
            counts.ready_ms = median(counts.setup.iter().copied());
        }
        counts
    }

    fn all_pass(&self) -> bool {
        self.total > 0 && self.passed == self.total
    }
}

/// First integer batch with a strictly positive gain. A one-off cold-start
/// advantage with nonpositive marginal gain has no sustained crossover.
fn crossover(cost: f64, delta: f64) -> Option<u64> {
    if delta <= 0. {
        return None;
    }
    let n = (cost.max(0.) / delta).floor() + 1.;
    (n <= 9_007_199_254_740_991.).then_some(n as u64)
}

#[derive(Default, Serialize)]
struct Estimate {
    saving_per_request_ms: Option<f64>,
    extra_load_ms: Option<f64>,
    net_saved_ms: Option<f64>,
    break_even_requests: Option<u64>,
    conservative_requests: Option<u64>,
}

impl Estimate {
    fn new(off: &Arm, on: &Arm, savings: &[f64], opts: &Options) -> Option<Self> {
        let delta = median(savings.iter().copied())?;
        let worst = savings.iter().copied().reduce(f64::min)?;
        let mut extra = on.ready_ms?;
        let mut high = on.setup.iter().copied().reduce(f64::max)?;
        if opts.start == Start::Cold {
            extra -= off.ready_ms?;
            high -= off.setup.iter().copied().reduce(f64::min)?;
        }
        Some(Self {
            saving_per_request_ms: Some(delta),
            extra_load_ms: Some(extra),
            net_saved_ms: Some(f64::from(opts.requests) * delta - extra),
            break_even_requests: crossover(extra, delta),
            conservative_requests: crossover(high, worst),
        })
    }
}

struct Group<'a> {
    config: &'a Config,
    model: &'a Value,
    task: &'a Value,
    ctx: u32,
    rows: Vec<&'a Value>,
    pairs: Vec<&'a Value>,
}

impl Group<'_> {
    // Match the actual scheduler, including rounds and arm order. A duplicate
    // pair under a new ID must never compensate for a missing trial.
    fn intact(&self) -> bool {
        let c = self.config;
        if c.parallel != 1 || self.rows.len() != 2 * c.repeats || self.pairs.len() != c.repeats {
            return false;
        }
        let mut seen = BTreeSet::new();
        let mut cycles = BTreeSet::new();
        let mut observed_profile = None;
        for &r in &self.rows {
            let Some(round) = r["round"]
                .as_u64()
                .filter(|n| (1..=c.repeats as u64).contains(n))
            else {
                return false;
            };
            let on = r["arm"] == "on";
            let expected = &runtime::rows(
                c,
                self.model,
                self.task,
                self.ctx,
                round as usize,
                on,
                "plan",
            )[0];
            if !seen.insert((round, on))
                || header(r) != header(expected)
                || ["arm", "lane", "order", "params"]
                    .iter()
                    .any(|k| r[*k] != expected[*k])
            {
                return false;
            }
            if let Some(id) = text(r, "load_id")
                && !cycles.insert(id)
            {
                return false;
            }
            // A restart, different runtime build, or different offload/cache
            // regime is a new population, even when both arms agree locally.
            let obs = &r["observed"];
            let slots =
                json!([{"n_ctx":obs["slot_context"],"speculative":obs["slot_speculative"]}]);
            if obs["slots"] != 1
                || !evidence::verify(c, on, self.ctx, obs, &slots).is_empty()
                || !r["prompt_tokens"]
                    .as_u64()
                    .zip(r["cached_tokens"].as_u64())
                    .is_some_and(|(p, k)| p > 0 && k <= p && p <= u64::from(self.ctx))
                || r["ttft_ms"]
                    .as_f64()
                    .is_some_and(|t| t < 0. || t > r["wall_ms"].as_f64().unwrap_or_default())
            {
                return false;
            }
            let key = [
                &r["segment_id"],
                &r["offloaded_layers"],
                &r["total_layers"],
                &r["cache_action"],
                &r["thinking_policy"],
                &r["prompt_tokens"],
                &obs["build"],
                &obs["n_threads"],
                &obs["n_batch"],
                &obs["n_ubatch"],
                &obs["kv_types"],
                &obs["flash"],
                &obs["load_mode"],
            ];
            if observed_profile
                .replace(key)
                .is_some_and(|last| last != key)
            {
                return false;
            }
        }
        true
    }

    fn retest(&self) -> Option<Config> {
        let mut c = self.config.clone();
        let workload = text(self.task, "id")?;
        c.models = vec![text(self.model, "name")?.into()];
        c.workloads = vec![workload.into()];
        c.contexts = vec![self.ctx];
        c.name = format!("A/B · {workload} · {} · {}", c.models[0], self.ctx);
        c.notes.clear();
        c.description.clear();
        c.save_outputs = false;
        c.parallel = 1;
        c.cache = "cold".into();
        c.repeats = c.repeats.max(6).next_multiple_of(2);
        c.warmups = c.warmups.max(2);
        if self.rows.iter().any(|r| r["limit_reached"] == true) {
            let next = (2 * c.max_tokens).min(1024).min(self.ctx - 1);
            if next == c.max_tokens {
                return None;
            }
            c.max_tokens = next;
        }
        c.validate().ok()?;
        Some(c)
    }

    fn evaluate(&self, opts: &Options) -> Value {
        let off = Arm::measure(&self.rows, "off", opts);
        let on = Arm::measure(&self.rows, "on", opts);
        let mut estimate = Estimate::default();
        let (decision, reason) = self.choose(opts, &off, &on, &mut estimate);
        let cached = self.rows.iter().filter_map(|r| r["cached_tokens"].as_u64());
        let mut out = json!({
            "model":self.model["name"],"digest":self.model["digest"],"ctx":self.ctx,
            "workload":self.task["id"],"n":self.pairs.len(),"decision":decision,"reason":reason,
            "cached_tokens_min":cached.clone().min(),"cached_tokens_max":cached.max(),
            "off":off,"on":on,"retest_config":self.retest()
        });
        if let (Some(dest), Value::Object(costs)) = (out.as_object_mut(), json!(estimate)) {
            dest.extend(costs);
        }
        out
    }

    fn choose(
        &self,
        opts: &Options,
        off: &Arm,
        on: &Arm,
        estimate: &mut Estimate,
    ) -> (&'static str, Value) {
        if self.config.parallel != 1 {
            return (
                "retest",
                lang(
                    "Repeat in serial. Shared lanes cannot predict a single batch.",
                    "并发通道共享资源，请串行复测。",
                ),
            );
        }
        if !self.intact() {
            return (
                "retest",
                lang(
                    "Check excluded pairs, load cycles, restarts and schedule identity.",
                    "请检查被排除的配对、加载周期、实验中断及配置是否一致。",
                ),
            );
        }
        let comparison = pairing::comparison(&self.pairs, true, 0);
        if comparison["recommendation"] == "insufficient_evidence" {
            return ("retest", comparison["evidence"].clone());
        }
        if comparison["quality_basis"] != "task_checks"
            || self
                .rows
                .iter()
                .any(|r| r["quality"]["passed"] != true || r["limit_reached"] != false)
        {
            return (
                "retest",
                lang(
                    "Require complete, uncapped answers with task-specific checks in both arms.",
                    "两组均需通过任务专用校验，且回答未达到输出上限。",
                ),
            );
        }
        if self.rows.iter().any(|r| r["memory_pressure"] == "critical") {
            return (
                "retest",
                lang(
                    "Critical memory pressure. Retest after recovery.",
                    "内存压力过高，请待恢复后复测。",
                ),
            );
        }
        if self.config.cache == "warm" {
            return (
                "retest",
                lang(
                    "This run paid separate prompt-priming costs. Retest without priming.",
                    "该组另有提示词预填成本，请关闭预填后复测。",
                ),
            );
        }
        let savings: Vec<_> = self
            .pairs
            .iter()
            .filter_map(|p| p["saved_ms"].as_f64())
            .collect();
        let Some(costs) = Estimate::new(off, on, &savings, opts) else {
            return (
                "retest",
                lang(
                    "Missing startup, preload or warmup timing. Repeat the full run.",
                    "缺少启动、加载或预热计时，无法估算切换成本。",
                ),
            );
        };
        *estimate = costs;
        if off.unknown + on.unknown > 0 {
            return (
                "retest",
                lang(
                    "Missing latency measurements for the selected limits.",
                    "部分时延读数缺失，无法判断是否达标。",
                ),
            );
        }
        if !on.all_pass() && !off.all_pass() {
            return (
                "retest",
                lang(
                    "Neither arm met every requested limit.",
                    "两组都未能逐条满足所有时限。",
                ),
            );
        }
        if !on.all_pass() {
            return (
                "off",
                lang(
                    "Only OFF met every requested limit.",
                    "仅关闭草稿时逐条达标。",
                ),
            );
        }
        if comparison["recommendation"] != "recommended" {
            return if off.all_pass() {
                ("off", comparison["evidence"].clone())
            } else {
                (
                    "retest",
                    lang(
                        "OFF missed the target and ON lacks a confirmed benefit.",
                        "关闭时未达标，开启的收益也未得到确认。",
                    ),
                )
            };
        }
        if estimate.net_saved_ms.is_none_or(|net| net <= 0.) {
            return if off.all_pass() {
                (
                    "off",
                    lang(
                        "Setup costs at least as much as this batch saves.",
                        "这批请求省下的时间不足以抵消启动和预热成本。",
                    ),
                )
            } else {
                (
                    "retest",
                    lang(
                        "Only ON met the warm limits, but setup consumes the batch gain.",
                        "仅开启时满足预热后的时限，但准备成本会抵消整批收益。",
                    ),
                )
            };
        }
        if estimate
            .conservative_requests
            .is_none_or(|n| n > u64::from(opts.requests))
        {
            return (
                "retest",
                lang(
                    "Median savings are positive but disappear in the worst observed case.",
                    "中位估计有收益，但按最差观测估算无法回本。",
                ),
            );
        }
        (
            "on",
            lang(
                "ON passes the checks and saves time even with the worst observed costs.",
                "开启后逐条达标，按最差观测估算仍可节省时间。",
            ),
        )
    }
}

pub fn plan(study: &Value, opts: &Options) -> Result<Value> {
    opts.validate()?;
    let config: Config = serde_json::from_value(study["config"].clone())?;
    config.validate()?;
    let rows = store::validate_import(study, &config)?;
    ensure!(
        config.mode == "ab"
            && study["mode"] == "ab"
            && finished(study)
            && rows.len() == config.request_count(),
        "Select a completed A/B study with all scheduled rows"
    );
    let hardware = text(&study["hardware"], "fingerprint").context("Missing hardware identity")?;
    let models = study["model_info"]
        .as_array()
        .context("Missing model metadata")?;
    let tasks = tasks::select(&config.workloads);
    let (pairs, excluded) = pairing::matched(rows);
    let mut groups = BTreeMap::new();
    for tag in &config.models {
        let mut found = models.iter().filter(|m| m["name"] == *tag);
        let model = found.next().context("Missing model identity")?;
        ensure!(
            found.next().is_none() && text(model, "digest").is_some(),
            "Ambiguous model identity"
        );
        for &ctx in &config.contexts {
            for task in &tasks {
                let id = text(task, "id").context("Missing task")?;
                groups.insert(
                    (tag.as_str(), u64::from(ctx), id),
                    Group {
                        config: &config,
                        model,
                        task,
                        ctx,
                        rows: vec![],
                        pairs: vec![],
                    },
                );
            }
        }
    }
    for r in rows {
        let key = identity(r).context("Missing task identity")?;
        groups
            .get_mut(&key)
            .context("Request outside the configured schedule")?
            .rows
            .push(r);
    }
    for p in &pairs {
        let key = identity(p).context("Missing pair identity")?;
        groups
            .get_mut(&key)
            .context("Pair outside the configured schedule")?
            .pairs
            .push(p);
    }
    let results: Vec<_> = groups.values().map(|g| g.evaluate(opts)).collect();
    Ok(
        json!({"schema_version":1,"study_id":study["id"],"hardware_fingerprint":hardware,
       "backend":config.backend,"ollama_version":study["ollama_version"],"backend_version":study["backend_version"],
       "options":opts,"excluded_pairs":excluded.len(),"groups":results}),
    )
}

fn identity(r: &Value) -> Option<(&str, u64, &str)> {
    Some((text(r, "model")?, r["ctx"].as_u64()?, text(r, "workload")?))
}
