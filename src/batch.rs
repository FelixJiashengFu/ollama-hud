//! Bounded, cancellable inference. Duplicate reuse is opt-in and local to one batch.
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use futures_util::future::BoxFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::{BatchArgs, BatchOrder, ThinkMode, parse_ollama_host};
use crate::generate::read_generate_stream;
use crate::request::{Capture, RequestEvidence};
use crate::state::AppState;

pub(crate) const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BatchRequest {
    pub(crate) model: String,
    pub(crate) prompts: Vec<String>,
    #[serde(default)]
    pub(crate) order: BatchOrder,
    pub(crate) max_tokens: u32,
    pub(crate) ctx: Option<u32>,
    pub(crate) seed: Option<i32>,
    pub(crate) think: Option<Value>,
    #[serde(default = "serial")]
    pub(crate) parallel: usize,
    #[serde(default)]
    pub(crate) merge_duplicates: bool,
}

fn serial() -> usize {
    1
}

#[derive(Serialize, Default)]
pub(crate) struct Item {
    // A reused answer has no independent generation or draft evidence.
    #[serde(flatten)]
    evidence: Option<RequestEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ctx: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    started_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reused_from: Option<usize>,
    queue_ms: Option<f64>,
    index: usize,
    response: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    thinking: String,
    elapsed_ms: Option<f64>,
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
    pub(crate) elapsed_ms: f64,
    pub(crate) parallel: usize,
    generated: usize,
    reused: usize,
    pub(crate) decoded: Option<u64>,
    cached_tokens: Option<u64>,
    pub(crate) throughput_tps: Option<f64>,
    pub(crate) ttft_p50_ms: Option<f64>,
    ttft_p95_ms: Option<f64>,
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

struct Job {
    index: usize,
    copies: Vec<usize>,
}

fn plan(request: &BatchRequest, ids: Vec<usize>) -> VecDeque<Job> {
    let mut positions = HashMap::<&str, usize>::new();
    let mut jobs = VecDeque::<Job>::new();
    for index in ids {
        if request.merge_duplicates {
            let pos = *positions
                .entry(&request.prompts[index])
                .or_insert(jobs.len());
            if let Some(existing) = jobs.get_mut(pos) {
                existing.copies.push(index);
                continue;
            }
        }
        jobs.push_back(Job {
            index,
            copies: Vec::new(),
        });
    }
    jobs
}

// Reserve bytes for the original and every logical copy before buffering the
// chunk. All in-flight streams share one budget, independent of concurrency.
fn reserve(budget: &AtomicUsize, bytes: usize, multiplicity: usize) -> Result<()> {
    let charge = bytes.saturating_mul(multiplicity);
    let mut left = budget.load(Ordering::Relaxed);
    loop {
        let next = left
            .checked_sub(charge)
            .context("batch output exceeds 16 MiB")?;
        match budget.compare_exchange_weak(left, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Ok(()),
            Err(current) => left = current,
        }
    }
}

type Generation = BoxFuture<'static, Result<(Item, Vec<usize>)>>;

pub(crate) struct Batch {
    state: Option<Arc<AppState>>,
    log: Option<PathBuf>,
    capture: bool,
    request: Arc<BatchRequest>,
    pending: VecDeque<Job>,
    active: FuturesUnordered<Generation>,
    copies: VecDeque<Item>,
    reordered: bool,
    started: Instant,
    remaining_bytes: Arc<AtomicUsize>,
    generated: usize,
    reused: usize,
    decoded: Option<u64>,
    cached: Option<u64>,
    first_tokens: Vec<f64>,
}

fn percentile(sorted: &[f64], fraction: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (sorted.len() - 1) as f64 * fraction;
    let low = sorted[rank.floor() as usize];
    let high = sorted[rank.ceil() as usize];
    Some(low + (high - low) * rank.fract())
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
        ensure!((1..=8).contains(&request.parallel), "parallel must be 1–8");
        ensure!(
            !request.merge_duplicates || request.seed.is_some_and(|n| n >= 0),
            "merge_duplicates requires a nonnegative seed"
        );
        let ids = schedule(&request.prompts, request.order);
        Ok(Self {
            state: None,
            log: None,
            // The standalone calibration probe only consumes aggregate rates.
            capture: false,
            reordered: !ids.is_sorted(),
            pending: plan(&request, ids),
            request: Arc::new(request),
            started,
            remaining_bytes: Arc::new(AtomicUsize::new(MAX_OUTPUT_BYTES)),
            active: FuturesUnordered::new(),
            copies: VecDeque::new(),
            generated: 0,
            reused: 0,
            decoded: Some(0),
            cached: Some(0),
            first_tokens: Vec::new(),
        })
    }

    pub(crate) fn with_state(mut self, state: Arc<AppState>) -> Self {
        self.state = Some(state);
        self.capture = true;
        self
    }

