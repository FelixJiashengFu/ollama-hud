//! Versioned public fixtures. Never capture a user's free text for Lab runs.
use serde_json::{Value, json};
pub(super) const TASK_COUNT: usize = 33;

/// The first three prompts reproduce tests/perf_spec.py byte for byte.
/// Expected text is the full task, even when a benchmark deliberately caps generation.
pub fn catalog() -> Vec<Value> {
    let record = (1..=12)
        .map(|i| format!("Row {i}: current value = {}, verification complete. Store the value for comparison.",i*3))
        .collect::<Vec<_>>().join("\n");
    let corrected = "A calibration standard was measured twice. The first reading was 12.4 mL and the second reading was 12.6 mL. Report the arithmetic mean with one decimal place. Keep all three instrument records in the laboratory notebook.";
    let typo = corrected
        .replace("standard", "standrad")
        .replace("second", "seocnd");
    let code = "def adjust(x):\n    return x + x + x + 1";
    let md = "# Notebook\n\n## Calibration\n\n- Reference: distilled water\n- Temperature: 298 K\n- Replicates: three\n\n## Review\n\nRetain the original observations and report the mean and standard deviation in the final table.";
    let data = json!({"instrument":"Cedar","version":3,"calibration":{"units":"mL","points":[0,5,10,15],"method":"external"},"reviewed":false,"notes":"Keep the reference temperature constant."});
    let mut expected = data.clone();
    expected["version"] = json!(4);
    let mut tasks = vec![
        json!({"id":"copy","kind":"copy","source":record,"expected":record,"prompt":format!("Repeat the following text exactly, without any comments or edits:\n\n{record}")}),
        json!({"id":"edit","kind":"edit","source":record,"expected":record.replacen('3',"5",1),"target":"Row 1: current value = 5","prompt":format!("Rewrite the record below. Change ONLY the first occurrence of '3' to '5'. Return the full record.\n\n{record}")}),
        json!({"id":"correction","kind":"correction","source":typo,"expected":corrected,"target":"second reading","prompt":format!("Fix only the two misspelled words in this paragraph. Return exactly the corrected paragraph without commentary:\n\n{typo}")}),
        json!({"id":"code","kind":"code","source":code,"expected":"def adjust(x):\n    return x * 3 + 1","prompt":format!("Refactor this Python function by using multiplication for the repeated addition. Keep the signature and behavior. Return only the two lines of Python, no Markdown:\n\n{code}")}),
        json!({"id":"json","kind":"json","source":data,"expected":expected,"target":"version","prompt":format!("Change only version to 4 in this JSON. Preserve every other field. Return a JSON object without code fences or commentary.\n\n{data}")}),
        json!({"id":"markdown","kind":"markdown","source":md,"expected":md.replace("298 K","303 K"),"target":"303 K","prompt":format!("Replace only 298 K with 303 K. Return the complete original Markdown with that change, without code fences.\n\n{md}")}),
        json!({"id":"summary","kind":"summary","required_phrases":["12.4","12.6"],"max_chars":220,"min_chars":30,"prompt":format!("Summarize in one sentence of 30 to 220 characters, retaining both numerical readings.\n\n{corrected}")}),
        json!({"id":"translation","kind":"translation","min_chars":15,"max_chars":180,"required_phrases":["12.4","12.6"],"reference":"对校准标准样品进行了两次测量。第一次读数为 12.4 毫升，第二次读数为 12.6 毫升。","prompt":"Translate into Simplified Chinese using 15 to 180 characters. Retain the numbers. Return only the translation.\n\nA calibration standard was measured twice. The first reading was 12.4 mL and the second reading was 12.6 mL."}),
        json!({"id":"science","kind":"free","min_chars":100,"max_chars":600,"required_phrases":["temperature","pressure"],"prompt":"Write an original short scientific paragraph explaining the ideal gas law to a first-year student. Include the words temperature and pressure. Use 100 to 600 characters."}),
        json!({"id":"free","kind":"free","target_words":300,"prompt":"Explain how planets form around a star, in 300 words."}),
    ];
    // Controlled edit fraction counts designated rows, never proposed or accepted tokens.
    for pct in [0, 5, 10, 20, 40, 60, 80, 100] {
        let rows = |edits: i32| {
            (1..=20)
                .map(|i| {
                    let v = if i <= edits { "blue" } else { "red" };
                    format!("Item {i:02}: {v}")
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let n = pct / 5;
        let source = rows(0);
        tasks.push(json!({"id":format!("mutate_{pct}"),"kind":"mutate","edit_pct":pct,
            "source":source,"expected":rows(n),
            "prompt":format!("Return all 20 lines below in the same format. Change red to blue in exactly the first {n} lines. Leave the remaining lines unchanged. Output only the 20 lines.\n\n{source}")}));
    }
    // Hold the requested transformation and target object fixed while
    // varying actual prefill demand independently of the configured context.
    // Use different row IDs at each size to avoid a shared long prefix.
    for n in [0_u32, 48, 192, 384] {
        let mut prefix = format!(
            "Archive contains {n} unrelated measurements. Ignore the archive when editing the final JSON object.\n"
        );
        for i in 0..n {
            let id = n * 1000 + i;
            prefix.push_str(&format!("Log {id}: gauge {} kPa.\n", 90 + (id * 7) % 40));
        }
        let prompt = format!(
            "{prefix}\nChange only version to 4 in this JSON. Preserve every other field. Return a JSON object without code fences or commentary.\n\n{data}"
        );
        tasks.push(
            json!({"id":format!("prefix_{n}"),"kind":"json","prefix_rows":n,
            "source":data,"expected":expected,"target":"version","prompt":prompt}),
        );
    }
    // Pair each percentage with an explicitly specified line format. Keep
    // both fixture IDs, prompt hashes and the original strict expectations.
    let plain: Vec<_> = tasks.iter().filter(|t| t["kind"]=="mutate")
        .cloned().map(|mut t| {
            t["id"]=json!(format!("plain_{}",t["edit_pct"]));
            t["prompt"]=json!(format!("Use plain text only. Preserve exactly 20 lines with one LF between lines, no Markdown, no trailing spaces, and no final line break.\n{}",
                t["prompt"].as_str().unwrap()));
            t
        }).collect();
    tasks.extend(plain);
    // Retain the original copy/edit tasks for regression. These optional
    // control prompts add only an explicit plain-text formatting instruction.
    for id in ["copy", "edit"] {
        let mut strict = tasks
            .iter()
            .find(|t| t["id"] == id)
            .expect("built-in text fixture")
            .clone();
        let base = strict["prompt"].as_str().unwrap();
        let prompt = format!(
            "Use plain text only. Preserve exactly 12 lines with one LF between lines, no Markdown, no trailing spaces, and no final line break.\n{base}"
        );
        strict["id"] = json!(format!("strict_{id}"));
        strict["prompt"] = json!(prompt);
        tasks.push(strict);
    }
    // Preserve the original task and grade both prompts with the same
    // restricted interpreter. The control gives no implementation or answer.
    let mut strict_code = tasks
        .iter()
        .find(|t| t["id"] == "code")
        .expect("built-in code fixture")
        .clone();
    strict_code["id"] = json!("strict_code");
    strict_code["prompt"] = json!(format!(
        "Output a complete standalone function. The first line must be exactly def adjust(x): and the second line must be its indented return statement.\n{}",
        strict_code["prompt"].as_str().unwrap()
    ));
    tasks.push(strict_code);
    tasks
}

pub fn select(ids: &[String]) -> Vec<Value> {
    let tasks = catalog();
    ids.iter()
        .filter_map(|id| tasks.iter().find(|t| t["id"] == *id).cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixtures_define_controlled_edits() {
        let tasks = catalog();
        assert_eq!(tasks.len(), TASK_COUNT);
        for (j, i) in [0, 1, 3].into_iter().enumerate() {
            let strict = &tasks[tasks.len() - 3 + j];
            assert_eq!(strict["kind"], tasks[i]["kind"]);
            assert_eq!(
                strict["id"],
                format!("strict_{}", tasks[i]["id"].as_str().unwrap())
            );
            assert_eq!(strict["expected"], tasks[i]["expected"]);
            assert_eq!(strict["source"], tasks[i]["source"]);
            assert!(
                strict["prompt"]
                    .as_str()
                    .unwrap()
                    .ends_with(tasks[i]["prompt"].as_str().unwrap())
            );
        }
        for t in tasks.iter().filter(|t| t["kind"] == "mutate") {
            let n = t["expected"].as_str().unwrap().matches("blue").count();
            assert_eq!(n * 5, t["edit_pct"].as_u64().unwrap() as usize);
            if let Some(pct) = t["id"].as_str().unwrap().strip_prefix("plain_") {
                let base = tasks
                    .iter()
                    .find(|b| b["id"] == format!("mutate_{pct}"))
                    .unwrap();
                assert_eq!(base["expected"], t["expected"]);
                assert_eq!(base["source"], t["source"]);
                assert!(
                    t["prompt"]
                        .as_str()
                        .unwrap()
                        .ends_with(base["prompt"].as_str().unwrap())
                );
            }
        }
        let prefix: Vec<_> = tasks
            .iter()
            .filter(|t| t["prefix_rows"].is_number())
            .collect();
        assert_eq!(prefix.len(), 4);
        for rows in prefix.windows(2) {
            let a = rows[0]["prompt"].as_str().unwrap();
            let b = rows[1]["prompt"].as_str().unwrap();
            assert!(a.len() < b.len());
            assert_eq!(
                a.split_once("\n\n").unwrap().1,
                b.split_once("\n\n").unwrap().1
            );
            assert_eq!(rows[0]["expected"], rows[1]["expected"]);
            assert_eq!(
                rows[1]["prefix_rows"],
                b.lines().filter(|s| s.starts_with("Log ")).count()
            );
        }
    }
}
