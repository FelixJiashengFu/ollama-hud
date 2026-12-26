//! Evidence for one generation. A missing report is not evidence of zero proposals.
//! The only aggregate counters accepted here are deltas from an exclusive request.
mod counters;
pub(crate) mod reader;
mod window;

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) use counters::Statistics;
pub use counters::{parse_metrics_delta, parse_statistics_delta};
pub(crate) use window::file_key;
pub use window::{DraftWindow, parse_exclusive, parse_slot_interval};

const MAX_INTERVAL: usize = 2 * 1024 * 1024;
const MAX_LINE: usize = 64 * 1024;
const MAX_POSITIONS: usize = 512;

/// Native counters include trailing zero positions up to the configured
/// draft limit. A complete trace stops at the longest proposal it observed.
fn same_bins(a: &[u64], b: &[u64]) -> bool {
    (0..a.len().max(b.len())).all(|i| a.get(i).unwrap_or(&0) == b.get(i).unwrap_or(&0))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DraftStep {
    pub generated: u64,
    pub accepted: u64,
}

/// Ratios are fractions in [0,1]. Counts refer to tokens unless the field says
/// otherwise. Last-reported runner values never populate a request.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DraftStats {
    pub status: String,
    pub source: String,
    pub confidence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub task_id: Option<i64>,
    pub slot_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    pub generated: Option<u64>,
    pub accepted: Option<u64>,
    pub rejected: Option<u64>,
    pub acceptance: Option<f64>,
    pub rejection: Option<f64>,
    // Verification can precede stop-sequence filtering. A token being accepted
    // does not alone establish that it reached the final output.
    pub contribution: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification_steps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mean_accepted_length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_by_position: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_length_histogram: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<DraftStep>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempts: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated_sequences: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_sequences: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accept_ms: Option<f64>,
}

impl Default for DraftStats {
    fn default() -> Self {
        Self {
            status: "unavailable".into(),
            source: "none".into(),
            confidence: "none".into(),
            reason: None,
            port: None,
            task_id: None,
            slot_id: None,
            implementation: None,
            generated: None,
            accepted: None,
            rejected: None,
            acceptance: None,
            rejection: None,
            contribution: None,
            verification_steps: None,
            mean_accepted_length: None,
            accepted_by_position: None,
            accepted_length_histogram: None,
            steps: None,
            attempts: None,
            generated_sequences: None,
            accepted_sequences: None,
            draft_ms: None,
            accept_ms: None,
        }
    }
}

