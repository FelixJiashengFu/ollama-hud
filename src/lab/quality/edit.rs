//! Minimum edit scripts in Unicode scalar values. Match substitutions first
//! on ties so the attribution of local edits is reproducible.
use std::collections::BTreeSet;

use serde_json::{Value, json};

// A surprising model reply cannot turn an otherwise cheap benchmark into an
// unbounded distance matrix. Exact matching remains available above this cap.
const MAX_CELLS: usize = 2_000_000;
const MAX_CHARS: usize = 16_384;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Op {
    Replace(char),
    Delete,
    Insert(usize, char),
}

type Script = BTreeSet<(usize, Op)>;

fn script(a: &str, b: &str) -> Option<Script> {
    if a == b {
        return Some(Script::new());
    }
    if a.chars().count().max(b.chars().count()) > MAX_CHARS {
        return None;
    }
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let skip = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let a = &a[skip..];
    let b = &b[skip..];
    let trim = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (mut i, mut j) = (a.len() - trim, b.len() - trim);
    let cols = j + 1;
    let cells = (i + 1) * cols;
    if cells > MAX_CELLS {
        return None;
    }
    let at = |r: usize, c: usize| r * cols + c;
    let mut d = vec![0u16; cells];
    for y in 0..=i {
        d[at(y, 0)] = y as u16;
    }
    for x in 0..=j {
        d[at(0, x)] = x as u16;
    }
    for y in 1..=i {
        for x in 1..=j {
            let sub = d[at(y - 1, x - 1)] + u16::from(a[y - 1] != b[x - 1]);
            d[at(y, x)] = sub.min(1 + d[at(y - 1, x)].min(d[at(y, x - 1)]));
        }
    }
    let mut edits = Script::new();
    let mut inserted = 0;
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && d[at(i, j)] == d[at(i - 1, j - 1)] + u16::from(a[i - 1] != b[j - 1]) {
            i -= 1;
            j -= 1;
            inserted = 0;
            if a[i] != b[j] {
                edits.insert((skip + i, Op::Replace(b[j])));
            }
        } else if i > 0 && d[at(i, j)] == d[at(i - 1, j)] + 1 {
            i -= 1;
            inserted = 0;
            edits.insert((skip + i, Op::Delete));
        } else {
            j -= 1;
            edits.insert((skip + i, Op::Insert(inserted, b[j])));
            inserted += 1;
        }
    }
    Some(edits)
}

pub(super) fn distance(expected: &str, text: &str) -> Option<usize> {
    script(expected, text).map(|s| s.len())
}

pub(super) fn check(out: &mut Value, source: &str, expected: &str, text: &str) {
    let observed = script(source, text);
    out["source_similarity_pct"] = json!(super::similarity(
        source,
        text,
        observed.as_ref().map(Script::len)
    ));
    if let (Some(required), Some(actual)) = (script(source, expected), observed) {
        // The cheapest character alignment for "red" -> "blue  " can use
        // the new spaces to replace characters from the source. When the
        // full expected content is present and neither reference contains
        // trailing whitespace, separate the content edit from formatting.
        let no_padding = |s: &str| !s.split('\n').any(|l| l.ends_with([' ', '\t', '\r']));
        if out["line_ends_match"] == true
            && out["exact"] == false
            && no_padding(source)
            && no_padding(expected)
            && let Some(extra) = out["edit_distance"].as_u64()
        {
            out["edit_attribution"] = json!("content_then_line_ends_v2");
            out["required_edits"] = json!(required.len());
            out["applied_edits"] = json!(required.len());
            out["unexpected_edits"] = json!(extra);
            out["target_correct"] = json!((!required.is_empty()).then_some(true));
            out["unchanged"] = json!(false);
            return;
        }
        out["edit_attribution"] = json!("character_script_v1");
        let matched = actual.intersection(&required).count();
        out["required_edits"] = json!(required.len());
        out["applied_edits"] = json!(matched);
        out["unexpected_edits"] = json!(actual.len() - matched);
        out["target_correct"] = json!((!required.is_empty()).then_some(matched == required.len()));
        out["unchanged"] = json!(matched == actual.len());
    } else {
        out["distance_limited"] = json!(true);
    }
}

/// The controlled edit task names rows, so also test each named value
/// directly instead of inferring value changes from character operations.
pub(super) fn mutation_rows(out: &mut Value, source: &str, expected: &str, text: &str) {
    let before: Vec<_> = source.split('\n').collect();
    let target: Vec<_> = expected.split('\n').collect();
    if before.len() != target.len() {
        return;
    }
    let changed = before.iter().zip(&target).filter(|(a, b)| a != b).count();
    out["requested_rows"] = json!(changed);
    let mut lines = text.split('\n');
    let mut correct = 0;
    let mut extra = 0;
    let mut ids_match = true;
    for (original, goal) in before.iter().zip(&target) {
        let Some(line) = lines.next() else {
            ids_match = false;
            break;
        };
        if line.split_once(": ").map(|x| x.0) != original.split_once(": ").map(|x| x.0) {
            ids_match = false;
            break;
        }
        if original != goal {
            correct += usize::from(line.trim_end_matches([' ', '\t']) == *goal);
        } else if line != *original {
            extra += 1;
        }
    }
    let aligned = ids_match && lines.next().is_none();
    out["rows_aligned"] = json!(aligned);
    out["correct_target_rows"] = json!(aligned.then_some(correct));
    out["other_rows_changed"] = json!(aligned.then_some(extra));
    out["target_correct"] = json!((aligned && changed != 0).then_some(correct == changed));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_characters_and_bounds_large_inputs() {
        assert_eq!(distance("kitten", "sitting"), Some(3));
        assert_eq!(distance("茶叶", "茶壶🍵"), Some(2));
        assert_eq!(distance("", "你好"), Some(2));
        assert_eq!(distance(&"a".repeat(2_000), &"b".repeat(2_000)), None);
        assert_eq!(distance(&"a".repeat(2_000), &"a".repeat(2_001)), Some(1));
    }

    #[test]
    fn counts_edits_separately_from_unrequested_changes() {
        let mut out = json!({});
        check(
            &mut out,
            "T 15 K ; x = 2",
            "T 16 K ; x = 2",
            "T 16 K ; x = 3",
        );
        assert_eq!(out["target_correct"], true);
        assert_eq!(out["unchanged"], false);
        assert_eq!(out["unexpected_edits"], 1);
        check(&mut out, "pH 1", "pH 8", "pH 1");
        assert_eq!(out["target_correct"], false);
        assert_eq!(out["unchanged"], true);
        assert_eq!(out["unexpected_edits"], 0);
    }
}
