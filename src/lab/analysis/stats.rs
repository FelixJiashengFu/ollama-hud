//! Small-sample descriptive statistics. Measurements stay in their input
//! units. Missing fields are never replaced with zeros.
use serde_json::{Value, json};

pub(crate) fn finite(value: &Value) -> Option<f64> {
    value.as_f64().filter(|x| x.is_finite())
}

pub(crate) fn reading(value: &Value) -> Option<f64> {
    finite(value).filter(|x| *x >= 0.0)
}

pub(crate) fn positive(value: &Value) -> Option<f64> {
    finite(value).filter(|x| *x > 0.0)
}

/// Compare per-slot evidence to the claimed context even for imported rows.
/// A server-wide context can span several slots and is intentionally omitted.
pub(crate) fn context_matches(row: &Value) -> bool {
    let Some(ctx) = row["ctx"].as_u64().filter(|n| *n > 0) else {
        return false;
    };
    [
        &row["params"]["ctx"],
        &row["observed"]["slot_context"],
        &row["observed"]["n_ctx_slot"],
        &row["effective_ctx"],
    ]
    .iter()
    .all(|v| v.is_null() || v.as_u64() == Some(ctx))
}

pub(crate) fn divide(x: f64, y: f64) -> Option<f64> {
    let v = x / y;
    (v.is_finite() && y > 0.0).then_some(v)
}

pub(crate) fn pct(x: f64, y: f64) -> Option<f64> {
    divide(x * 100.0, y)
}

fn quantile(sorted: &[f64], p: f64) -> Option<f64> {
    let rank = sorted.len().checked_sub(1)? as f64 * p;
    let low = sorted[rank.floor() as usize];
    let high = sorted[rank.ceil() as usize];
    Some(low * (1.0 - rank.fract()) + high * rank.fract())
}

pub(crate) fn median(values: impl Iterator<Item = f64>) -> Option<f64> {
    let mut sorted: Vec<_> = values.filter(|x| x.is_finite()).collect();
    sorted.sort_unstable_by(f64::total_cmp);
    quantile(&sorted, 0.5)
}

/// Equal-tailed sign-test inversion for an independent, identically distributed
/// sample. The rank k is the largest for which P(Bin(n, .5) <= k) <= .025.
/// E.g. n=6 uses min/max and n=5 has no bounded 95% interval. Work in log
/// probabilities to avoid underflow for large stress tests.
fn median_ci(sorted: &[f64]) -> Option<[f64; 2]> {
    let n = sorted.len();
    if n < 6 {
        return None;
    }
    let mut log_p = -(n as f64) * std::f64::consts::LN_2;
    let mut tail = 0.0;
    let mut bounds = None;
    for k in 0..n / 2 {
        tail += log_p.exp();
        if tail > 0.025 {
            break;
        }
        bounds = Some([sorted[k], sorted[n - 1 - k]]);
        log_p += ((n - k) as f64 / (k + 1) as f64).ln();
    }
    bounds
}

pub(crate) fn describe(values: impl Iterator<Item = f64>, independent: bool) -> Value {
    let mut sorted: Vec<_> = values.filter(|x| x.is_finite()).collect();
    sorted.sort_unstable_by(f64::total_cmp);
    let n = sorted.len();
    let (mut mean, mut m2) = (0.0, 0.0);
    for (i, value) in sorted.iter().enumerate() {
        let d = value - mean;
        mean += d / (i + 1) as f64;
        m2 += d * (value - mean);
    }
    json!({
        "n": n, "mean": (n > 0).then_some(mean),
        "median": quantile(&sorted,0.5), "min": sorted.first(), "max": sorted.last(),
        "sd": (n > 1).then(|| (m2 / (n - 1) as f64).sqrt()),
        "p90": quantile(&sorted,0.9),"p95":quantile(&sorted,0.95),"p99":quantile(&sorted,0.99),
        "ci95": independent.then(|| median_ci(&sorted)).flatten(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_sd_and_missing_readings() {
        let s = describe([1.0, 3.0, 2.0, f64::NAN].into_iter(), true);
        assert_eq!(s["n"], 3);
        assert_eq!(s["mean"], 2.0);
        assert_eq!(s["median"], 2.0);
        assert_eq!(s["sd"], 1.0);
        assert!((s["p95"].as_f64().unwrap() - 2.9).abs() < 1e-10);
        assert!(describe(std::iter::empty(), true)["median"].is_null());
        assert!(describe([0.0].into_iter(), true)["sd"].is_null());
        assert_eq!(pct(0.0, 3.0), Some(0.0));
        assert_eq!(divide(4.0, 0.0), None);
    }

    #[test]
    fn sign_interval_requires_independent_pairs_and_adequate_sample() {
        let sample = |n, independent| describe((1..=n).map(f64::from), independent)["ci95"].clone();
        assert!(sample(5, true).is_null());
        assert!(sample(100, false).is_null());
        assert_eq!(sample(6, true), json!([1.0, 6.0]));
        assert_eq!(sample(9, true), json!([2.0, 8.0]));
        assert_eq!(sample(20, true), json!([6.0, 15.0]));
        let large = sample(5000, true);
        assert!(
            large[0]
                .as_f64()
                .is_some_and(|x| (2400.0..2450.0).contains(&x))
        );
    }
}