    pub(crate) fn summary(&self) -> Summary {
        let elapsed_ms = millis(self.started.elapsed());
        let mut ttft = self.first_tokens.clone();
        ttft.sort_by(f64::total_cmp);
        Summary {
            done: true,
            error: None,
            order: self.request.order,
            reordered: self.reordered,
            elapsed_ms,
            parallel: self.request.parallel,
            generated: self.generated,
            reused: self.reused,
            decoded: self.decoded,
            cached_tokens: self.cached,
            throughput_tps: self
                .decoded
                .filter(|_| elapsed_ms > 0.0)
                .map(|n| n as f64 * 1000.0 / elapsed_ms),
            ttft_p50_ms: percentile(&ttft, 0.50),
            ttft_p95_ms: percentile(&ttft, 0.95),
        }
    }

    pub(crate) async fn next(
        &mut self,
        client: &reqwest::Client,
        base: &str,
    ) -> Result<Option<Item>> {
        if let Some(copy) = self.copies.pop_front() {
            self.reused += 1;
            return Ok(Some(copy));
        }
        // No detached tasks. Dropping this batch cancels all pending HTTP calls.
        while self.active.len() < self.request.parallel {
            let Some(job) = self.pending.pop_front() else {
                break;
            };
            let request = self.request.clone();
            let budget = self.remaining_bytes.clone();
            let client = client.clone();
            let base = base.to_owned();
            let log = self.log.clone();
            let state = self.state.clone();
            let capture = self.capture;
            let started = self.started;
            self.active.push(Box::pin(async move {
                let capture = capture.then(|| Capture::start(&base, log.as_deref(), state));
                let url = format!("{base}/api/generate");
                let item = generate(&request, &client, &url, &job, started, &budget, capture)
                    .await
                    .with_context(|| format!("prompt #{}", job.index + 1))?;
                Ok((item, job.copies))
            }));
        }
        let Some(completed) = self.active.next().await else {
            return Ok(None);
        };
        let (item, copies) = completed?;
        self.generated += 1;
        self.decoded = self
            .decoded
            .zip(item.decoded)
            .and_then(|(a, b)| a.checked_add(b));
        self.cached = self
            .cached
            .zip(item.cached_tokens)
            .and_then(|(a, b)| a.checked_add(b));
        if let Some(t) = item.ttft_ms {
            self.first_tokens.push(t);
        }
        self.copies.extend(copies.into_iter().map(|index| Item {
            index,
            reused_from: Some(item.index),
            response: item.response.clone(),
            thinking: item.thinking.clone(),
            done_reason: item.done_reason.clone(),
            ..Item::default()
        }));
        Ok(Some(item))
    }
}

async fn generate(
    req: &BatchRequest,
    client: &reqwest::Client,
    url: &str,
    job: &Job,
    started: Instant,
    budget: &AtomicUsize,
    capture: Option<Capture>,
) -> Result<Item> {
    let index = job.index;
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
    let started_ms = chrono::Utc::now().timestamp_millis();
    let start = Instant::now();
    let res = client
        .post(url)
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
                reserve(budget, s.len(), job.copies.len() + 1)?;
                dest.push_str(s);
            }
        }
        Ok(())
    })
    .await?;
    let duration = |key: &str| stats[key].as_u64().map(|ns| ns as f64 / 1e6);
    let elapsed_ms = millis(start.elapsed());
    Ok(Item {
        evidence: capture.map(|c| c.finish_record(&stats)),
        model: (req.model.len() <= 1024).then(|| req.model.clone()),
        ctx: req.ctx,
        started_ms: Some(started_ms),
        index,
        response,
        thinking,
        reused_from: None,
        queue_ms: Some(millis(start.duration_since(started))),
        elapsed_ms: Some(elapsed_ms),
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
        parallel: args.parallel,
        merge_duplicates: args.merge_duplicates,
        max_tokens: args.max_tokens,
        ctx: args.ctx,
        seed: args.seed,
        think: match args.think {
            ThinkMode::Auto => None,
            ThinkMode::On => Some(json!(true)),
            ThinkMode::Off => Some(json!(false)),
        },
    })?;
    batch.capture = true;
    batch.log = args.log;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()?;
    let mut results = Vec::new();
    let failure = loop {
        match batch.next(&client, &base).await {
            Ok(Some(item)) => {
                if let Some(from) = item.reused_from {
                    eprintln!("Prompt #{} · reused #{}", item.index + 1, from + 1);
                } else {
                    eprintln!(
                        "Prompt #{} · {:.1} ms",
                        item.index + 1,
                        item.elapsed_ms.unwrap_or_default()
                    );
                }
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
    fn bounds_shared_output_including_copies() {
        let bytes = AtomicUsize::new(30);
        reserve(&bytes, 6, 4).unwrap();
        assert!(reserve(&bytes, 7, 1).is_err());
        reserve(&bytes, 3, 2).unwrap();
        assert!(reserve(&bytes, 1, 1).is_err());
    }

    #[test]
    fn latency_quantiles_exclude_missing_readings() {
        assert_eq!(percentile(&[], 0.5), None);
        assert_eq!(percentile(&[3.0], 0.95), Some(3.0));
        assert_eq!(percentile(&[1.0, 3.0], 0.5), Some(2.0));
    }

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
