//! Schedule independent Generate requests for a single Ollama runner.
//! No prompt rewriting, answer memoization or cross-batch state.
use std::io::Read;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::{BatchArgs, BatchOrder, ThinkMode, parse_ollama_host};
use crate::generate::read_generate_stream;

pub(crate) const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BatchRequest {
    model: String,
    prompts: Vec<String>,
    #[serde(default)]
    order: BatchOrder,
    max_tokens: u32,
    ctx: Option<u32>,
    seed: Option<i32>,
    think: Option<Value>,
}

#[derive(Serialize)]
pub(crate) struct Item {
    index: usize,
    response: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    thinking: String,
    elapsed_ms: f64,
    ttft_ms: Option<f64>,
    prompt_tokens: Option<u64>,
    cached_tokens: Option<u64>,
    decoded: Option<u64>,
    prefill_ms: Option<f64>,
    decode_ms: Option<f64>,
    load_ms: Option<f64>,
    done_reason: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Summary {
    done: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    order: BatchOrder,
    reordered: bool,
    elapsed_ms: f64,
}

// Lexical order puts every set of strings with the same prefix in one
// contiguous range, including nested prefixes. Compare adjacent reuse in
// bytes, not tokens. Avoid changing order for small or already grouped jobs.
fn schedule(prompts: &[String], order: BatchOrder) -> Vec<usize> {
    let input: Vec<_> = (0..prompts.len()).collect();
    if order == BatchOrder::Input || prompts.len() < 3 {
        return input;
    }
    let mut grouped = input.clone();
    grouped.sort_by_key(|&i| &prompts[i]);
    let score = |ids: &[usize]| -> usize {
        ids.windows(2)
            .map(|pair| {
                prompts[pair[0]]
                    .bytes()
                    .zip(prompts[pair[1]].bytes())
                    .take_while(|(a, b)| a == b)
                    .count()
            })
            .sum()
    };
    if score(&grouped) >= score(&input) + 128 {
        grouped
    } else {
        input
    }
}

pub(crate) struct Batch {
    request: BatchRequest,
    pending: std::vec::IntoIter<usize>,
    reordered: bool,
    started: Instant,
    remaining_bytes: usize,
}

impl Batch {
    pub(crate) fn new(request: BatchRequest) -> Result<Self> {
        let started = Instant::now();
        ensure!(!request.model.trim().is_empty(), "model is required");
        ensure!(
            (1..=64).contains(&request.prompts.len()),
            "expected 1–64 prompts"
        );
        ensure!(
            request.prompts.iter().all(|s| !s.trim().is_empty()),
            "empty prompt"
        );
        ensure!(
            (1..=8192).contains(&request.max_tokens),
            "max_tokens must be 1–8192"
        );
        ensure!(
            request.ctx.is_none_or(|n| (1..=1_048_576).contains(&n)),
            "invalid ctx"
        );
        if let Some(think) = &request.think {
            ensure!(
                think.is_boolean() || matches!(think.as_str(), Some("low" | "medium" | "high")),
                "invalid think setting"
            );
        }
        let ids = schedule(&request.prompts, request.order);
        Ok(Self {
            reordered: !ids.is_sorted(),
            pending: ids.into_iter(),
            request,
            started,
            remaining_bytes: MAX_OUTPUT_BYTES,
        })
    }

    pub(crate) fn summary(&self) -> Summary {
        Summary {
            done: true,
            error: None,
            order: self.request.order,
            reordered: self.reordered,
            elapsed_ms: millis(self.started.elapsed()),
        }
    }

    pub(crate) async fn next(
        &mut self,
        client: &reqwest::Client,
        base: &str,
    ) -> Result<Option<Item>> {
        let Some(index) = self.pending.next() else {
            return Ok(None);
        };
        let item = self
            .generate(client, base, index)
            .await
            .with_context(|| format!("prompt #{}", index + 1))?;
        Ok(Some(item))
    }