impl DraftStats {
    /// Check untrusted draft metadata before retaining it in flight history.
    /// Unknown measurements may stay absent, but duplicated evidence must agree.
    pub fn is_consistent(&self, decoded: Option<u64>) -> bool {
        if self.port == Some(0)
            || self.slot_id.is_some_and(|id| id < 0)
            || self.task_id.is_some_and(|id| id < 0)
            || [&self.source, &self.status, &self.confidence]
                .into_iter()
                .chain(self.reason.iter())
                .chain(self.implementation.iter())
                .any(|s| s.len() > 128 || s.chars().any(char::is_control))
            || [self.draft_ms, self.accept_ms]
                .into_iter()
                .flatten()
                .any(|n| !n.is_finite() || n < 0.)
        {
            return false;
        }
        if self.status != "measured" {
            return matches!(
                self.status.as_str(),
                "unavailable" | "invalid" | "ambiguous" | "cancelled" | "truncated"
            ) && [
                self.accepted,
                self.generated,
                self.rejected,
                self.verification_steps,
                self.attempts,
                self.generated_sequences,
                self.accepted_sequences,
            ]
            .iter()
            .all(Option::is_none)
                && [
                    self.acceptance,
                    self.rejection,
                    self.contribution,
                    self.mean_accepted_length,
                    self.draft_ms,
                    self.accept_ms,
                ]
                .iter()
                .all(Option::is_none)
                && self.steps.is_none()
                && self.accepted_by_position.is_none()
                && self.accepted_length_histogram.is_none();
        }
        let (Some(g), Some(a)) = (self.generated, self.accepted) else {
            return false;
        };
        let fraction = |value: Option<f64>, n: u64, den: Option<u64>| {
            value.is_none_or(|v| {
                den.is_some_and(|d| d > 0 && (v - n as f64 / d as f64).abs() < 1e-6)
            })
        };
        if a > g
            || self.rejected.is_some_and(|n| n != g - a)
            || !fraction(self.acceptance, a, Some(g))
            || !fraction(self.rejection, g - a, Some(g))
            || !fraction(self.contribution, a, decoded)
            || self.contribution.is_some_and(|r| !(0.0..=1.0).contains(&r))
            || !fraction(self.mean_accepted_length, a, self.verification_steps)
            || self
                .verification_steps
                .is_some_and(|n| n > g || (n == 0 && g > 0))
            || self
                .accepted_sequences
                .is_some_and(|n| n > a || self.generated_sequences.is_some_and(|k| k < n))
            || self
                .generated_sequences
                .is_some_and(|n| n > g || self.attempts.is_some_and(|k| k < n))
        {
            return false;
        }
        if let Some(steps) = &self.steps {
            if steps.len() > 4096 || Some(steps.len() as u64) != self.verification_steps {
                return false;
            }
            let mut generated = 0u128;
            let mut accepted = 0u128;
            let mut histogram = [0u64; MAX_POSITIONS + 1];
            for step in steps {
                if step.accepted > step.generated
                    || step.generated == 0
                    || step.generated > MAX_POSITIONS as u64
                {
                    return false;
                }
                generated += u128::from(step.generated);
                accepted += u128::from(step.accepted);
                histogram[step.accepted as usize] += 1;
            }
            if generated != u128::from(g)
                || accepted != u128::from(a)
                || self
                    .accepted_length_histogram
                    .as_ref()
                    .is_some_and(|h| !same_bins(h, &histogram))
            {
                return false;
            }
        }
        if let Some(p) = &self.accepted_by_position
            && (p.len() > MAX_POSITIONS
                || p.windows(2).any(|w| w[0] < w[1])
                || p.first()
                    .is_some_and(|v| self.verification_steps.is_none_or(|n| n < *v))
                || p.iter().copied().map(u128::from).sum::<u128>() != u128::from(a))
        {
            return false;
        }
        if let Some(h) = &self.accepted_length_histogram
            && (h.len() > MAX_POSITIONS + 1
                || Some(h.iter().copied().map(u128::from).sum::<u128>())
                    != self.verification_steps.map(u128::from)
                || h.iter()
                    .enumerate()
                    .map(|(k, n)| k as u128 * u128::from(*n))
                    .sum::<u128>()
                    != u128::from(a))
        {
            return false;
        }
        if let (Some(p), Some(h), Some(steps)) = (
            &self.accepted_by_position,
            &self.accepted_length_histogram,
            self.verification_steps,
        ) {
            let mut remaining = steps;
            for (i, &count) in p.iter().enumerate() {
                let Some(next) = remaining.checked_sub(*h.get(i).unwrap_or(&0)) else {
                    return false;
                };
                if next != count {
                    return false;
                }
                remaining = next;
            }
        }
        true
    }

    pub fn missing(status: &str, reason: &str) -> Self {
        Self {
            status: status.into(),
            reason: Some(reason.into()),
            ..Self::default()
        }
    }

    pub fn from_counts(generated: u64, accepted: u64, source: &str) -> Self {
        let Some(rejected) = generated.checked_sub(accepted) else {
            return Self::missing("invalid", "accepted_exceeds_generated");
        };
        let proposals = std::num::NonZeroU64::new(generated);
        Self {
            status: "measured".into(),
            source: source.into(),
            confidence: "direct".into(),
            generated: Some(generated),
            accepted: Some(accepted),
            rejected: Some(rejected),
            acceptance: proposals.map(|n| accepted as f64 / n.get() as f64),
            rejection: proposals.map(|n| rejected as f64 / n.get() as f64),
            ..Self::default()
        }
    }

    fn set_verification_steps(&mut self, count: u64) {
        self.verification_steps = Some(count);
        self.mean_accepted_length = self
            .accepted
            .filter(|_| count > 0)
            .map(|n| n as f64 / count as f64);
    }

