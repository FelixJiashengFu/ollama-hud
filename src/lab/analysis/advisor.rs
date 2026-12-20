//! Advice is scoped to this exact task, model, runner, sampling and hardware.
//! It is observational. No server or environment setting is changed.
use serde_json::{Value, json};
use std::collections::BTreeMap;

use super::stats::{describe, median, positive, reading};
use super::{header, lang};

const MIN_PAIRS: usize = 5;
const MARGIN: f64 = 1.03;

fn quality_basis(row: &Value) -> Option<&'static str> {
    if row["same_length"] != true
        || row["off_quality"] == false
        || row["on_quality"] == false
        || row["off_constraints"] == false
        || row["on_constraints"] == false
    {
        return None;
    }
    if matches!(
        row["workload"].as_str(),
        Some("free" | "science" | "summary" | "translation")
    ) {
        // An identical prefix or a missing constraint result cannot establish
        // completion. Even positive checks here are limited to visible text.
        return (row["same_text"] == true
            && row["off_constraints"] == true
            && row["on_constraints"] == true
            && row["off_capped"] == false
            && row["on_capped"] == false)
            .then_some("constraints_and_consistency");
    }
    (row["off_quality"] == true && row["on_quality"] == true).then_some("task_checks")
}

fn safe_quality(row: &Value) -> bool {
    quality_basis(row).is_some()
}

fn risk(row: &Value) -> bool {
    reading(&row["min_available_mib"]).is_some_and(|m| m < 1024.0)
        || row["thermal_pressure"] == true
}

fn controls_observed(row: &Value) -> bool {
    row["proposed"].as_u64().is_some()
        && !row["warning_codes"]
            .as_array()
            .is_some_and(|warnings| warnings.iter().any(|code| code == "unknown_cache"))
}

fn result(rows: &[&Value], stats: &Value) -> &'static str {
    if rows.iter().all(|r| r["proposed"] == 0) {
        return "no_candidates";
    }
    if rows.len() < MIN_PAIRS {
        return "insufficient";
    }
    if rows[0]["parallel"] != 1 || rows.iter().any(|r| r["same_length"] != true) {
        return "inconclusive";
    }
    let Some(m) = positive(&stats["median"]) else {
        return "inconclusive";
    };
    // For five pairs there is no finite distribution-free 95% interval.
    // Retain a descriptive label only if every observation points the same way.
    let Some(low) = positive(&stats["ci95"][0]).or_else(|| positive(&stats["min"])) else {
        return "inconclusive";
    };
    let Some(high) = positive(&stats["ci95"][1]).or_else(|| positive(&stats["max"])) else {
        return "inconclusive";
    };
    if m > MARGIN && low > 1.0 {
        "beneficial"
    } else if m < MARGIN.recip() && high < 1.0 {
        "slower"
    } else if low >= MARGIN.recip() && high <= MARGIN {
        "no_improvement"
    } else {
        "inconclusive"
    }
}

fn order_conflict(group: &Value) -> Option<bool> {
    if group["parallel"] != 1
        || group["order_ab"]["n"].as_u64()? < 2
        || group["order_ba"]["n"].as_u64()? < 2
    {
        return None;
    }
    let ab = positive(&group["order_ab"]["median"])?;
    let ba = positive(&group["order_ba"]["median"])?;
    Some(ab.max(ba) > MARGIN && ab.min(ba) < MARGIN.recip())
}

