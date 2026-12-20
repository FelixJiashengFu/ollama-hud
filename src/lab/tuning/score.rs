//! The unit of evidence is a complete independent batch, not a lane or
//! token. Null readings are never zero-cost scores.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

use super::Config;
use crate::lab::analysis::lang;
use crate::lab::analysis::stats::{context_matches, divide, median, positive, reading};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Issue {
    Pending,
    Incomplete,
    Interrupted,
    Request,
    Unverified,
    Cache,
    Identity,
    Quality,
    NoDraft,
    Pressure,
    Missing,
    Sensor,
    Balanced,
    Baseline,
    Unconfirmed,
    NoGain,
    Verified,
    Primed,
}

impl Issue {
    pub(super) fn label(self) -> Value {
        let (en, zh) = match self {
            Self::Pending => ("Waiting for measurements.", "等待实测。"),
            Self::Incomplete => (
                "Batch identity, configuration or independent validation order could not be confirmed.",
                "无法确认批次身份、参数一致性或独立复测顺序。",
            ),
            Self::Interrupted => (
                "Validation crossed a pause or restart. Those rounds were excluded from both arms. Repeat the holdout.",
                "复测中有配对跨越暂停或重启，相关轮次已从两组中排除。请重新复测。",
            ),
            Self::Request => ("A request failed or was cancelled.", "存在请求失败或取消。"),
            Self::Unverified => (
                "An effective setting was unverified or context shifted.",
                "参数未能验证或上下文发生位移。",
            ),
            Self::Cache => (
                "Measured prefix reuse changed unexpectedly or the new cache setting did not change reuse.",
                "实测前缀复用意外变化，或所选缓存设置未能改变复用量。",
            ),
            Self::Identity => (
                "The workload, prompt, model or sampling controls changed.",
                "工作负载、提示词、模型或采样条件变化。",
            ),
            Self::Quality => (
                "An output check failed or equivalence could not be established.",
                "输出未通过校验或无法确认等价。",
            ),
            Self::NoDraft => (
                "The proposed speculation change lacks attributable counts or any accepted tokens in this phase.",
                "此阶段缺少可归属的草稿计数，或没有采纳词元，无法支持调整投机解码。",
            ),
            Self::Pressure => (
                "Resource headroom or the configured memory limit was exceeded.",
                "资源余量不足或超出内存限制。",
            ),
            Self::Missing => (
                "Missing required measurements for this objective.",
                "缺少该目标必需的读数。",
            ),
            Self::Sensor => (
                "Energy requires one consistent sensor scope and serial requests.",
                "能效比较需要串行请求和相同传感器范围。",
            ),
            Self::Balanced => (
                "Median TTFT, latency or peak runner RSS rose more than 5%.",
                "首词元延迟、请求耗时或运行器峰值工作集的中位数增加超过 5%。",
            ),
            Self::Baseline => (
                "No valid reference or no comparable challenger.",
                "缺少有效基准或可比较的候选配置。",
            ),
            Self::Unconfirmed => (
                "Independent validation has not completed.",
                "独立复测尚未完成。",
            ),
            Self::NoGain => (
                "No confirmed gain. Retain the original settings.",
                "未证实收益，保留原有设置。",
            ),
            Self::Verified => (
                "Independent retest favors the candidate on this workload.",
                "独立复测支持该候选配置，仅限本工作负载。",
            ),
            Self::Primed => (
                "Retest confirms a gain for a repeated, already primed prompt. Timing excludes the separate priming request.",
                "复测仅确认已预填充的重复提示词获益。计时不包括独立的缓存预填充请求。",
            ),
        };
        lang(en, zh)
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Metrics {
    throughput: Option<f64>,
    latency: Option<f64>,
    ttft: Option<f64>,
    memory: Option<f64>,
    energy: Option<f64>,
    cache_prepare: Option<f64>,
}

impl Metrics {
    pub(super) fn export(self) -> Value {
        json!({"batch_tps":self.throughput,"wall_ms":self.latency,"ttft_ms":self.ttft,
               "peak_memory_mib":self.memory,"tokens_per_joule":self.energy,"cache_prepare_ms":self.cache_prepare})
    }

    pub(super) fn objective(self, name: &str) -> Option<f64> {
        match name {
            "throughput" => self.throughput,
            "balanced"
                if self.latency.is_some() && self.ttft.is_some() && self.memory.is_some() =>
            {
                self.throughput
            }
            "latency" => self.latency,
            "ttft" => self.ttft,
            "memory" => self.memory,
            "energy" => self.energy,
            _ => None,
        }
    }

    fn aggregate(rounds: &BTreeMap<u64, Self>) -> Self {
        let mid = |metric: fn(&Self) -> Option<f64>| {
            let complete = rounds.values().map(metric).collect::<Option<Vec<_>>>()?;
            median(complete.into_iter())
        };
        Self {
            throughput: mid(|m| m.throughput),
            latency: mid(|m| m.latency),
            ttft: mid(|m| m.ttft),
            memory: mid(|m| m.memory),
            energy: mid(|m| m.energy),
            cache_prepare: mid(|m| m.cache_prepare),
        }
    }

    fn balanced(self, base: Self) -> bool {
        [
            (self.latency, base.latency),
            (self.ttft, base.ttft),
            (self.memory, base.memory),
        ]
        .into_iter()
        .all(|(x, y)| x.zip(y).is_some_and(|(x, y)| x <= y * 1.05))
    }
}

#[derive(Default)]
pub(super) struct Profile {
    pub index: usize,
    pub n: usize,
    pub metrics: Metrics,
    pub rounds: BTreeMap<u64, Metrics>,
    pub sensor: Option<String>,
    pub issue: Option<Issue>,
}

impl Profile {
    pub(super) fn usable(&self, c: &Config) -> Option<f64> {
        self.issue
            .is_none()
            .then(|| self.metrics.objective(&c.objective))
            .flatten()
    }

    pub(super) fn guard(&mut self, c: &Config, base: &Self) {
        if self.issue.is_some() {
            return;
        }
        if base.usable(c).is_none() {
            self.issue = Some(Issue::Baseline);
        } else if c.objective == "balanced" && !self.metrics.balanced(base.metrics) {
            self.issue = Some(Issue::Balanced);
        } else if c.objective == "energy" && self.sensor != base.sensor {
            self.issue = Some(Issue::Sensor);
        }
    }
}

fn check_request(row: &Value, reference: &Value, c: &Config) -> Result<(), Issue> {
    if row["status"] != "ok" {
        return Err(Issue::Request);
    }
    if row["verified"] != true
        || !context_matches(row)
        || row["context_shifted"] == true
        || row["unverified_fields"]
            .as_array()
            .is_some_and(|f| !f.is_empty())
    {
        return Err(Issue::Unverified);
    }
    if row["ctx"] != reference["ctx"]
        && [row, reference]
            .iter()
            .any(|r| r["observed"]["slot_context"].as_u64().is_none())
    {
        return Err(Issue::Unverified);
    }
    if [
        "workload",
        "digest",
        "model",
        "prompt_hash",
        "seed",
        "temperature",
        "max_tokens",
    ]
    .iter()
    .any(|key| row[*key].is_null() || row[*key] != reference[*key])
        || row["template"] != reference["template"]
        || row["thinking_policy"] != reference["thinking_policy"]
        || row["sampling_observed"] != reference["sampling_observed"]
        || (row["prompt_tokens"].is_number()
            && reference["prompt_tokens"].is_number()
            && row["prompt_tokens"] != reference["prompt_tokens"])
    {
        return Err(Issue::Identity);
    }
    if row["thermal_pressure"] == true
        || reading(&row["min_available_mib"]).is_some_and(|m| m < 1024.)
        || (c.memory_limit_mib > 0
            && positive(&row["peak_memory_mib"]).is_none_or(|m| m > c.memory_limit_mib as f64))
    {
        return Err(Issue::Pressure);
    }
    let same_cache = row["params"]["cache"] == reference["params"]["cache"];
    let counts = row["cached_tokens"]
        .as_u64()
        .zip(reference["cached_tokens"].as_u64());
    if same_cache {
        if counts.is_some_and(|(x, y)| x != y)
            || row["cache_action"] != reference["cache_action"]
            || (counts.is_none()
                && !matches!(
                    row["cache_action"].as_str(),
                    Some("cache_prompt_false" | "slot_erase")
                ))
        {
            return Err(Issue::Cache);
        }
    } else if !counts.is_some_and(|(x, y)| {
        if row["params"]["cache"] == "warm" {
            x > y
        } else {
            x < y
        }
    }) {
        return Err(Issue::Cache);
    }
    // An explicit setting can coincide with an automatic default. Avoid
    // crediting random timing variation to a control that did not change.
    for (parameter, actual) in [
        ("threads", "/observed/n_threads"),
        ("gpu_layers", "/offloaded_layers"),
        ("batch", "/observed/n_batch"),
        ("flash", "/observed/flash"),
        ("kv", "/observed/kv_types"),
    ] {
        if row["params"][parameter] != reference["params"][parameter]
            && !(parameter == "flash" && row["params"]["kv"] != reference["params"]["kv"])
            && row
                .pointer(actual)
                .zip(reference.pointer(actual))
                .is_some_and(|(a, b)| !a.is_null() && a == b)
        {
            return Err(Issue::Unverified);
        }
    }
    let q = &row["quality"];
    let equivalent = if matches!(
        row["workload"].as_str(),
        Some("summary" | "translation" | "free" | "science")
    ) {
        q["passed"] != false
            && q["constraints_met"] == true
            && row["output_hash"].as_str().is_some_and(|s| !s.is_empty())
            && row["output_hash"] == reference["output_hash"]
            && row["decoded"] == reference["decoded"]
            && row["limit_reached"] == false
    } else {
        q["passed"] == true && q["constraints_met"] != false
    };
    if !equivalent {
        return Err(Issue::Quality);
    }
    if positive(&row["decoded"]).is_none() || positive(&row["wall_ms"]).is_none() {
        return Err(Issue::Missing);
    }
    Ok(())
}

fn measured_batch(rows: &[&Value]) -> Result<Metrics, Issue> {
    let first = rows[0];
    let width = first["parallel"].as_u64().ok_or(Issue::Missing)? as usize;
    if rows.len() != width
        || rows.iter().any(|r| {
            r["parallel"] != first["parallel"]
                || r["batch_id"] != first["batch_id"]
                || r["batch_tps"] != first["batch_tps"]
                || r["batch_wall_ms"] != first["batch_wall_ms"]
        })
    {
        return Err(Issue::Incomplete);
    }
    let complete = |key: &str| {
        rows.iter()
            .map(|r| positive(&r[key]))
            .collect::<Option<Vec<_>>>()
    };
    let throughput = positive(&first["batch_tps"]).filter(|&reported| {
        let total: f64 = rows.iter().filter_map(|r| positive(&r["decoded"])).sum();
        positive(&first["batch_wall_ms"]).is_some_and(|ms| {
            let measured = 1000.0 * total / ms;
            (reported - measured).abs() <= 0.001 * measured
        })
    });
    let energy = if width == 1
        && first["energy_source"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        positive(&first["decoded"])
            .zip(positive(&first["energy_j"]))
            .and_then(|(n, j)| divide(n, j))
    } else {
        None
    };
    Ok(Metrics {
        throughput,
        energy,
        cache_prepare: reading(&first["cache_prepare_ms"]),
        latency: complete("wall_ms").and_then(|v| median(v.into_iter())),
        ttft: complete("ttft_ms").and_then(|v| median(v.into_iter())),
        memory: complete("peak_memory_mib").and_then(|v| v.into_iter().reduce(f64::max)),
    })
}

pub(super) fn measure(
    c: &Config,
    records: &[Value],
    index: usize,
    phase: &str,
    excluded: &BTreeSet<u64>,
) -> Profile {
    let mut profile = Profile {
        index,
        ..Default::default()
    };
    let result = (|| -> Result<(), Issue> {
        let reference = records
            .iter()
            .find(|r| r["trial"] == 0 && r["phase"] == "search")
            .ok_or(Issue::Pending)?;
        let mut rounds: BTreeMap<u64, Vec<&Value>> = BTreeMap::new();
        let mut requests = BTreeSet::new();
        let mut batches = BTreeSet::new();
        let mut scopes = BTreeSet::new();
        let mut params = None;
        let mut check_drafts = false;
        let mut accepted = false;
        for r in records
            .iter()
            .filter(|r| r["trial"] == index && r["phase"] == phase)
        {
            let n = r["round"].as_u64().ok_or(Issue::Incomplete)?;
            let limit = if phase == "search" {
                2
            } else {
                c.repeats.max(3)
            };
            if n == 0 || n > limit as u64 {
                return Err(Issue::Incomplete);
            }
            if excluded.contains(&n) {
                continue;
            }
            let id = r["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(Issue::Incomplete)?;
            if !requests.insert(id) {
                return Err(Issue::Incomplete);
            }
            if !r["params"].is_object()
                || params
                    .replace(&r["params"])
                    .is_some_and(|p| p != &r["params"])
            {
                return Err(Issue::Identity);
            }
            rounds.entry(n).or_default().push(r);
        }
        profile.n = rounds.len();
        if rounds.is_empty() {
            return Err(Issue::Pending);
        }
        for (round, rows) in rounds {
            for r in &rows {
                check_request(r, reference, c)?;
                let settings = &r["params"];
                if settings["speculative"] == true
                    && (!c.speculative
                        || settings["ngram_n"] != c.ngram_n
                        || settings["ngram_m"] != c.ngram_m
                        || settings["ngram_hits"] != c.ngram_hits)
                {
                    check_drafts = true;
                    let draft = &r["drafts"];
                    let counts = draft["accepted"].as_u64().zip(draft["generated"].as_u64());
                    let Some((a, _)) = counts.filter(|(a, p)| a <= p) else {
                        return Err(Issue::NoDraft);
                    };
                    if draft["status"] != "measured" {
                        return Err(Issue::NoDraft);
                    }
                    accepted |= a > 0;
                }
                scopes.insert(r["energy_source"].as_str().filter(|s| !s.is_empty()));
            }
            let batch_id = rows[0]["batch_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(Issue::Incomplete)?;
            if !batches.insert(batch_id) {
                return Err(Issue::Incomplete);
            }
            let metrics = measured_batch(&rows)?;
            profile.rounds.insert(round, metrics);
        }
        profile.metrics = Metrics::aggregate(&profile.rounds);
        if scopes.len() == 1 && profile.metrics.energy.is_some() {
            profile.sensor = scopes.into_iter().next().flatten().map(str::to_owned);
        } else if c.objective == "energy" {
            return Err(Issue::Sensor);
        } else {
            profile.metrics.energy = None;
        }
        let expected = if phase == "search" {
            2
        } else {
            c.repeats.max(3).saturating_sub(excluded.len())
        };
        if profile.n != expected {
            return Err(Issue::Incomplete);
        }
        if check_drafts && !accepted {
            return Err(Issue::NoDraft);
        }
        if profile.metrics.objective(&c.objective).is_none() {
            return Err(Issue::Missing);
        }
        Ok(())
    })();
    profile.issue = result.err();
    profile
}