    /// Native llama-server /completion only. Count output token IDs, including
    /// a returned EOS, never retokenized visible text. The runner accounts for
    /// an entire accepted prefix *before* applying stop rules. A stop inside
    /// that prefix can leave extra cached IDs, so require the final cache to
    /// equal the input + all emitted IDs except the last undecoded token.
    /// Call after reconciling counters and counting streamed return_tokens IDs.
    pub fn confirm_output(&mut self, final_chunk: &Value, received_tokens: u64, context: u64) {
        self.contribution = None;
        let (Some(accepted), Some(input)) = (
            self.accepted,
            final_chunk.get("tokens_evaluated").and_then(Value::as_u64),
        ) else {
            return;
        };
        let Some(total) = input.checked_add(received_tokens) else {
            return;
        };
        if self.status != "measured"
            || received_tokens == 0
            || total > context
            || accepted > received_tokens
            || final_chunk["stop"] != true
            || final_chunk["truncated"] != false
            || final_chunk["stopping_word"] != ""
            || !matches!(final_chunk["stop_type"].as_str(), Some("eos" | "limit"))
            || final_chunk["tokens_predicted"].as_u64() != Some(received_tokens)
            || final_chunk["timings"]["predicted_n"].as_u64() != Some(received_tokens)
            || final_chunk["tokens_cached"].as_u64() != Some(total - 1)
        {
            return;
        }
        self.contribution = Some(accepted as f64 / received_tokens as f64);
    }

    fn set_positions(&mut self, counts: Vec<u64>) {
        let Some(mut previous) = self.verification_steps else {
            return;
        };
        // Prefix verification: C[k] counts steps accepting at least k+1.
        // Differences recover the exact accepted-length histogram including
        // zero, but say nothing about the lengths that were *proposed*.
        let mut histogram = Vec::with_capacity(counts.len() + 1);
        for &n in &counts {
            let Some(frequency) = previous.checked_sub(n) else {
                return;
            };
            histogram.push(frequency);
            previous = n;
        }
        histogram.push(previous);
        while histogram.last() == Some(&0) {
            histogram.pop();
        }
        self.accepted_length_histogram = Some(histogram);
        self.accepted_by_position = Some(counts);
    }

    /// Combine independent evidence for the *same* request. An invalid shared
    /// observation cannot overwrite an authoritative response. Contradictory
    /// measurements deliberately yield no per-request counters.
    pub fn reconcile(mut self, mut other: Self) -> Self {
        if self.status == "cancelled" || other.status == "cancelled" {
            return Self::missing("cancelled", "cancelled_request");
        }
        if self.status == "ambiguous" || other.status == "ambiguous" {
            if self.source == "response" && self.status == "measured" {
                return self;
            }
            if other.source == "response" && other.status == "measured" {
                return other;
            }
            return if self.status == "ambiguous" {
                self
            } else {
                other
            };
        }
        if self.status != "measured" && other.status == "measured" {
            std::mem::swap(&mut self, &mut other);
        }
        if self.status == "unavailable"
            && other.status == "unavailable"
            && self.task_id.is_some()
            && other.task_id.is_none()
        {
            return self;
        }
        if self.status != "measured"
            && (self.status == "unavailable" || other.status != "unavailable")
        {
            return other;
        }
        fn conflict<T: PartialEq>(first: &Option<T>, second: &Option<T>) -> bool {
            matches!((first, second), (Some(a), Some(b)) if a != b)
        }
        if conflict(&self.task_id, &other.task_id)
            || conflict(&self.slot_id, &other.slot_id)
            || conflict(&self.port, &other.port)
            || conflict(&self.generated, &other.generated)
            || conflict(&self.accepted, &other.accepted)
            || conflict(&self.verification_steps, &other.verification_steps)
            || conflict(&self.implementation, &other.implementation)
            || conflict(&self.steps, &other.steps)
            || self
                .accepted_by_position
                .as_ref()
                .zip(other.accepted_by_position.as_ref())
                .is_some_and(|(a, b)| !same_bins(a, b))
            || self
                .accepted_length_histogram
                .as_ref()
                .zip(other.accepted_length_histogram.as_ref())
                .is_some_and(|(a, b)| !same_bins(a, b))
        {
            return Self::missing("ambiguous", "counter_disagreement");
        }
        if other.status == "measured" || other.status == "unavailable" {
            self.task_id = self.task_id.or(other.task_id);
            self.slot_id = self.slot_id.or(other.slot_id);
            self.port = self.port.or(other.port);
            self.implementation = self.implementation.or(other.implementation);
        }
        if other.status == "measured" {
            if !self.source.split('+').any(|s| s == other.source) {
                self.source.push('+');
                self.source.push_str(&other.source);
            }
            self.verification_steps = self.verification_steps.or(other.verification_steps);
            self.mean_accepted_length = self.mean_accepted_length.or(other.mean_accepted_length);
            self.accepted_by_position = self.accepted_by_position.or(other.accepted_by_position);
            self.accepted_length_histogram = self
                .accepted_length_histogram
                .or(other.accepted_length_histogram);
            self.steps = self.steps.or(other.steps);
            self.attempts = self.attempts.or(other.attempts);
            self.generated_sequences = self.generated_sequences.or(other.generated_sequences);
            self.accepted_sequences = self.accepted_sequences.or(other.accepted_sequences);
            self.draft_ms = self.draft_ms.or(other.draft_ms);
            self.accept_ms = self.accept_ms.or(other.accept_ms);
        }
        self
    }
}