pub(super) fn assess(out: &mut Value, rows: &[&Value], finished: bool) {
    let conflict = order_conflict(out);
    out["order_conflict"] = json!(conflict);
    let conclusion = match result(rows, &out["speedup"]) {
        "beneficial" | "slower" | "no_improvement" if conflict == Some(true) => "inconclusive",
        label => label,
    };
    let quality = rows.iter().all(|r| safe_quality(r));
    let basis = if quality {
        quality_basis(rows[0]).unwrap_or("unconfirmed")
    } else {
        "unconfirmed"
    };
    let pressure = rows.iter().any(|r| risk(r));
    let complete = rows.iter().all(|r| controls_observed(r));
    let accepted = rows
        .iter()
        .any(|r| r["accepted"].as_u64().is_some_and(|n| n > 0));
    let n = rows.len();
    // A no-proposal prefix is real evidence about that prefix only. A decision
    // against speculation needs the same task and control checks as one for it.
    let usable = finished
        && out["excluded_n"] == 0
        && n >= MIN_PAIRS
        && rows[0]["parallel"] == 1
        && quality
        && complete
        && !pressure
        && conflict != Some(true);
    let recommendation = match conclusion {
        "beneficial" if usable && accepted => "recommended",
        "slower" | "no_improvement" | "no_candidates" if usable => "not_recommended",
        _ => "insufficient_evidence",
    };
    let mut reason = match conclusion {
        _ if !finished => lang(
            "These timings are descriptive. Advice requires a completed study with all scheduled requests recorded.",
            "这些计时仅供描述。只有原实验已完成且计划请求均有记录时，才会提供设置建议。",
        ),
        _ if out["excluded_n"] != 0 => lang(
            "Some pairs for this workload were excluded. Check the failed or unmatched requests and repeat before deciding.",
            "本组有配对被排除。请检查失败或条件不匹配的请求，复测后再决定是否开启。",
        ),
        _ if n < MIN_PAIRS => lang(
            "Wait for at least five matched requests per exact workload.",
            "每种相同工作负载至少需要五组配对。",
        ),
        _ if rows[0]["parallel"] != 1 => lang(
            "Concurrent lanes share resources. Repeat the comparison in serial before deciding.",
            "并发请求共享资源。请串行复测后再决定是否开启。",
        ),
        _ if !quality
            && rows
                .iter()
                .any(|p| p["on_capped"] == true || p["off_capped"] == true) =>
        {
            lang(
                "A response reached the token cap without verified equivalent completion. Retest with enough tokens for the full task.",
                "有输出达到词元上限，不能确认两组等价完成了任务。请提高上限后复测全文。",
            )
        }
        _ if !quality => lang(
            "Output checks failed or equivalent work is unconfirmed. The timing result alone cannot support a setting change.",
            "输出检查未通过或等价工作量无法确认。仅凭计时结果无法决定是否开启。",
        ),
        _ if pressure => lang(
            "Thermal pressure was reported or available RAM fell below 1 GiB. Retest after recovery.",
            "出现热压力信号或可用内存不足 1 GiB。请待资源恢复后复测。",
        ),
        _ if !complete => lang(
            "Some cache or draft counts are unconfirmed. Collect complete measurements before deciding.",
            "部分缓存或候选计数缺乏可验证证据。请补全实测记录后再决定。",
        ),
        _ if conflict == Some(true) => lang(
            "The AB and BA medians point in opposite directions outside the practical margin. Repeat both orders.",
            "AB 与 BA 两种执行顺序的中位数指向相反方向，且超出实际差异界限。请分别复测两种顺序。",
        ),
        "no_candidates" => lang(
            "The verified requests reported zero proposed tokens. No acceptance rate exists.",
            "已核实的请求均没有提出候选词元，接受率无定义。",
        ),
        "beneficial" if !accepted => lang(
            "Elapsed time fell, but no accepted draft token was observed. Repeat before enabling.",
            "实测耗时下降，但没有观察到采纳词元。启用前应复测。",
        ),
        "beneficial" => lang(
            "Median gain exceeded 3% and the lower bound exceeded 1×. Only for this warmed workload.",
            "加速倍数中位数超过 1.03× 且下界大于 1×，仅适用于本次预热后的任务。",
        ),
        "slower" => lang(
            "Median latency rose over 3% and the speedup upper bound was below 1×.",
            "耗时中位相对增幅超过 3%，加速倍数上界小于 1×。",
        ),
        "no_improvement" => lang(
            "The measured bounds fall inside the 3% practical margin.",
            "观测范围落在约 3% 的实际差异界限内。",
        ),
        _ => lang(
            "The observed bounds do not establish a repeatable practical difference.",
            "观测区间无法确认可重复的实际性能差异。",
        ),
    };
    if basis == "constraints_and_consistency" {
        for (key, note) in [
            (
                "en",
                " Matching text and stated constraints do not verify meaning.",
            ),
            ("zh", " 文本一致且满足显式约束，语义正确性仍未确认。"),
        ] {
            reason[key] = json!(format!(
                "{}{note}",
                reason[key].as_str().unwrap_or_default()
            ));
        }
    }
    out["conclusion"] = json!(conclusion);
    out["recommendation"] = json!(recommendation);
    out["quality_basis"] = json!(basis);
    out["evidence"] = reason;
    out["bound_method"] = json!(if out["speedup"]["ci95"].is_array() {
        "median_ci95"
    } else {
        "range"
    });
    out["break_even_pct"] = json!(break_even(rows));
}

