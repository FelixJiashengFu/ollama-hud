use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::Utc;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::time::sleep;

use crate::cli::{BenchArgs, ThinkMode, parse_ollama_host};
use crate::generate::read_generate_stream;
use crate::models::FlightRecord;
use crate::request::Capture;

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
    let base = parse_ollama_host(&args.ollama)?;
    anyhow::ensure!(args.repeat > 0, "--repeat must be greater than zero");
    let presets = if let Some(custom) = args.prompt {
        vec![PresetSpec {
            name: "custom",
            prompt: custom,
            default_max: 256,
        }]
    } else {
        args.presets
            .split(',')
            .map(|name| {
                build_preset(name).with_context(|| {
                    format!("unknown preset {name:?} (choose sprint, cruise, prefill, or code)")
                })
            })
            .collect::<Result<Vec<_>>>()?
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(600))
        .build()?;
    let model = match args.model {
        Some(m) => m,
        None => auto_pick_model(&client, &base).await?,
    };
    let quantization = tag_quantization(&client, &base, &model).await;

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
        for iter in 1..=args.repeat {
            if args.cold {
                print!(
                    "  [{}/{} #{}] unloading for cold start...",
                    preset.name, model, iter
                );
                let _ = std::io::stdout().flush();
                tokio::time::timeout(
                    Duration::from_secs(20),
                    unload_model(&client, &base, &model),
                )
                .await
                .context("could not confirm the model was unloaded within 20 seconds")??;
                println!(" done");
            }
            print!("  [{:<7} #{iter}] flying...", preset.name);
            let _ = std::io::stdout().flush();

            let mut rec = run_single_flight(
                &client,
                &base,
                &model,
                &preset.prompt,
                max_tok,
                args.ctx,
                args.think,
                args.cold,
                args.log.as_deref(),
            )
            .await?;
            rec.quantization.clone_from(&quantization);

            println!(
                "  TTFT {:>5} s | PP {:>6} tok/s | TG {:>6} tok/s | Load {:>5} s | {}/{} tok",
                display_measurement(rec.ttft, 2),
                display_measurement(rec.pp_rate, 1),
                display_measurement(rec.tg_rate, 1),
                display_measurement(rec.load, 2),
                rec.prompt_tokens
                    .map_or_else(|| "—".into(), |n| n.to_string()),
                rec.decoded.map_or_else(|| "—".into(), |n| n.to_string()),
            );
            if let Some(d) = &rec.drafts {
                let counts = d
                    .accepted
                    .zip(d.generated)
                    .map_or_else(|| "N/A".to_owned(), |(a, g)| format!("{a}/{g}"));
                let pct = d
                    .acceptance
                    .map_or_else(|| "N/A".to_owned(), |r| format!("{:.2}%", 100.0 * r));
                println!(
                    "    Drafts {counts} accepted/proposed · {pct} · {} · {} · request {}",
                    d.status,
                    d.source,
                    rec.request_id.as_deref().unwrap_or("N/A")
                );
            }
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
        "  Decode (TG): mean {:>6} tok/s · P50 {:>6} tok/s · P95 {:>6} tok/s",
        display_measurement(summary.mean_tg_tps, 2),
        display_measurement(summary.p50_tg_tps, 2),
        display_measurement(summary.p95_tg_tps, 2),
    );
    println!(
        "  Prefill (PP): mean {:>6} tok/s   |   Mean TTFT: {} s",
        display_measurement(summary.mean_pp_tps, 1),
        display_measurement(summary.mean_ttft_sec, 3),
    );

    if let Some(json_path) = args.json {
        std::fs::write(&json_path, serde_json::to_string_pretty(&summary)?)?;
        println!("  Saved JSON report -> {}", json_path.display());
    }
    if let Some(csv_path) = args.csv {
        std::fs::write(&csv_path, bench_csv(&summary.runs))?;
        println!("  Saved CSV report  -> {}", csv_path.display());
    }

    Ok(())
}

