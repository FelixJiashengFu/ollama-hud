//! A fixed, opt-in concurrency probe. No user prompts, logit changes, unloads,
//! automatic server reconfiguration, or persistent per-machine assumptions.
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::batch::{Batch, BatchRequest};
use crate::cli::{BatchOrder, ThinkMode, TuneArgs, parse_ollama_host};

const WIDTHS: [usize; 6] = [1, 2, 4, 4, 2, 1];
const TOPICS: [&str; 4] = ["ocean tides", "rainbows", "solar eclipses", "snowflakes"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TuneRequest {
    model: String,
    ctx: Option<u32>,
    think: Option<Value>,
}

impl TuneRequest {
    fn probe(&self, parallel: usize, warm: bool) -> Result<Batch> {
        let prompts = if warm {
            vec!["Name a planet.".into()]
        } else {
            TOPICS
                .iter()
                .map(|topic| format!("Explain {topic} in 200 words. Use simple examples."))
                .collect()
        };
        Batch::new(BatchRequest {
            model: self.model.clone(),
            ctx: self.ctx,
            think: self.think.clone(),
            prompts,
            order: BatchOrder::Input,
            seed: Some(42),
            max_tokens: if warm { 4 } else { 32 },
            parallel,
            merge_duplicates: false,
        })
    }
}

#[derive(Serialize)]
pub(crate) struct Trial {
    parallel: usize,
    round: usize,
    elapsed_ms: f64,
    decoded: u64,
    throughput_tps: f64,
    ttft_p50_ms: Option<f64>,
}

#[derive(Serialize)]
struct Profile {
    parallel: usize,
    throughput_tps: f64,
    ttft_p50_ms: Option<f64>,
}

// Prefer a smaller window when the difference is modest. A single unusually
// fast round cannot win: compare the slower throughput of the two passes.
fn recommend(profiles: &[Profile]) -> usize {
    let best = profiles
        .iter()
        .map(|p| p.throughput_tps)
        .fold(0.0, f64::max);
    profiles
        .iter()
        .filter(|p| p.throughput_tps >= best * 0.90)
        .map(|p| p.parallel)
        .min()
        .unwrap_or(1)
}

pub(crate) struct Calibration {
    request: TuneRequest,
    started: Instant,
    trials: Vec<Trial>,
}

impl Calibration {
    pub(crate) fn new(request: TuneRequest) -> Result<Self> {
        // Use the same validation as generation before returning an HTTP 200.
        request.probe(1, true)?;
        Ok(Self {
            request,
            started: Instant::now(),
            trials: Vec::new(),
        })
    }

    pub(crate) async fn next(
        &mut self,
        client: &reqwest::Client,
        base: &str,
    ) -> Result<Option<&Trial>> {
        let Some(&parallel) = WIDTHS.get(self.trials.len()) else {
            return Ok(None);
        };
        if self.trials.is_empty() {
            self.request
                .probe(1, true)?
                .next(client, base)
                .await
                .context("warmup failed")?;
        }
        let mut batch = self.request.probe(parallel, false)?;
        while batch.next(client, base).await?.is_some() {}
        let result = batch.summary();
        let decoded = result
            .decoded
            .context("Ollama did not report output token counts")?;
        let throughput_tps = result.throughput_tps.context("missing elapsed time")?;
        ensure!(
            decoded > 0 && throughput_tps.is_finite(),
            "no measurable output"
        );
        self.trials.push(Trial {
            parallel,
            round: self.trials.len() / 3 + 1,
            decoded,
            elapsed_ms: result.elapsed_ms,
            throughput_tps,
            ttft_p50_ms: result.ttft_p50_ms,
        });
        Ok(self.trials.last())
    }

    pub(crate) fn report(&self) -> Value {
        let profiles: Vec<_> = self
            .trials
            .iter()
            .take(3)
            .zip(self.trials.iter().rev())
            .map(|(a, b)| Profile {
                parallel: a.parallel,
                throughput_tps: a.throughput_tps.min(b.throughput_tps),
                ttft_p50_ms: a.ttft_p50_ms.zip(b.ttft_p50_ms).map(|(x, y)| x.max(y)),
            })
            .collect();
        json!({
            "done":true,
            "model":self.request.model,
            "ctx":self.request.ctx,
            "think":self.request.think,
            "elapsed_ms":self.started.elapsed().as_secs_f64()*1000.0,
            "recommended":recommend(&profiles),
            "profiles":profiles,
        })
    }
}

pub async fn run_tune(args: TuneArgs) -> Result<()> {
    let base = parse_ollama_host(&args.ollama)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()?;
    let mut tune = Calibration::new(TuneRequest {
        model: args.model,
        ctx: args.ctx,
        think: match args.think {
            ThinkMode::Auto => None,
            ThinkMode::On => Some(json!(true)),
            ThinkMode::Off => Some(json!(false)),
        },
    })?;
    while let Some(sample) = tune.next(&client, &base).await? {
        eprintln!(
            "Round {} · parallel {} · {:.1} tok/s",
            sample.round, sample.parallel, sample.throughput_tps
        );
    }
    let mut report = tune.report();
    report["trials"] = json!(tune.trials);
    serde_json::to_writer_pretty(std::io::stdout().lock(), &report)?;
    println!();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefer_smallest_window_within_ten_percent_of_best() {
        let profiles = |rates: [f64; 3]| {
            [1, 2, 4]
                .into_iter()
                .zip(rates)
                .map(|(parallel, throughput_tps)| Profile {
                    parallel,
                    throughput_tps,
                    ttft_p50_ms: None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(recommend(&profiles([90.0, 95.0, 100.0])), 1);
        assert_eq!(recommend(&profiles([70.0, 92.0, 100.0])), 2);
        assert_eq!(recommend(&profiles([50.0, 75.0, 100.0])), 4);
    }
}
