//! Parse observed runner settings, not the requested command line. These log
//! excerpts are from a disposable, single-model engine. Keep only typed fields.
use super::{Config, wire::Completion};
use crate::drafts::{
    DraftStats, parse_exclusive, parse_metrics_delta, parse_response, parse_statistics_delta,
};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

pub fn port(log: &str) -> Option<u16> {
    static PORT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"msg="starting llama-server".*?--port[= ]+([0-9]+)"#).unwrap()
    });
    let mut ports = PORT.captures_iter(log);
    let p = ports.next()?[1].parse::<u16>().ok()?;
    (p > 0 && ports.next().is_none()).then_some(p)
}

pub fn observed(log: &str) -> Value {
    static LOAD_MODE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^load_tensors: [^\r\n]*\(load_mode = ([a-z_+0-9-]+)\)").unwrap()
    });
    static ALLOC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^(?:load_tensors|sched_reserve|llama_kv_cache):\s+(\S+) (model|compute|KV) buffer size\s*=\s*(\d+(?:\.\d+)?) MiB").unwrap()
    });
    static LAYERS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"offloaded (\d+)/(\d+) layers to GPU").unwrap());
    static NGRAM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"size_n=(\d+), size_m=(\d+), min_hits=(\d+)").unwrap());
    static CACHE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"llama_kv_cache: size =.*K \((\w+)\).*V \((\w+)\)").unwrap());
    static SETTINGS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)\b(n_threads|n_ctx_seq|n_batch|n_ubatch|n_slots|n_ctx_slot)\s*=\s*(\d+)")
            .unwrap()
    });
    let mut result = json!({});
    if let Some(c) = LOAD_MODE.captures(log) {
        result["load_mode"] = json!(&c[1]);
    }
    for c in ALLOC.captures_iter(log) {
        let label = match &c[2] {
            "model" => "weights_mib",
            "KV" => "kv_mib",
            _ => "compute_mib",
        };
        if let Ok(n) = c[3].parse::<f64>() {
            let prev = result[label].as_f64().unwrap_or_default();
            result[label] = json!(prev + n);
            let slot = &mut result["buffers"][label][&c[1]];
            *slot = json!(slot.as_f64().unwrap_or_default() + n);
        }
    }
    if let Some(c) = LAYERS.captures(log) {
        result["offloaded_layers"] = json!(c[1].parse::<u32>().ok());
        result["total_layers"] = json!(c[2].parse::<u32>().ok());
    }
    if let Some(c) = NGRAM.captures(log) {
        for (key, n) in [("ngram_n", 1), ("ngram_m", 2), ("ngram_hits", 3)] {
            result[key] = json!(c[n].parse::<u32>().ok());
        }
    }
    for c in SETTINGS.captures_iter(log) {
        result[&c[1]] = json!(c[2].parse::<u32>().ok());
    }
    let mut types = Vec::new();
    for c in CACHE.captures_iter(log) {
        types.push(json!([&c[1], &c[2]]));
    }
    result["kv_types"] = json!(types);
    let lower = log.to_ascii_lowercase();
    let flash = if lower.contains("flash attention enabled")
        || lower.contains("flash attention is enabled")
        || lower
            .lines()
            .any(|l| l.contains("flash_attn") && l.ends_with("= enabled"))
    {
        Some("on")
    } else if lower.contains("flash attention disabled")
        || lower
            .lines()
            .any(|l| l.contains("flash_attn") && l.ends_with("= disabled"))
    {
        Some("off")
    } else {
        None
    };
    result["flash"] = json!(flash);
    result["trace"] = json!(log.contains("LLAMA_TRACE = 1"));
    result["ngram_initialized"] = json!(
        log.contains("adding speculative implementation 'ngram-simple'")
            && log.contains("speculative decoding context initialized")
    );
    result["other_speculator"] = json!(
        log.lines()
            .any(|s| s.contains("adding speculative implementation")
                && !s.contains("'ngram-simple'"))
    );
    result
}