fn bench_csv(runs: &[BenchRun]) -> String {
    fn field(s: Option<&str>) -> String {
        let Some(s) = s else { return String::new() };
        let prefix = if s.trim_start().starts_with(['=', '+', '-', '@']) {
            "'"
        } else {
            ""
        };
        format!("\"{prefix}{}\"", s.replace('"', "\"\""))
    }
    fn number(n: Option<impl ToString>) -> String {
        n.map(|n| n.to_string()).unwrap_or_default()
    }
    let mut csv = String::from(concat!(
        "preset,iteration,model,prompt_tokens,decoded_tokens,ttft_s,pp_tps,tg_tps,tpot_ms,load_s,total_s,cold,",
        "request_id,runner_port,task_id,slot_id,quantization,ctx,cached_tokens,prefill_ms,decode_ms,wall_ms,",
        "speculative,draft_status,draft_source,draft_confidence,draft_generated,draft_accepted,draft_rejected,",
        "acceptance_pct,rejection_pct,contribution_pct,verification_steps,mean_accepted_length,",
        "attempts,generated_sequences,accepted_sequences,draft_ms,accept_ms,done_reason,start_ms,end_ms\n"
    ));
    for r in runs {
        let rec = &r.record;
        let d = rec.drafts.as_ref();
        let pct = |n: Option<f64>| format_measurement(n.map(|x| x * 100.0), 6, "");
        let row = [
            r.preset.clone(),
            r.iteration.to_string(),
            field(rec.model.as_deref()),
            number(rec.prompt_tokens),
            number(rec.decoded),
            format_measurement(rec.ttft, 4, ""),
            format_measurement(rec.pp_rate, 2, ""),
            format_measurement(rec.tg_rate, 2, ""),
            format_measurement(rec.tpot_ms, 2, ""),
            format_measurement(rec.load, 4, ""),
            format_measurement(rec.total, 4, ""),
            u8::from(rec.cold).to_string(),
            field(rec.request_id.as_deref()),
            number(rec.port),
            number(d.and_then(|d| d.task_id)),
            number(d.and_then(|d| d.slot_id)),
            field(rec.quantization.as_deref()),
            number(rec.ctx),
            number(rec.cached),
            number(rec.prefill_ms),
            number(rec.decode_ms),
            number(rec.wall_ms),
            field(rec.speculative.as_deref()),
            field(d.map(|d| d.status.as_str())),
            field(d.map(|d| d.source.as_str())),
            field(d.map(|d| d.confidence.as_str())),
            number(d.and_then(|d| d.generated)),
            number(d.and_then(|d| d.accepted)),
            number(d.and_then(|d| d.rejected)),
            pct(d.and_then(|d| d.acceptance)),
            pct(d.and_then(|d| d.rejection)),
            pct(d.and_then(|d| d.contribution)),
            number(d.and_then(|d| d.verification_steps)),
            number(d.and_then(|d| d.mean_accepted_length)),
            number(d.and_then(|d| d.attempts)),
            number(d.and_then(|d| d.generated_sequences)),
            number(d.and_then(|d| d.accepted_sequences)),
            number(d.and_then(|d| d.draft_ms)),
            number(d.and_then(|d| d.accept_ms)),
            field(rec.done_reason.as_deref()),
            rec.start.to_string(),
            number(rec.end),
        ];
        csv.push_str(&row.join(","));
        csv.push('\n');
    }
    csv
}

async fn tag_quantization(client: &reqwest::Client, base: &str, model: &str) -> Option<String> {
    let tags = client
        .get(format!("{base}/api/tags"))
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<Value>()
        .await
        .ok()?;
    let latest = format!("{model}:latest");
    let entry = tags["models"].as_array()?.iter().find(|row| {
        row.get("name")
            .or_else(|| row.get("model"))
            .and_then(Value::as_str)
            .is_some_and(|s| s == model || s == latest)
    })?;
    entry
        .pointer("/details/quantization_level")?
        .as_str()
        .map(str::to_owned)
}

fn format_measurement(value: Option<f64>, decimals: usize, missing: &str) -> String {
    value.map_or_else(|| missing.into(), |v| format!("{v:.decimals$}"))
}

fn display_measurement(value: Option<f64>, decimals: usize) -> String {
    format_measurement(value, decimals, "—")
}