// An observed bracket, not a fitted threshold. Require a replicated slow band
// below a replicated fast band, a single crossing and no intervening unknowns.
fn break_even(rows: &[&Value]) -> Option<[f64; 2]> {
    if rows.len() < 12 || rows[0]["parallel"] != 1 {
        return None;
    }
    let mut bins = BTreeMap::<u8, Vec<(f64, f64)>>::new();
    for r in rows {
        if !safe_quality(r) || !controls_observed(r) || risk(r) {
            continue;
        }
        if let (Some(x), Some(y)) = (reading(&r["acceptance_pct"]), positive(&r["speedup"])) {
            bins.entry(((x / 10.0).floor() as u8).min(9))
                .or_default()
                .push((x, y));
        }
    }
    let mut lower = None;
    let mut upper = None;
    for points in bins.values() {
        let stats = describe(points.iter().map(|&(_, y)| y), true);
        let slow = positive(&stats["ci95"][1])? < 1.0;
        let fast = positive(&stats["ci95"][0])? > 1.0;
        if slow && upper.is_none() {
            lower = points.iter().map(|&(x, _)| x).reduce(f64::max);
        } else if fast && lower.is_some() {
            if upper.is_none() {
                upper = points.iter().map(|&(x, _)| x).reduce(f64::min);
            }
        } else {
            return None;
        }
    }
    Some([lower?, upper?])
}

/// Chronological replay, not an automatic switch. Hold out later pairs and
/// choose using only the first three matched examples of the same workload.
/// Both fixed policies and the adaptive one use the same held-out requests.
/// The first chosen arm starts warm. Reload estimates use measured preload
/// times; missing or unmeasured switches stay null.
pub(super) fn policies(pairs: &[Value]) -> Value {
    let mut history = BTreeMap::<String, Vec<&Value>>::new();
    let mut previous = BTreeMap::new();
    let (mut n, mut on_choices, mut switches) = (0, 0, 0);
    let (mut on, mut off, mut adaptive) = (0.0, 0.0, 0.0);
    let mut cost = Some(0.0);
    let mut checked_pairs = 0;
    let mut choices = Vec::new();
    for p in pairs
        .iter()
        .filter(|p| p["parallel"] == 1 && p["started_ms"].is_i64())
    {
        let group = header(p);
        let examples = history.entry(group.to_string()).or_default();
        if examples.len() < 3 {
            examples.push(p);
            continue;
        }
        if examples.iter().any(|e| {
            e["ended_ms"]
                .as_i64()
                .is_none_or(|end| Some(end) > p["started_ms"].as_i64())
        }) {
            continue;
        }
        let choose_on = examples.iter().all(|r| {
            safe_quality(r)
                && controls_observed(r)
                && !risk(r)
                && positive(&r["speedup"]).is_some_and(|s| s > 1.0)
        }) && examples
            .iter()
            .any(|r| r["accepted"].as_u64().is_some_and(|n| n > 0))
            && median(examples.iter().filter_map(|r| positive(&r["speedup"])))
                .is_some_and(|s| s > MARGIN);
        let (Some(a), Some(b)) = (positive(&p["off_ms"]), positive(&p["on_ms"])) else {
            continue;
        };
        off += a;
        on += b;
        adaptive += if choose_on { b } else { a };
        on_choices += usize::from(choose_on);
        // Count quality coverage only after the choice. Filtering held-out
        // rows by a future outcome would leak information into the replay.
        checked_pairs += usize::from(safe_quality(p));
        n += 1;
        let context = json!([p["digest"], p["ctx"], p["params"], p["segment_id"]]).to_string();
        let switched = previous
            .insert(context, choose_on)
            .is_some_and(|prev| prev != choose_on);
        if switched {
            switches += 1;
            let duration = positive(
                &p[if choose_on {
                    "on_load_ms"
                } else {
                    "off_load_ms"
                }],
            );
            cost = cost.zip(duration).map(|(c, d)| c + d);
        }
        choices.push(json!({"pair":p["pair"], "on":choose_on, "switched":switched}));
    }
    if n == 0 {
        return Value::Null;
    }
    json!({
        "n":n,"checked_pairs":checked_pairs,"uncertain_pairs":n-checked_pairs,
        "training_pairs_per_stratum":3,"always_on_ms":on,"always_off_ms":off,
        "adaptive_ms":adaptive,"on_choices":on_choices,"switches":switches,
        "switch_cost_ms":cost,"adaptive_with_switch_ms":cost.map(|v| adaptive+v),
        "choices":choices
    })
}