pub fn verify(c: &Config, on: bool, ctx: u32, observed: &Value, slots: &Value) -> Vec<String> {
    let mut issues = Vec::new();
    let mut check = |key: &str, ok: bool| {
        if !ok {
            issues.push(key.to_string())
        }
    };
    let slots = slots.as_array().map_or(&[][..], Vec::as_slice);
    check("parallel", slots.len() == c.parallel);
    check(
        "ctx",
        !slots.is_empty() && slots.iter().all(|s| s["n_ctx"] == ctx),
    );
    check(
        "speculative",
        !slots.is_empty()
            && slots.iter().all(|s| s["speculative"] == on)
            && observed["ngram_initialized"] == on
            && observed["other_speculator"] == false,
    );
    if on {
        check("ngram_n", observed["ngram_n"] == c.ngram_n);
        check("ngram_m", observed["ngram_m"] == c.ngram_m);
        check("ngram_hits", observed["ngram_hits"] == c.ngram_hits);
    }
    if c.trace {
        check("trace", observed["trace"] == true);
    }
    if c.threads > 0 {
        check("threads", observed["n_threads"] == c.threads);
    }
    if c.gpu_layers >= 0 {
        check(
            "gpu_layers",
            observed["offloaded_layers"]
                .as_u64()
                .zip(observed["total_layers"].as_u64())
                .is_some_and(|(gpu, total)| gpu == (c.gpu_layers as u64).min(total)),
        );
    }
    check(
        "batch",
        observed["n_batch"] == c.batch.min(ctx * c.parallel as u32),
    );
    if c.flash != "auto" {
        check("flash", observed["flash"] == c.flash);
    }
    if c.kv != "f16"
        || observed["kv_types"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    {
        check(
            "kv",
            observed["kv_types"]
                .as_array()
                .is_some_and(|a| !a.is_empty() && a.iter().all(|v| v[0] == c.kv && v[1] == c.kv)),
        );
    }
    issues
}

pub fn counter(metrics: &str, key: &str) -> Option<u64> {
    let mut rows = metrics.lines().filter_map(|s| {
        let mut fields = s.split_ascii_whitespace();
        (fields.next()? == key).then(|| fields.next()).flatten()
    });
    let n = rows.next()?.parse::<f64>().ok()?;
    (rows.next().is_none() && n.fract() == 0. && (0.0..9_007_199_254_740_992.).contains(&n))
        .then_some(n as u64)
}

pub struct Interval<'a> {
    pub before: &'a str,
    pub after: &'a str,
    pub log: &'a str,
    pub prior: &'a str,
    pub port: u16,
    pub exclusive: bool,
}

/// Only store typed counters. No token IDs, request bodies or raw log text.
/// A conflicting source stays inspectable without becoming a measurement.
fn source_counts(d: &DraftStats) -> Value {
    json!({"status":d.status,"reason":d.reason,"accepted":d.accepted,
        "proposed":d.generated,"verification_steps":d.verification_steps,
        "generated_sequences":d.generated_sequences,"task_id":d.task_id,"slot_id":d.slot_id})
}

