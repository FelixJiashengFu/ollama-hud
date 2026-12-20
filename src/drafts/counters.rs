//! llama-server Prometheus counters are process-wide, and may reset on reload.
//! Read-only observations must never be assigned to overlapping requests.
use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

use super::{DraftStats, MAX_INTERVAL, MAX_POSITIONS};

#[derive(Default)]
struct Counters {
    generated: Option<u64>,
    accepted: Option<u64>,
    verified: Option<u64>,
    predicted: Option<u64>,
    positions: BTreeMap<usize, u64>,
    busy: bool,
}

fn count(s: &str) -> Option<u64> {
    // Prometheus permits float notation. Do not round an imprecise counter.
    let n: f64 = s.parse().ok()?;
    (n.fract() == 0.0 && (0.0..9_007_199_254_740_992.0).contains(&n)).then_some(n as u64)
}

fn parse(text: &str) -> Option<Counters> {
    let mut c = Counters::default();
    for line in text.lines() {
        let Some(row) = line.trim_start().strip_prefix("llamacpp:") else {
            continue;
        };
        let mut fields = row.split_ascii_whitespace();
        let name = fields.next()?;
        let target = match name {
            "spec_decode_num_draft_tokens_total" => &mut c.generated,
            "spec_decode_num_accepted_tokens_total" => &mut c.accepted,
            "spec_decode_num_drafts_total" => &mut c.verified,
            "tokens_predicted_total" => &mut c.predicted,
            "requests_processing" | "requests_deferred" => {
                c.busy |= count(fields.next()?)? != 0;
                continue;
            }
            _ => {
                if let Some(raw) =
                    name.strip_prefix("spec_decode_num_accepted_tokens_per_pos_total{position=\"")
                {
                    let i: usize = raw.strip_suffix("\"}")?.parse().ok()?;
                    if i >= MAX_POSITIONS || c.positions.insert(i, count(fields.next()?)?).is_some()
                    {
                        return None;
                    }
                }
                continue;
            }
        };
        if target.replace(count(fields.next()?)?).is_some() {
            return None;
        }
    }
    Some(c)
}

/// Only call for a **single** completed generation between two idle snapshots
/// from the same private runner process. A process restart can also produce
/// *larger* counters, so the caller must independently check runner identity.
pub fn parse_metrics_delta(before: &str, after: &str) -> DraftStats {
    if before.len() > MAX_INTERVAL || after.len() > MAX_INTERVAL {
        return DraftStats::missing("truncated", "metrics_too_large");
    }
    let (Some(b), Some(a)) = (parse(before), parse(after)) else {
        return DraftStats::missing("invalid", "malformed_metrics");
    };
    if b.busy || a.busy {
        return DraftStats::missing("ambiguous", "runner_busy");
    }
    let (Some(g0), Some(g1), Some(a0), Some(a1)) =
        (b.generated, a.generated, b.accepted, a.accepted)
    else {
        return DraftStats::missing("unavailable", "no_metrics_counters");
    };
    if g1 < g0
        || a1 < a0
        || b.predicted.zip(a.predicted).is_some_and(|(p, q)| q < p)
        || b.verified.zip(a.verified).is_some_and(|(p, q)| q < p)
        || b.positions
            .iter()
            .any(|(i, v)| a.positions.get(i).is_none_or(|n| n < v))
    {
        return DraftStats::missing("ambiguous", "counter_reset");
    }
    if b.predicted.is_some() && b.predicted == a.predicted {
        return DraftStats::missing("unavailable", "no_completed_generation");
    }
    if a0 > g0 || a1 > g1 || a1 - a0 > g1 - g0 {
        return DraftStats::missing("invalid", "invalid_counter_delta");
    }
    let mut result = DraftStats::from_counts(g1 - g0, a1 - a0, "metrics_delta");
    result.confidence = "exclusive".into();
    if let (Some(v0), Some(v1)) = (b.verified, a.verified) {
        let steps = v1 - v0;
        if steps > g1 - g0 || (steps == 0 && g1 > g0) {
            return DraftStats::missing("invalid", "inconsistent_steps");
        }
        result.set_verification_steps(steps);
        // Some servers materialize the per-position series only after the
        // first draft. At baseline, zero verification steps proves all zeros.
        if steps > 0
            && !a.positions.is_empty()
            && (v0 == 0 || b.positions.len() == a.positions.len())
        {
            let counts: Option<Vec<_>> = (0..a.positions.len())
                .map(|i| {
                    a.positions
                        .get(&i)?
                        .checked_sub(*b.positions.get(&i).unwrap_or(&0))
                })
                .collect();
            if let Some(counts) = counts
                && counts[0] <= steps
                && counts.windows(2).all(|pair| pair[0] >= pair[1])
                && counts.iter().try_fold(0u64, |sum, &v| sum.checked_add(v)) == result.accepted
            {
                result.set_positions(counts);
            }
        }
    }
    result
}