/// Native llama-server /completion timing object, or a complete response.
/// Builds omitting draft_n when no drafts were made cannot prove a zero here.
pub fn parse_response(timings: &Value) -> DraftStats {
    let timings = timings.get("timings").unwrap_or(timings);
    match (timings.get("draft_n"), timings.get("draft_n_accepted")) {
        (None, None) => DraftStats::missing("unavailable", "no_response_counters"),
        (Some(g), Some(a)) if g.is_u64() && a.is_u64() => {
            DraftStats::from_counts(g.as_u64().unwrap(), a.as_u64().unwrap(), "response")
        }
        _ => DraftStats::missing("invalid", "invalid_response_counters"),
    }
}

pub(crate) struct TaskLine<'a> {
    pub id: i64,
    pub slot: Option<i64>,
    pub message: &'a str,
}

/// Retain only numerical identity, never the prompt, tokens or raw log text.
pub(crate) fn task_line(line: &str) -> Option<TaskLine<'_>> {
    if !line.contains("task ") || !line.contains('|') {
        return None;
    }
    static TASK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^\s*(?:[0-9:.+-]+\s+)?(?:[ITWDE]\s+)?(?:slot\s+[\w()]+:\s+id\s+([0-9]+)\s*\|\s*)?task\s+([0-9]+)\s*\|\s*(.*)$",
        )
        .unwrap()
    });
    let captures = TASK.captures(line)?;
    let slot = match captures.get(1) {
        None => None,
        Some(id) => Some(id.as_str().parse().ok()?),
    };
    Some(TaskLine {
        id: captures[2].parse().ok()?,
        slot,
        message: captures.get(3)?.as_str(),
    })
}

pub(crate) fn task_report(task: &TaskLine<'_>) -> Option<DraftStats> {
    if !task.message.starts_with("draft acceptance") {
        return None;
    }
    static REPORT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^draft acceptance\s*=\s*(\S+)\s+\(\s*([0-9]+)\s+accepted\s*/\s*([0-9]+)\s+generated\)",
        )
        .unwrap()
    });
    let counts = REPORT.captures(task.message).and_then(|c| {
        let g = c[3].parse::<u64>().ok()?;
        let a = c[2].parse::<u64>().ok()?;
        if g > 0 {
            let reported = c[1].parse::<f64>().ok()?;
            let digits = c[1].split_once('.').map_or(0, |(_, f)| f.len().min(5));
            let tolerance = 0.5 * 10f64.powi(-(digits as i32)) + 1e-7;
            if !(0.0..=1.0).contains(&reported)
                || (reported - a as f64 / g as f64).abs() > tolerance
            {
                return None;
            }
        }
        Some((g, a))
    });
    let mut result = match counts {
        Some((g, a)) => DraftStats::from_counts(g, a, "task_log"),
        None => DraftStats::missing("invalid", "invalid_task_report"),
    };
    result.task_id = Some(task.id);
    result.slot_id = task.slot;
    Some(result)
}