    async fn generate(
        &mut self,
        client: &reqwest::Client,
        base: &str,
        index: usize,
    ) -> Result<Item> {
        let req = &self.request;
        let mut body = json!({
            "model": req.model,
            "prompt": req.prompts[index],
            "stream": true,
            "options": {"num_predict": req.max_tokens},
        });
        if let Some(ctx) = req.ctx {
            body["options"]["num_ctx"] = json!(ctx);
        }
        if let Some(seed) = req.seed {
            body["options"]["seed"] = json!(seed);
        }
        if let Some(think) = &req.think {
            body["think"] = think.clone();
        }
        let start = Instant::now();
        let res = client
            .post(format!("{base}/api/generate"))
            .json(&body)
            .timeout(Duration::from_secs(600))
            .send()
            .await?;
        ensure!(
            res.status().is_success(),
            "Ollama returned HTTP {}",
            res.status()
        );
        let mut response = String::new();
        let mut thinking = String::new();
        let (stats, first) = read_generate_stream(res.bytes_stream(), start, |chunk| {
            for (key, dest) in [("response", &mut response), ("thinking", &mut thinking)] {
                if let Some(s) = chunk[key].as_str() {
                    self.remaining_bytes = self
                        .remaining_bytes
                        .checked_sub(s.len())
                        .context("batch output exceeds 16 MiB")?;
                    dest.push_str(s);
                }
            }
            Ok(())
        })
        .await?;
        let duration = |key: &str| stats[key].as_u64().map(|ns| ns as f64 / 1e6);
        Ok(Item {
            index,
            response,
            thinking,
            elapsed_ms: millis(start.elapsed()),
            ttft_ms: first.map(millis),
            prompt_tokens: stats["prompt_eval_count"].as_u64(),
            cached_tokens: stats["prompt_eval_cached_count"].as_u64(),
            decoded: stats["eval_count"].as_u64(),
            prefill_ms: duration("prompt_eval_duration"),
            decode_ms: duration("eval_duration"),
            load_ms: duration("load_duration"),
            done_reason: stats["done_reason"].as_str().map(str::to_owned),
        })
    }
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

pub async fn run_batch(args: BatchArgs) -> Result<()> {
    let base = parse_ollama_host(&args.ollama)?;
    let mut input = Vec::new();
    std::fs::File::open(&args.input)
        .with_context(|| format!("cannot open {}", args.input.display()))?
        .take(MAX_INPUT_BYTES as u64 + 1)
        .read_to_end(&mut input)?;
    ensure!(input.len() <= MAX_INPUT_BYTES, "batch input exceeds 8 MiB");
    let mut batch = Batch::new(BatchRequest {
        model: args.model,
        prompts: serde_json::from_slice(&input)
            .context("expected a JSON array of prompt strings")?,
        order: args.order,
        max_tokens: args.max_tokens,
        ctx: args.ctx,
        seed: args.seed,
        think: match args.think {
            ThinkMode::Auto => None,
            ThinkMode::On => Some(json!(true)),
            ThinkMode::Off => Some(json!(false)),
        },
    })?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()?;
    let mut results = Vec::new();
    let failure = loop {
        match batch.next(&client, &base).await {
            Ok(Some(item)) => {
                eprintln!("Prompt #{} · {:.1} ms", item.index + 1, item.elapsed_ms);
                results.push(item);
            }
            Ok(None) => break None,
            Err(err) => break Some(err),
        }
    };
    results.sort_unstable_by_key(|item| item.index);
    #[derive(Serialize)]
    struct Report {
        summary: Summary,
        results: Vec<Item>,
    }
    let mut summary = batch.summary();
    if let Some(err) = &failure {
        summary.done = false;
        summary.error = Some(format!("{err:#}"));
    }
    let report = Report { summary, results };
    serde_json::to_writer_pretty(std::io::stdout().lock(), &report)?;
    println!();
    failure.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_marginal_and_already_grouped_work() {
        let short = ["b1", "a1", "b2", "a2"].map(str::to_string);
        assert_eq!(schedule(&short, BatchOrder::Prefix), [0, 1, 2, 3]);
        let grouped = ["b", "b", "a", "a"].map(|s| s.repeat(256));
        assert_eq!(schedule(&grouped, BatchOrder::Prefix), [0, 1, 2, 3]);
    }

    #[test]
    fn nested_prefixes_and_duplicates_retain_each_original_index() {
        let base = "天气记录".repeat(50);
        let prompts = ["east", "west", "east", "west"].map(|s| format!("{base}{}", s.repeat(50)));
        assert_eq!(schedule(&prompts, BatchOrder::Prefix), [0, 2, 1, 3]);
        assert_eq!(schedule(&prompts, BatchOrder::Input), [0, 1, 2, 3]);
    }
}