/// The speculator's lifetime statistics are emitted outside any slot. They
/// can only supplement attribution for a private, serial, same-runner test.
/// In particular, an "accept" call is not a target-model verification step.
#[derive(Debug)]
pub(crate) struct Statistics {
    name: String,
    begin: u64,
    draft_calls: u64,
    accept_calls: u64,
    proposed_sequences: u64,
    accepted_sequences: u64,
    proposed_tokens: u64,
    accepted_tokens: u64,
    draft_ms: Option<f64>,
    accept_ms: Option<f64>,
}

impl Statistics {
    pub(crate) fn parse(line: &str) -> Option<Self> {
        static STATS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
            r"^\s*(?:[0-9:.+-]+\s+)?(?:[ITWDE]\s+)?(?:spec\s+\w+:\s+)?statistics\s+([a-zA-Z0-9_-]{1,64}):\s+#calls\(b,g,a\)\s*=\s*",
                r"([0-9]+)\s+([0-9]+)\s+([0-9]+),\s*#gen drafts\s*=\s*([0-9]+),",
                r"\s*#acc drafts\s*=\s*([0-9]+),\s*#gen tokens\s*=\s*([0-9]+),",
                r"\s*#acc tokens\s*=\s*([0-9]+)\b",
            ))
            .unwrap()
        });
        static DURATION: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"dur\(b,g,a\)\s*=\s*[0-9.]+,\s*([0-9.]+),\s*([0-9.]+)\s*ms\b").unwrap()
        });
        let caps = STATS.captures(line)?;
        let durations = DURATION.captures(line);
        let millis = |i: usize| {
            durations
                .as_ref()?
                .get(i)?
                .as_str()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
        };
        Some(Self {
            name: caps[1].to_owned(),
            begin: caps[2].parse().ok()?,
            draft_calls: caps[3].parse().ok()?,
            accept_calls: caps[4].parse().ok()?,
            proposed_sequences: caps[5].parse().ok()?,
            accepted_sequences: caps[6].parse().ok()?,
            proposed_tokens: caps[7].parse().ok()?,
            accepted_tokens: caps[8].parse().ok()?,
            draft_ms: millis(1),
            accept_ms: millis(2),
        })
    }

    pub(super) fn last(text: &str) -> Option<Self> {
        let line = text.lines().rev().find(|line| {
            line.contains("starting llama-server") || line.contains("#calls(b,g,a)")
        })?;
        if line.len() > super::MAX_LINE {
            None
        } else {
            Self::parse(line)
        }
    }

    pub(crate) fn delta(&self, next: &Self) -> DraftStats {
        if self.name != next.name
            || next.begin.checked_sub(self.begin) != Some(1)
            || self.draft_calls > next.draft_calls
            || self.accept_calls > next.accept_calls
            || self.proposed_sequences > next.proposed_sequences
            || self.accepted_sequences > next.accepted_sequences
            || self.proposed_tokens > next.proposed_tokens
            || self.accepted_tokens > next.accepted_tokens
            || self.draft_ms.zip(next.draft_ms).is_some_and(|(p, q)| q < p)
            || self
                .accept_ms
                .zip(next.accept_ms)
                .is_some_and(|(p, q)| q < p)
        {
            return DraftStats::missing("ambiguous", "nonexclusive_or_reset");
        }
        let proposed = next.proposed_tokens - self.proposed_tokens;
        let accepted = next.accepted_tokens - self.accepted_tokens;
        let new_sequences = next.proposed_sequences - self.proposed_sequences;
        let accepted_sequences = next.accepted_sequences - self.accepted_sequences;
        let attempts = next.draft_calls - self.draft_calls;
        if accepted > proposed
            || new_sequences > proposed
            || accepted_sequences > new_sequences
            || accepted_sequences > accepted
            || new_sequences > attempts
        {
            return DraftStats::missing("invalid", "invalid_sequence_counters");
        }
        let mut stats = DraftStats::from_counts(proposed, accepted, "statistics_delta");
        stats.confidence = "exclusive".into();
        stats.implementation = Some(self.name.clone());
        stats.attempts = Some(attempts);
        stats.generated_sequences = Some(new_sequences);
        stats.accepted_sequences = Some(accepted_sequences);
        let elapsed = |a: f64, b: f64| ((b - a) * 1000.0).round() / 1000.0;
        stats.draft_ms = self.draft_ms.zip(next.draft_ms).map(|(a, b)| elapsed(a, b));
        stats.accept_ms = self
            .accept_ms
            .zip(next.accept_ms)
            .map(|(a, b)| elapsed(a, b));
        stats
    }
}

/// Inputs may be the two individual statistics lines or bounded log tails.
/// One fresh "begin" is necessary but not sufficient to prove exclusivity.
pub fn parse_statistics_delta(before: &str, after: &str) -> DraftStats {
    if before.len() > MAX_INTERVAL || after.len() > MAX_INTERVAL {
        return DraftStats::missing("truncated", "statistics_too_large");
    }
    let (Some(b), Some(a)) = (Statistics::last(before), Statistics::last(after)) else {
        return DraftStats::missing("unavailable", "no_statistics");
    };
    b.delta(&a)
}
