//! Per-task checks for the bundled synthetic workloads.
//! No model answer is ever passed to an interpreter or program.
use std::collections::HashSet;

use serde_json::{Value, json};

mod code;
mod edit;
mod json;

/// Fraction of overlapping four-character windows seen before, not a semantic
/// measure. A short or unbounded sample yields no reading.
fn repetition(text: &str) -> Option<f64> {
    let n = text.chars().count();
    if !(4..=32_768).contains(&n) {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let unique = chars.windows(4).collect::<HashSet<_>>().len();
    Some(100.0 * (n - 3 - unique) as f64 / (n - 3) as f64)
}

fn similarity(reference: &str, text: &str, distance: Option<usize>) -> Option<f64> {
    let denominator = reference.chars().count().max(text.chars().count());
    if denominator == 0 {
        return None;
    }
    distance.map(|n| 100.0 * (1.0 - n as f64 / denominator as f64))
}

fn contains_phrase(text: &str, phrase: &str) -> bool {
    if phrase.as_bytes().iter().all(u8::is_ascii_alphabetic) {
        return text
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w.eq_ignore_ascii_case(phrase));
    }
    if phrase.parse::<f64>().is_ok() {
        // A longer decimal (or a negated value) does not preserve the
        // specified reading just because it contains the same substring.
        return text.match_indices(phrase).any(|(i, s)| {
            !text[..i].ends_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '−' | '.'))
                && !text[i + s.len()..].starts_with(|c: char| c.is_ascii_digit())
        });
    }
    text.contains(phrase)
}

fn constraints(out: &mut Value, task: &Value, output: &str, n: u64) {
    let min = task["min_chars"].as_u64();
    let max = task["max_chars"].as_u64();
    let length_ok = (min.is_some() || max.is_some())
        .then(|| min.is_none_or(|m| n >= m) && max.is_none_or(|m| n <= m));
    let mut met = length_ok;
    out["length_ok"] = json!(length_ok);
    let words = output
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count() as u64;
    out["words"] = json!(words);
    let target_words = task["target_words"].as_u64().or_else(|| {
        (task["id"] == "free"
            && task["prompt"] == "Explain how planets form around a star, in 300 words.")
            .then_some(300)
    });
    if let Some(target) = target_words {
        out["target_words"] = json!(target);
        out["word_count_ok"] = json!(words == target);
        met = Some(met.unwrap_or(true) && words == target);
    }
    if let Some(items) = task["required_phrases"]
        .as_array()
        .filter(|v| !v.is_empty())
        && items
            .iter()
            .all(|x| x.as_str().is_some_and(|s| !s.is_empty()))
    {
        let found = items
            .iter()
            .filter_map(Value::as_str)
            .filter(|p| contains_phrase(output, p))
            .count();
        out["required_phrases"] = json!(items.len());
        out["found_phrases"] = json!(found);
        met = Some(met.unwrap_or(true) && found == items.len());
    }
    out["constraints_met"] = json!(met);
    // A word-count or keyword constraint cannot establish semantic correctness.
    out["validator"] = json!("constraints_only_v1");
}

fn line_ends(s: &str) -> impl Iterator<Item = (&str, bool)> {
    s.split('\n').map(|line| {
        let cr = line.ends_with('\r');
        (
            line.strip_suffix('\r')
                .unwrap_or(line)
                .trim_end_matches([' ', '\t']),
            cr,
        )
    })
}

