//! Two local transports. Timing ends at the final streamed record, before
//! querying slots, sampling sensors, validation or writing to disk.
use super::{Config, fingerprint, now, quality};
use crate::generate::read_generate_stream;
use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub struct Completion {
    pub start: Instant,
    pub end: Instant,
    pub started_ms: i64,
    pub started_at: String,
    pub first: Option<Duration>,
    pub last: Value,
    pub output: String,
    pub received_tokens: u64,
}
pub struct Request<'a> {
    pub client: &'a reqwest::Client,
    pub url: &'a str,
    pub model: &'a Value,
    pub config: &'a Config,
    pub ctx: u32,
}

impl Request<'_> {
    fn body(&self, prompt: &str, tokens: u32) -> Value {
        let c = self.config;
        if c.backend == "llama-server" {
            // Deliberately limited to Qwen3 dense text models by Catalog::check.
            // Keep the exact serialized template versioned for reproduction.
            return json!({"prompt":qwen3(prompt),"n_predict":tokens,"temperature":c.temperature,
                "seed":c.seed,"stream":true,"cache_prompt":c.cache=="warm","return_tokens":true,
                "repeat_penalty":1.0, "top_k":20,"top_p":0.95,"min_p":0.});
        }
        let mut opts = json!({"num_ctx":self.ctx,"num_predict":tokens,"temperature":c.temperature,
            "num_batch":c.batch,"seed":c.seed,"repeat_penalty":1.0,"top_k":20,"top_p":0.95,"min_p":0.});
        if c.threads > 0 {
            opts["num_thread"] = json!(c.threads);
        }
        if c.gpu_layers >= 0 {
            opts["num_gpu"] = json!(c.gpu_layers);
        }
        let mut b = json!({"model":self.model["name"],"prompt":prompt,"stream":true,
            "keep_alive":format!("{}s",c.keep_alive_s),"options":opts});
        if self.model["thinking"] == true {
            b["think"] = json!(false);
        }
        b
    }
    pub async fn generate(&self, prompt: &str, tokens: u32) -> Result<Completion> {
        let native = self.config.backend == "llama-server";
        let route = if native {
            "/completion"
        } else {
            "/api/generate"
        };
        let req = self
            .client
            .post(format!("{}{route}", self.url))
            .json(&self.body(prompt, tokens));
        let mut output = String::new();
        let started_at = now();
        let started_ms = chrono::Utc::now().timestamp_millis();
        let start = Instant::now();
        let response = req.send().await.context("Generation connection failed")?;
        ensure!(
            response.status().is_success(),
            "Generation HTTP {}",
            response.status()
        );
        let mut received_tokens = 0;
        let (last, first) = if native {
            read_sse(response, start, &mut output, &mut received_tokens).await?
        } else {
            read_generate_stream(response.bytes_stream(), start, |v| {
                if v["thinking"].as_str().is_some_and(|s| !s.is_empty()) {
                    bail!("Backend emitted reasoning despite the non-thinking protocol");
                }
                output.push_str(v["response"].as_str().unwrap_or(""));
                ensure!(output.len() <= 262144, "Output too large");
                Ok(())
            })
            .await?
        };
        let end = Instant::now();
        let n = if native {
            &last["tokens_predicted"]
        } else {
            &last["eval_count"]
        };
        ensure!(
            n.as_u64().is_some_and(|n| n > 0) && first.is_some(),
            "No generated text or missing output count"
        );
        Ok(Completion {
            start,
            end,
            started_at,
            started_ms,
            first,
            last,
            output,
            received_tokens,
        })
    }
}

fn qwen3(prompt: &str) -> String {
    format!("<|im_start|>user\n{prompt}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")
}

async fn read_sse(
    response: reqwest::Response,
    start: Instant,
    output: &mut String,
    received: &mut u64,
) -> Result<(Value, Option<Duration>)> {
    let mut stream = response.bytes_stream();
    let mut buf = Vec::new();
    let mut first = None;
    while let Some(bytes) = stream.next().await {
        for part in bytes?.split_inclusive(|&b| b == b'\n') {
            ensure!(buf.len() + part.len() <= 2 * 1024 * 1024, "Event too large");
            buf.extend_from_slice(part);
            if !part.ends_with(b"\n") {
                continue;
            }
            let line = std::str::from_utf8(&buf)?.trim();
            if let Some(s) = line.strip_prefix("data:") {
                let v: Value = serde_json::from_str(s.trim())?;
                ensure!(
                    v.get("error").is_none(),
                    "Runner reported a streaming error"
                );
                let text = v["content"].as_str().unwrap_or("");
                if first.is_none() && !text.is_empty() {
                    first = Some(start.elapsed());
                }
                output.push_str(text);
                *received += v["tokens"].as_array().map_or(0, |a| a.len() as u64);
                ensure!(output.len() <= 262144, "Output too large");
                if v["stop"] == true {
                    return Ok((v, first));
                }
            }
            buf.clear();
        }
    }
    bail!("Missing terminal completion event")
}