async fn auto_pick_model(client: &reqwest::Client, base: &str) -> Result<String> {
    if let Ok(resp) = client.get(format!("{base}/api/ps")).send().await
        && let Ok(resp) = resp.error_for_status()
        && let Ok(val) = resp.json::<Value>().await
        && let Some(name) = val.pointer("/models/0/name").and_then(|v| v.as_str())
    {
        return Ok(name.to_string());
    }
    let resp = client
        .get(format!("{base}/api/tags"))
        .send()
        .await
        .with_context(|| format!("could not connect to Ollama at {base}"))?
        .error_for_status()?;
    let val: Value = resp.json().await?;
    val.pointer("/models/0/name")
        .and_then(|v| v.as_str())
        .map(ToString::to_string)
        .context("no models installed in Ollama")
}

async fn unload_model(client: &reqwest::Client, base: &str, model: &str) -> Result<()> {
    client
        .post(format!("{base}/api/generate"))
        .json(&json!({ "model": model, "keep_alive": 0, "stream": false }))
        .send()
        .await?
        .error_for_status()
        .context("Ollama refused to unload the model")?;
    let canonical = if model
        .rsplit('/')
        .next()
        .is_some_and(|name| name.contains(':'))
    {
        model.to_owned()
    } else {
        format!("{model}:latest")
    };
    loop {
        let val = client
            .get(format!("{base}/api/ps"))
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?;
        let models = val
            .get("models")
            .and_then(Value::as_array)
            .context("Ollama /api/ps response has no model list")?;
        if !models.iter().any(|m| {
            m.get("name")
                .or_else(|| m.get("model"))
                .and_then(Value::as_str)
                .is_some_and(|name| name == model || name == canonical)
        }) {
            return Ok(());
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
    log: Option<&Path>,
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

    let capture = Capture::start(base, log, None);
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

    let (f, t_first) = read_generate_stream(resp.bytes_stream(), t0, |_| Ok(())).await?;
    let wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let end = Utc::now().timestamp_millis();
    let evidence = capture.finish_record(&f);
    let ns = 1_000_000_000.0;
    let prompt_tokens = f.get("prompt_eval_count").and_then(Value::as_u64);
    let cached = f.get("prompt_eval_cached_count").and_then(Value::as_u64);
    // Ollama's prompt_eval_count includes reused input. Only uncached
    // tokens constitute prefill work; an unknown cache count stays unknown.
    let processed = prompt_tokens
        .zip(cached)
        .and_then(|(n, c)| n.checked_sub(c));
    let decoded = f.get("eval_count").and_then(Value::as_u64);
    let pp_dur = f.get("prompt_eval_duration").and_then(|v| v.as_f64());
    let eval_dur = f.get("eval_duration").and_then(|v| v.as_f64());
    let load_dur = f.get("load_duration").and_then(|v| v.as_f64());
    let total_dur = f.get("total_duration").and_then(|v| v.as_f64());

    Ok(FlightRecord {
        start: start_wall,
        end: Some(end),
        request_id: Some(evidence.request_id),
        port: evidence.runner_port,
        speculative: evidence.speculative,
        drafts: Some(evidence.drafts),
        cached,
        prefill_ms: pp_dur.map(|n| n / 1_000_000.0),
        decode_ms: eval_dur.map(|n| n / 1_000_000.0),
        wall_ms: Some(wall_ms),
        src: "test".to_string(),
        model: Some(model.to_string()),
        cold,
        think: Some(match think {
            ThinkMode::On => "on".into(),
            ThinkMode::Off => "off".into(),
            ThinkMode::Auto => "auto".into(),
        }),
        ctx: ctx.map(u64::from),
        prompt_tokens,
        decoded,
        ttft: t_first.map(|d| d.as_secs_f64()),
        pp_rate: processed
            .zip(pp_dur)
            .filter(|&(_, d)| d > 0.0)
            .map(|(count, d)| count as f64 / (d / ns)),
        tg_rate: decoded
            .zip(eval_dur)
            .filter(|&(_, d)| d > 0.0)
            .map(|(count, d)| count as f64 / (d / ns)),
        tpot_ms: decoded
            .zip(eval_dur)
            .filter(|&(count, d)| count > 0 && d > 0.0)
            .map(|(count, d)| (d / 1_000_000.0) / count as f64),
        load: load_dur.filter(|&d| d >= 0.0).map(|d| d / ns),
        total: total_dur.filter(|&d| d >= 0.0).map(|d| d / ns),
        cpu_j: None,
        gpu_j: None,
        energy_j: None,
        done_reason: f
            .get("done_reason")
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        truncated: false,
        trunc_checked: false,
        ..Default::default()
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