impl Interval<'_> {
    /// Nonnegative per-request proposal counts have exactly one allocation
    /// when their isolated batch sum is zero. Never apportion a positive
    /// delta, even if the inputs and elapsed times happen to be identical.
    /// Only call after every slot ran one fresh task and returned idle.
    pub fn zero_batch(&self, tokens: Option<u64>) -> Option<Value> {
        if self.exclusive
            || tokens? == 0
            || self.log.contains("draft acceptance")
            || self.log.contains("draft tokens")
            || self.log.contains("starting llama-server")
            || self.log.contains("loading model '")
        {
            return None;
        }
        for snapshot in [self.before, self.after] {
            for key in ["llamacpp:requests_processing", "llamacpp:requests_deferred"] {
                if counter(snapshot, key)? != 0 {
                    return None;
                }
            }
        }
        let predicted = "llamacpp:tokens_predicted_total";
        let start = counter(self.before, predicted)?;
        let end = counter(self.after, predicted)?;
        if end.checked_sub(start) != tokens {
            return None;
        }
        let mut evidence = serde_json::Map::new();
        for (key, metric) in [
            ("proposals", "llamacpp:spec_decode_num_draft_tokens_total"),
            (
                "acceptances",
                "llamacpp:spec_decode_num_accepted_tokens_total",
            ),
            ("steps", "llamacpp:spec_decode_num_drafts_total"),
        ] {
            let a = counter(self.before, metric)?;
            let b = counter(self.after, metric)?;
            // A never-incremented series can be an unsupported placeholder.
            if a != b || (key != "acceptances" && a == 0) {
                return None;
            }
            evidence.insert(key.to_owned(), json!([a, b]));
        }
        let delta = parse_metrics_delta(self.before, self.after);
        if delta.generated != Some(0)
            || delta.accepted != Some(0)
            || delta.verification_steps != Some(0)
        {
            return None;
        }
        Some(
            json!({"status":"measured","accepted":0,"proposed":0,"verification_steps":0,
            "both_idle":true,"batch_output":tokens,"predicted":[start,end],"counters":evidence}),
        )
    }

    pub fn attribute(
        &self,
        completion: &Completion,
        ctx: u32,
        implementation: Option<&str>,
        identity: Option<(i64, i64)>,
        zero_batch: Option<&Value>,
    ) -> (DraftStats, Value) {
        let mut d = parse_response(&completion.last["timings"]);
        let mut sources = json!({});
        if d.status != "unavailable" {
            sources["response"] = source_counts(&d);
        }
        if self.exclusive {
            let counter_key = "llamacpp:tokens_predicted_total";
            let delta = counter(self.after, counter_key)
                .zip(counter(self.before, counter_key))
                .and_then(|(e, s)| e.checked_sub(s));
            if delta.is_some() && delta != completion.count() {
                d = d.reconcile(DraftStats::missing("ambiguous", "output_count_mismatch"));
            } else if self.log.contains("starting llama-server")
                || self.log.contains("loading model '")
            {
                d = DraftStats::missing("ambiguous", "runner_restart");
            } else {
                let log = parse_exclusive(self.log);
                let metrics = parse_metrics_delta(self.before, self.after);
                let statistics = parse_statistics_delta(self.prior, self.log);
                sources["task_log"] = source_counts(&log);
                sources["metrics_delta"] = source_counts(&metrics);
                sources["statistics_delta"] = source_counts(&statistics);
                d = d.reconcile(log).reconcile(metrics).reconcile(statistics);
            }
        } else if let (Some((slot, task)), Some(n)) = (identity, completion.count()) {
            let lane = crate::drafts::parse_slot_interval(self.log, slot, task, n);
            sources["slot_log"] = source_counts(&lane);
            d = d.reconcile(lane);
        } else if d.status == "unavailable" && zero_batch.is_none() {
            d = DraftStats::missing("ambiguous", "concurrent_requests");
        }
        if let Some(proof) = zero_batch {
            sources["batch_zero"] = proof.clone();
            if d.status == "measured"
                || (d.status == "unavailable"
                    && matches!(
                        d.reason.as_deref(),
                        Some("no_response_counters" | "no_task_report")
                    ))
            {
                let mut zero = DraftStats::from_counts(0, 0, "batch_zero");
                zero.confidence = "exclusive".into();
                zero.verification_steps = Some(0);
                d = d.reconcile(zero);
            }
        }
        if let Some(slot) = completion.last["id_slot"].as_i64().filter(|&x| x >= 0) {
            if d.slot_id.is_some_and(|s| s != slot) {
                return (DraftStats::missing("ambiguous", "slot_mismatch"), sources);
            }
            d.slot_id = Some(slot);
        }
        d.port = Some(self.port);
        d.implementation = implementation.map(String::from);
        d.confirm_output(&completion.last, completion.received_tokens, u64::from(ctx));
        (d, sources)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_integer_counters_in_prometheus_notation() {
        assert_eq!(counter("test 1.23e+02", "test"), Some(123));
        assert_eq!(counter("test 12.5", "test"), None);
        assert_eq!(counter("test 12\ntest 13", "test"), None);
    }
    #[test]
    fn batch_zero_requires_an_idle_complete_interval_without_positive_or_reset_counts() {
        let metrics = |n: u64, k: u64| {
            format!(
                "llamacpp:requests_processing 0\nllamacpp:requests_deferred 0\nllamacpp:tokens_predicted_total {n}\nllamacpp:spec_decode_num_drafts_total 4\nllamacpp:spec_decode_num_draft_tokens_total {k}\nllamacpp:spec_decode_num_accepted_tokens_total 3\n"
            )
        };
        let before = metrics(10, 7);
        let after = metrics(26, 7);
        let example = Interval {
            before: &before,
            after: &after,
            log: "",
            prior: "",
            port: 5000,
            exclusive: false,
        };
        assert!(example.zero_batch(Some(16)).is_some());
        for wrong in [None, Some(15), Some(0), Some(17)] {
            assert!(example.zero_batch(wrong).is_none());
        }
        let not_exercised =
            metrics(10, 0).replace("accepted_tokens_total 3", "accepted_tokens_total 0");
        let unset = metrics(26, 0).replace("accepted_tokens_total 3", "accepted_tokens_total 0");
        assert!(
            Interval {
                before: &not_exercised,
                after: &unset,
                ..example
            }
            .zero_batch(Some(16))
            .is_none()
        );
        for changed in [
            metrics(26, 8),
            metrics(26, 5),
            after.replace("requests_processing 0", "requests_processing 1"),
            after.replace("llamacpp:requests_deferred 0", ""),
            after.replace("drafts_total 4", "drafts_total 5"),
        ] {
            assert!(
                Interval {
                    after: &changed,
                    ..example
                }
                .zero_batch(Some(16))
                .is_none()
            );
        }
        assert!(
            Interval {
                log: "accepted 1/2 draft tokens",
                ..example
            }
            .zero_batch(Some(16))
            .is_none()
        );
    }
    #[test]
    fn source_counts_remain_distinct_when_totals_disagree() {
        let a = DraftStats::from_counts(48, 33, "task_log");
        let b = DraftStats::from_counts(49, 33, "statistics_delta");
        let left = source_counts(&a);
        let right = source_counts(&b);
        let disputed = a.reconcile(b);
        assert_eq!(disputed.status, "ambiguous");
        assert!(disputed.acceptance.is_none());
        assert_eq!(left["proposed"], 48);
        assert_eq!(right["proposed"], 49);
        assert!(left.get("prompt").is_none());
        assert!(left.get("tokens").is_none());
    }
    #[test]
    fn requires_actual_slot_and_engine_agreement() {
        assert_eq!(
            observed(
                "load_tensors: loading model tensors, this can take a while... (load_mode = none)\n"
            )["load_mode"],
            "none"
        );
        assert_eq!(
            observed(
                "load_tensors: loading model tensors, this can take a while... (load_mode = mmap)\n"
            )["load_mode"],
            "mmap"
        );
        let c = Config::default();
        let log = "llama_context: n_batch = 512\nspec: adding speculative implementation 'ngram-simple'\nspec: - size_n=12, size_m=48, min_hits=1\nsrv load_model: speculative decoding context initialized\nllama_kv_cache: CUDA0 KV buffer size =  220.50 MiB\nllama_kv_cache: CPU KV buffer size =  3.50 MiB\n";
        let obs = observed(log);
        assert_eq!(obs["kv_mib"], 224.);
        assert!(obs["weights_mib"].is_null());
        let slots = json!([{"n_ctx":2048,"speculative":true}]);
        assert!(verify(&c, true, 2048, &obs, &slots).is_empty());
        assert_eq!(verify(&c, false, 2048, &obs, &slots), ["speculative"]);
        assert!(!verify(&c, true, 2048, &obs, &json!([])).is_empty());
    }
}
