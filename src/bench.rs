use std::io::Write;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::Utc;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::time::sleep;

use crate::cli::{BenchArgs, ThinkMode, normalize_ollama_host};
use crate::models::FlightRecord;

struct PresetSpec {
    name: &'static str,
    prompt: String,
    default_max: u32,
}

fn build_preset(name: &str) -> Option<PresetSpec> {
    match name.trim().to_ascii_lowercase().as_str() {
        "sprint" => Some(PresetSpec {
            name: "sprint",
            prompt: "用一句话解释什么是量子纠缠。".to_string(),
            default_max: 128,
        }),
        "cruise" => Some(PresetSpec {
            name: "cruise",
            prompt: "请分步骤解释喷气式发动机的工作原理，大约 300 字。".to_string(),
            default_max: 512,
        }),
        "code" => Some(PresetSpec {
            name: "code",
            prompt: "写一个 Python 函数，判断字符串是否为回文（忽略大小写和标点），附带文档字符串和三个 pytest 测试。".to_string(),
            default_max: 400,
        }),
        "prefill" => {
            let body = (1..=14)
                .map(|i| {
                    format!(
                        "Section {i}. The development of the jet engine transformed aviation in the twentieth century. \
Early turbojets, built independently by Frank Whittle in Britain and Hans von Ohain in Germany, compressed incoming air, mixed it with fuel, \
and expanded the hot exhaust through a turbine that drove the compressor. Later turbofans added a large fan that moves extra air around the core, \
raising efficiency and lowering noise. Modern fighters pair afterburning turbofans with digital engine control, while airliners rely on high-bypass designs."
                    )
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            Some(PresetSpec {
                name: "prefill",
                prompt: format!("{body}\n\n请用一句中文概括以上所有段落。"),
                default_max: 64,
            })
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchRun {
    pub preset: String,
    pub iteration: usize,
    pub record: FlightRecord,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchSummary {
    pub model: String,
    pub ollama: String,
    pub cold: bool,
    pub runs: Vec<BenchRun>,
    pub mean_ttft_sec: Option<f64>,
    pub p50_tg_tps: Option<f64>,
    pub p95_tg_tps: Option<f64>,
    pub mean_tg_tps: Option<f64>,
    pub mean_pp_tps: Option<f64>,
}

pub async fn run_bench(args: BenchArgs) -> Result<()> {
    let base = normalize_ollama_host(&args.ollama);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(600))
        .build()?;

    let model = match args.model {
        Some(m) => m,
        None => auto_pick_model(&client, &base).await?,
    };

    let presets: Vec<PresetSpec> = if let Some(custom) = args.prompt {
        vec![PresetSpec {
            name: "custom",
            prompt: custom,
            default_max: 256,
        }]
    } else {
        args.presets.split(',').filter_map(build_preset).collect()
    };
    anyhow::ensure!(
        !presets.is_empty(),
        "no valid presets selected (valid: sprint, cruise, prefill, code)"
    );

    println!("╔══════════════════════════════════════════════════════════════════════════════╗");
    println!("║  ◆ OLLAMA HUD · AUTOMATED TEST FLIGHT BENCHMARK (Rust Native)               ║");
    println!("╚══════════════════════════════════════════════════════════════════════════════╝");
    println!(
        "  Model: {model}   Host: {base}   Cold: {}   Repeat: {}",
        args.cold, args.repeat
    );
    println!();

    let mut runs = Vec::new();
    for preset in &presets {
        let max_tok = args.max_tokens.unwrap_or(preset.default_max);
        for iter in 1..=args.repeat.max(1) {
            if args.cold {
                print!(
                    "  [{}/{} #{}] unloading for cold start...",
                    preset.name, model, iter
                );
                let _ = std::io::stdout().flush();
                unload_model(&client, &base, &model).await;
                println!(" done");
            }
            print!("  [{:<7} #{iter}] flying...", preset.name);
            let _ = std::io::stdout().flush();

            let rec = run_single_flight(
                &client,
                &base,
                &model,
                &preset.prompt,
                max_tok,
                args.ctx,
                args.think,
                args.cold,
            )
            .await?;

            println!(
                "  TTFT {:>5.2}s | PP {:>6.1} tok/s | TG {:>6.1} tok/s | Load {:>5.2}s | {}/{} tok",
                rec.ttft.unwrap_or(0.0),
                rec.pp_rate.unwrap_or(0.0),
                rec.tg_rate.unwrap_or(0.0),
                rec.load.unwrap_or(0.0),
                rec.prompt_tokens.unwrap_or(0),
                rec.decoded.unwrap_or(0),
            );
            runs.push(BenchRun {
                preset: preset.name.to_string(),
                iteration: iter,
                record: rec,
            });
        }
    }

    let tg_vals: Vec<f64> = runs.iter().filter_map(|r| r.record.tg_rate).collect();
    let pp_vals: Vec<f64> = runs.iter().filter_map(|r| r.record.pp_rate).collect();
    let ttft_vals: Vec<f64> = runs.iter().filter_map(|r| r.record.ttft).collect();

    let summary = BenchSummary {
        model: model.clone(),
        ollama: base,
        cold: args.cold,
        runs,
        mean_ttft_sec: mean(&ttft_vals),
        p50_tg_tps: percentile(&tg_vals, 50.0),
        p95_tg_tps: percentile(&tg_vals, 95.0),
        mean_tg_tps: mean(&tg_vals),
        mean_pp_tps: mean(&pp_vals),
    };

    println!();
    println!("  ─── SUMMARY ──────────────────────────────────────────────────────────────────");
    println!(
        "  Decode (TG): mean {:>6.2} tok/s · P50 {:>6.2} tok/s · P95 {:>6.2} tok/s",
        summary.mean_tg_tps.unwrap_or(0.0),
        summary.p50_tg_tps.unwrap_or(0.0),
        summary.p95_tg_tps.unwrap_or(0.0),
    );
    println!(
        "  Prefill (PP): mean {:>6.1} tok/s   |   Mean TTFT: {:.3}s",
        summary.mean_pp_tps.unwrap_or(0.0),
        summary.mean_ttft_sec.unwrap_or(0.0),
    );

    if let Some(json_path) = args.json {
        std::fs::write(&json_path, serde_json::to_string_pretty(&summary)?)?;
        println!("  Saved JSON report -> {}", json_path.display());
    }
    if let Some(csv_path) = args.csv {
        let mut csv = String::from(
            "preset,iteration,model,prompt_tokens,decoded_tokens,ttft_s,pp_tps,tg_tps,tpot_ms,load_s,total_s,cold\n",
        );
        for r in &summary.runs {
            let rec = &r.record;
            csv.push_str(&format!(
                "{},{},{},{},{},{:.4},{:.2},{:.2},{:.2},{:.4},{:.4},{}\n",
                r.preset,
                r.iteration,
                model,
                rec.prompt_tokens.unwrap_or(0),
                rec.decoded.unwrap_or(0),
                rec.ttft.unwrap_or(0.0),
                rec.pp_rate.unwrap_or(0.0),
                rec.tg_rate.unwrap_or(0.0),
                rec.tpot_ms.unwrap_or(0.0),
                rec.load.unwrap_or(0.0),
                rec.total.unwrap_or(0.0),
                rec.cold as u8
            ));
        }
        std::fs::write(&csv_path, csv)?;
        println!("  Saved CSV report  -> {}", csv_path.display());
    }

    Ok(())
}

async fn auto_pick_model(client: &reqwest::Client, base: &str) -> Result<String> {
    if let Ok(resp) = client.get(format!("{base}/api/ps")).send().await
        && let Ok(val) = resp.json::<Value>().await
        && let Some(name) = val.pointer("/models/0/name").and_then(|v| v.as_str())
    {
        return Ok(name.to_string());
    }
    let resp = client
        .get(format!("{base}/api/tags"))
        .send()
        .await
        .with_context(|| format!("could not connect to Ollama at {base}"))?;
    let val: Value = resp.json().await?;
    val.pointer("/models/0/name")
        .and_then(|v| v.as_str())
        .map(ToString::to_string)
        .context("no models installed in Ollama")
}

async fn unload_model(client: &reqwest::Client, base: &str, model: &str) {
    let _ = client
        .post(format!("{base}/api/generate"))
        .json(&json!({ "model": model, "keep_alive": 0 }))
        .send()
        .await;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(20) {
        if let Ok(resp) = client.get(format!("{base}/api/ps")).send().await
            && let Ok(val) = resp.json::<Value>().await
        {
            let still_loaded = val
                .get("models")
                .and_then(|v| v.as_array())
                .is_some_and(|arr| {
                    arr.iter()
                        .any(|m| m.get("name").and_then(|n| n.as_str()) == Some(model))
                });
            if !still_loaded {
                return;
            }
        }
        sleep(Duration::from_millis(300)).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_single_flight(
    client: &reqwest::Client,
    base: &str,
    model: &str,
    prompt: &str,
    max_tokens: u32,
    ctx: Option<u32>,
    think: ThinkMode,
    cold: bool,
) -> Result<FlightRecord> {
    let mut options = json!({ "num_predict": max_tokens });
    if let Some(c) = ctx {
        options["num_ctx"] = json!(c);
    }
    let mut body = json!({
        "model": model,
        "prompt": prompt,
        "stream": true,
        "options": options,
    });
    match think {
        ThinkMode::On => body["think"] = json!(true),
        ThinkMode::Off => body["think"] = json!(false),
        ThinkMode::Auto => {}
    }

    let start_wall = Utc::now().timestamp_millis();
    let t0 = Instant::now();
    let resp = client
        .post(format!("{base}/api/generate"))
        .json(&body)
        .send()
        .await
        .context("failed to reach Ollama /api/generate")?;
    anyhow::ensure!(
        resp.status().is_success(),
        "Ollama returned HTTP {}",
        resp.status()
    );

    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    let mut t_first: Option<Duration> = None;
    let mut final_chunk: Option<Value> = None;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk?;
        buf.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(idx) = buf.find('\n') {
            let line = buf[..idx].trim().to_string();
            buf.drain(..=idx);
            if line.is_empty() {
                continue;
            }
            let val: Value = serde_json::from_str(&line)?;
            if let Some(err) = val.get("error").and_then(|e| e.as_str()) {
                anyhow::bail!("Ollama error: {err}");
            }
            let piece_non_empty = val
                .get("response")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.is_empty())
                || val
                    .get("thinking")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.is_empty());
            if piece_non_empty && t_first.is_none() {
                t_first = Some(t0.elapsed());
            }
            if val.get("done").and_then(|v| v.as_bool()) == Some(true) {
                final_chunk = Some(val);
            }
        }
    }

    let f = final_chunk.context("stream ended without final stats chunk")?;
    let ns = 1_000_000_000.0;
    let prompt_tokens = f
        .get("prompt_eval_count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let decoded = f.get("eval_count").and_then(|v| v.as_u64()).unwrap_or(0);
    let pp_dur = f.get("prompt_eval_duration").and_then(|v| v.as_f64());
    let eval_dur = f.get("eval_duration").and_then(|v| v.as_f64());
    let load_dur = f.get("load_duration").and_then(|v| v.as_f64());
    let total_dur = f.get("total_duration").and_then(|v| v.as_f64());

    Ok(FlightRecord {
        start: start_wall,
        end: Some(Utc::now().timestamp_millis()),
        src: "test".to_string(),
        model: Some(model.to_string()),
        cold,
        think: Some(match think {
            ThinkMode::On => "on".into(),
            ThinkMode::Off => "off".into(),
            ThinkMode::Auto => "auto".into(),
        }),
        ctx: ctx.map(u64::from),
        prompt_tokens: Some(prompt_tokens),
        decoded: Some(decoded),
        ttft: t_first.map(|d| d.as_secs_f64()),
        pp_rate: pp_dur
            .filter(|&d| d > 0.0)
            .map(|d| prompt_tokens as f64 / (d / ns)),
        tg_rate: eval_dur
            .filter(|&d| d > 0.0)
            .map(|d| decoded as f64 / (d / ns)),
        tpot_ms: eval_dur
            .filter(|_| decoded > 0)
            .map(|d| (d / 1_000_000.0) / decoded as f64),
        load: load_dur.map(|d| d / ns),
        total: total_dur.map(|d| d / ns),
        cpu_j: None,
        gpu_j: None,
        energy_j: None,
        done_reason: f
            .get("done_reason")
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        truncated: false,
        trunc_checked: true,
    })
}

fn mean(vals: &[f64]) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    Some(vals.iter().sum::<f64>() / vals.len() as f64)
}

fn percentile(vals: &[f64], pct: f64) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    let mut sorted = vals.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let rank = ((pct / 100.0) * (sorted.len().saturating_sub(1) as f64)).round() as usize;
    sorted.get(rank).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_percentiles_accurately() {
        let data = vec![10.0, 20.0, 30.0, 40.0, 50.0];
        assert_eq!(mean(&data), Some(30.0));
        assert_eq!(percentile(&data, 50.0), Some(30.0));
        assert_eq!(percentile(&data, 95.0), Some(50.0));
    }
}