pub fn validate(task: &Value, output: &str) -> Value {
    let kind = task["kind"].as_str().unwrap_or("unknown");
    let chars = output.chars().count() as u64;
    let mut result = json!({
        "kind": kind, "passed": null, "exact": null,
        "chars": chars, "bytes": output.len(), "repetition_pct": repetition(output),
        "prompt_repetition_pct": task["prompt"].as_str().and_then(repetition),
        "edit_distance": null, "cer_pct": null, "similarity_pct": null,
    });
    let expected = task["expected"].as_str();
    let reference = task["reference"].as_str().or(expected);
    if let Some(reference) = reference {
        let distance = edit::distance(reference, output);
        result["exact"] = json!(reference == output);
        result["edit_distance"] = json!(distance);
        result["distance_limited"] = json!(distance.is_none());
        result["similarity_pct"] = json!(similarity(reference, output, distance));
        let n = reference.chars().count();
        if n > 0 {
            result["cer_pct"] = json!(distance.map(|d| 100.0 * d as f64 / n as f64));
        }
    }
    match kind {
        "copy" | "edit" | "correction" | "markdown" | "mutate" => {
            result["validator"] = json!("exact_text_v1");
            if let Some(expected) = expected {
                result["passed"] = json!(output == expected);
                // Diagnostics only. Spaces before a line break can change
                // Markdown semantics. Preserve the strict task verdict.
                result["line_ends_match"] = json!(line_ends(output).eq(line_ends(expected)));
                if kind != "copy"
                    && let Some(source) = task["source"].as_str()
                {
                    edit::check(&mut result, source, expected, output);
                    if kind == "mutate" {
                        edit::mutation_rows(&mut result, source, expected, output);
                    }
                }
            }
        }
        "code" => code::check(&mut result, output),
        "json" => json::check(&mut result, task, output),
        _ => constraints(&mut result, task, output, chars),
    }
    if let Some(source) = task["source"].as_str() {
        if Some(source) == reference {
            result["source_similarity_pct"] = result["similarity_pct"].clone();
        } else if result.get("source_similarity_pct").is_none() {
            let d = edit::distance(source, output);
            result["source_similarity_pct"] = json!(similarity(source, output, d));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_copy_measures_unicode_without_whitespace_normalization() {
        let task = json!({"kind":"copy","expected":"你好"});
        let out = validate(&task, "你好\n");
        assert_eq!(out["chars"], 3);
        assert_eq!(out["bytes"], 7);
        assert_eq!(out["edit_distance"], 1);
        assert_eq!(out["cer_pct"], 50.0);
        assert_eq!(out["passed"], false);
        assert_eq!(validate(&task, "你好")["passed"], true);
        assert!(validate(&json!({"kind":"copy","expected":""}), "")["cer_pct"].is_null());
    }
    #[test]
    fn trailing_spaces_are_diagnosed_without_turning_into_passes() {
        let task = json!({"kind":"copy","expected":"alpha\nbeta"});
        let out = validate(&task, "alpha  \nbeta\t");
        assert_eq!(out["line_ends_match"], true);
        assert_eq!(out["passed"], false);
        assert_eq!(out["edit_distance"], 3);
        for text in [
            "alpha\nbeta\n",
            "alpha\r\nbeta",
            " alpha\nbeta",
            "alpha\n beta",
            "alpha\u{a0}\nbeta",
        ] {
            assert_eq!(validate(&task, text)["line_ends_match"], false);
        }
        assert!(line_ends("x \r\ny").eq(line_ends("x\r\ny")));
    }

    #[test]
    fn controlled_row_content_is_distinct_from_trailing_spaces() {
        let task = json!({"kind":"mutate","source":"Item 01: red\nItem 02: red\nItem 03: red",
            "expected":"Item 01: blue\nItem 02: red\nItem 03: red"});
        let q = validate(&task, "Item 01: blue  \nItem 02: red  \nItem 03: red");
        assert_eq!(q["correct_target_rows"], 1);
        assert_eq!(q["target_correct"], true);
        assert_eq!(q["unexpected_edits"], 4);
        assert_eq!(q["other_rows_changed"], 1);
        assert_eq!(q["applied_edits"], q["required_edits"]);
        assert_eq!(q["unchanged"], false);
        assert_eq!(q["passed"], false);
        let wrong = validate(&task, "Item 01: red\nItem 02: blue\nItem 03: red");
        assert_eq!(wrong["target_correct"], false);
        assert_eq!(wrong["other_rows_changed"], 1);
        let partial = validate(&task, "Item 01: blue\nItem 03: red");
        assert_eq!(partial["rows_aligned"], false);
        assert!(partial["target_correct"].is_null());
        assert!(partial["other_rows_changed"].is_null());
    }

    #[test]
    fn constraints_and_similarity_do_not_certify_free_writing() {
        let task =
            json!({"kind":"summary","required_phrases":["Fe"],"min_chars":3,"reference":"Fe Fe"});
        let out = validate(&task, "Fe Fe");
        assert_eq!(out["similarity_pct"], 100.0);
        assert_eq!(out["constraints_met"], true);
        assert!(out["passed"].is_null());
        assert_eq!(validate(&task, "Ni")["constraints_met"], false);
        assert_eq!(repetition("aaaaa"), Some(50.0));
        assert!(repetition("xxx").is_none());
        assert!(validate(&json!({"kind":"free"}), "text")["constraints_met"].is_null());
    }

    #[test]
    fn unknown_reference_is_not_a_zero_quality_score() {
        let out = validate(&json!({"kind":"copy"}), "answer");
        assert!(out["edit_distance"].is_null());
        assert!(out["passed"].is_null());
        assert!(out["exact"].is_null());
    }

    #[test]
    fn constraints_reject_substrings_and_track_the_public_word_target() {
        let task = json!({"kind":"summary","required_phrases":["12.4","12.6","pressure"]});
        assert_eq!(
            validate(&task, "Pressure with 12.4 mL and 12.6.")["constraints_met"],
            true
        );
        assert_eq!(
            validate(&task, "depressure and 112.4 vs 12.65")["found_phrases"],
            0
        );
        assert_eq!(
            validate(&task, "Pressure −12.4 and -12.6")["found_phrases"],
            1
        );
        let task = json!({"kind":"free","id":"free","prompt":"Explain how planets form around a star, in 300 words."});
        let short = validate(&task, "Planets form in disks.");
        assert_eq!(short["words"], 4);
        assert_eq!(short["word_count_ok"], false);
        assert_eq!(short["target_words"], 300);
        let length_only = validate(&task, &"disk ".repeat(300));
        assert_eq!(length_only["constraints_met"], true);
        assert!(length_only["passed"].is_null());
    }
}