fn rate(tokens: Option<u64>, ms: Option<f64>) -> Option<f64> {
    tokens
        .zip(ms)
        .filter(|(_, ms)| *ms > 0.)
        .map(|(n, t)| 1000. * n as f64 / t)
}

impl Completion {
    pub fn count(&self) -> Option<u64> {
        self.last["eval_count"]
            .as_u64()
            .or_else(|| self.last["tokens_predicted"].as_u64())
    }

    pub fn annotate(&self, row: &mut Value, task: &Value, c: &Config) {
        let v = &self.last;
        let t = &v["timings"];
        let native = c.backend == "llama-server";
        let ns = |k: &str| v[k].as_f64().map(|n| n / 1_000_000.);
        let cached = v["prompt_eval_cached_count"]
            .as_u64()
            .or_else(|| t["cache_n"].as_u64());
        let input = v["prompt_eval_count"]
            .as_u64()
            .or_else(|| v["tokens_evaluated"].as_u64());
        let processed = t["prompt_n"]
            .as_u64()
            .or_else(|| input?.checked_sub(cached?));
        let decoded = self.count();
        let pp = ns("prompt_eval_duration").or_else(|| t["prompt_ms"].as_f64());
        let tg = ns("eval_duration").or_else(|| t["predicted_ms"].as_f64());
        let total = ns("total_duration");
        let wall = (self.end - self.start).as_secs_f64();
        let ctx = row["ctx"].as_u64().unwrap_or(0);
        let actual = row["observed"]["slot_context"].as_u64().unwrap_or(ctx);
        let shifted = v["truncated"] == true
            || input
                .zip(decoded)
                .is_some_and(|(a, b)| a.saturating_add(b) > actual);
        let demand = input.zip(decoded).and_then(|(a, b)| a.checked_add(b));
        let remaining = demand.filter(|_| !shifted).and_then(|n| ctx.checked_sub(n));
        let output_hash = fingerprint(self.output.as_bytes());
        let quality = quality::validate(task, &self.output);
        let data = json!({
            "started_at":self.started_at,"started_ms":self.started_ms,"status":"ok",
            "wall_ms":wall*1e3,"ttft_ms":self.first.map(|d|d.as_secs_f64()*1e3),
            "prefill_ms":pp,"decode_ms":tg,"server_ms":total,"request_load_ms":ns("load_duration"),
            "prompt_tokens":input,"cached_tokens":cached,"processed_tokens":processed,"decoded":decoded,
            "decode_tps":rate(decoded,tg),"prefill_tps":rate(processed,pp),
            "chars_per_s":self.output.chars().count() as f64/wall,"bytes_per_s":self.output.len() as f64/wall,
            "output_hash":output_hash,"quality":quality,"context_demand":demand,
            "remaining_tokens":remaining,"context_shifted":shifted,
            "done_reason":if native{&v["stop_type"]}else{&v["done_reason"]},
            "limit_reached":v["done_reason"]=="length"||v["stop_type"]=="limit",
            "raw_timings":if native{t.clone()}else{json!({"eval_duration":v["eval_duration"],"prompt_eval_duration":v["prompt_eval_duration"],
                "load_duration":v["load_duration"],"total_duration":v["total_duration"]})}
        });
        row.as_object_mut()
            .unwrap()
            .extend(data.as_object().unwrap().clone());
        if c.save_outputs {
            row["output"] = json!(self.output);
        }
        if shifted {
            row["verified"] = json!(false);
            row["error"] = json!("Context shifted or input truncated");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_tokens_are_not_prefill_work() {
        let mut row = json!({"ctx":512});
        let start = Instant::now();
        let v = Completion {
            start,
            end: start + Duration::from_millis(100),
            started_ms: 1,
            started_at: now(),
            first: Some(Duration::from_millis(10)),
            last: json!({
            "eval_count":2,"prompt_eval_count":28,"prompt_eval_cached_count":18,"prompt_eval_duration":5000000,"eval_duration":20000000}),
            output: "两字".into(),
            received_tokens: 0,
        };
        v.annotate(&mut row, &json!({"kind":"free"}), &Config::default());
        assert_eq!(row["prefill_tps"], 2000.0);
        assert_eq!(row["decode_tps"], 100.0);
        assert_eq!(row["remaining_tokens"], 482);
        assert!(row.get("output").is_none());
        assert_eq!(row["chars_per_s"], 20.);
        assert_eq!(row["bytes_per_s"], 60.);
        row["ctx"] = json!(20);
        row["observed"] = json!({"slot_context":512});
        v.annotate(&mut row, &json!({"kind":"free"}), &Config::default());
        assert_eq!(row["context_shifted"], false);
        assert!(row["remaining_tokens"].is_null());
    }
}
