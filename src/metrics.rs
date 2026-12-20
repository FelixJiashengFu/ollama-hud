use std::fmt::Write;

use crate::models::{RunnerView, Snapshot};

fn esc_label(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// A bounded sliding window, never a cumulative counter. Per-task IDs and
/// user-controlled strings would cause unbounded Prometheus cardinality.
fn render_draft_window(out: &mut String, runner: &RunnerView) {
    if matches!(
        runner.draft_status.as_deref(),
        Some("ambiguous" | "unavailable")
    ) {
        return;
    }
    let mut completed = 0;
    let mut measured = 0;
    let mut zero = 0;
    let mut generated: u128 = 0;
    let mut accepted: u128 = 0;
    for task in runner.recent_tasks.iter().take(12) {
        if task.port != runner.port || task.final_tokens.is_none() || task.cancelled == Some(true) {
            continue;
        }
        completed += 1;
        let Some(d) = task.drafts.as_ref().filter(|d| d.status == "measured") else {
            continue;
        };
        let Some((g, a)) = d.generated.zip(d.accepted).filter(|(g, a)| a <= g) else {
            continue;
        };
        if d.task_id.is_some_and(|id| id != task.id)
            || d.port.is_some_and(|p| p != task.port)
            || d.slot_id.zip(task.slot_id).is_some_and(|(a, b)| a != b)
        {
            continue;
        }
        measured += 1;
        if g == 0 {
            zero += 1;
        }
        generated += u128::from(g);
        accepted += u128::from(a);
    }
    if completed == 0 {
        return;
    }
    let mut gauge = |suffix: &str, description: &str, value: String| {
        let name = format!("ollama_hud_recent_draft_{suffix}");
        let _ = writeln!(
            out,
            "# HELP {name} {description} Active runner's last 12 observed tasks, completed and not cancelled."
        );
        let _ = writeln!(out, "# TYPE {name} gauge");
        let _ = writeln!(out, "{name} {value}");
    };
    gauge(
        "requests",
        "Completed requests in the window.",
        completed.to_string(),
    );
    gauge(
        "measured_requests",
        "Requests with valid per-task counters.",
        measured.to_string(),
    );
    if measured == 0 {
        return;
    }
    gauge(
        "zero_requests",
        "Measured requests reporting zero proposals.",
        zero.to_string(),
    );
    gauge(
        "proposed_tokens",
        "Measured draft tokens proposed.",
        generated.to_string(),
    );
    gauge(
        "accepted_tokens",
        "Measured draft tokens accepted.",
        accepted.to_string(),
    );
    gauge(
        "rejected_tokens",
        "Proposals minus accepted tokens.",
        (generated - accepted).to_string(),
    );
    if generated > 0 {
        gauge(
            "acceptance_ratio",
            "Accepted divided by proposed tokens, weighted by proposals.",
            format!("{:.8}", accepted as f64 / generated as f64),
        );
    }
}

/// Renders the current cockpit snapshot in Prometheus text exposition format.
pub fn render_prometheus(snap: &Snapshot) -> String {
    let mut out = String::with_capacity(4096);

    let _ = writeln!(
        out,
        "# HELP ollama_hud_up Whether Ollama is reachable in the current live or recorded snapshot."
    );
    let _ = writeln!(out, "# TYPE ollama_hud_up gauge");
    let _ = writeln!(out, "ollama_hud_up {}", if snap.link.ok { 1 } else { 0 });
    let _ = writeln!(
        out,
        "# HELP ollama_hud_replay Whether metrics originate from a replay."
    );
    let _ = writeln!(out, "# TYPE ollama_hud_replay gauge");
    let replay = snap.engine.as_ref().is_some_and(|engine| engine.replay);
    let _ = writeln!(out, "ollama_hud_replay {}", u8::from(replay));

    let _ = writeln!(
        out,
        "# HELP ollama_hud_models_loaded Number of models currently loaded in Ollama."
    );
    let _ = writeln!(out, "# TYPE ollama_hud_models_loaded gauge");
    let _ = writeln!(out, "ollama_hud_models_loaded {}", snap.models.len());

    let active_runner = snap
        .active_pid
        .and_then(|pid| snap.runners.iter().find(|r| r.pid == pid))
        .or_else(|| snap.runners.iter().find(|r| r.processing))
        .or_else(|| snap.runners.first());

    let decode_tps = active_runner
        .filter(|r| r.processing)
        .map(|r| r.rate)
        .unwrap_or(0.0);
    let peak_tps = active_runner.map(|r| r.peak).unwrap_or(0.0);

    let _ = writeln!(
        out,
        "# HELP ollama_hud_decode_tokens_per_second Live token decode throughput."
    );
    let _ = writeln!(out, "# TYPE ollama_hud_decode_tokens_per_second gauge");
    let _ = writeln!(out, "ollama_hud_decode_tokens_per_second {decode_tps:.3}");

    let _ = writeln!(
        out,
        "# HELP ollama_hud_peak_tokens_per_second Peak observed decode throughput for the active runner."
    );
    let _ = writeln!(out, "# TYPE ollama_hud_peak_tokens_per_second gauge");
    let _ = writeln!(out, "ollama_hud_peak_tokens_per_second {peak_tps:.3}");

    if let Some(r) = active_runner {
        render_draft_window(&mut out, r);
        let _ = writeln!(
            out,
            "# HELP ollama_hud_context_used_tokens Tokens reported in the active slot prompt, not physical KV cache allocation."
        );
        let _ = writeln!(out, "# TYPE ollama_hud_context_used_tokens gauge");
        let _ = writeln!(out, "ollama_hud_context_used_tokens {}", r.ctx_used);

        if let Some(n_ctx) = r.n_ctx {
            let _ = writeln!(
                out,
                "# HELP ollama_hud_context_limit_tokens Active context window limit."
            );
            let _ = writeln!(out, "# TYPE ollama_hud_context_limit_tokens gauge");
            let _ = writeln!(out, "ollama_hud_context_limit_tokens {n_ctx}");
        }

        if let Some(load) = &r.load {
            if let Some(lg) = load.layers_gpu {
                let _ = writeln!(
                    out,
                    "# HELP ollama_hud_layers_gpu Number of model layers offloaded to GPU."
                );
                let _ = writeln!(out, "# TYPE ollama_hud_layers_gpu gauge");
                let _ = writeln!(out, "ollama_hud_layers_gpu {lg}");
            }
            if let Some(lt) = load.layers_total {
                let _ = writeln!(
                    out,
                    "# HELP ollama_hud_layers_total Total model layers (including output layer)."
                );
                let _ = writeln!(out, "# TYPE ollama_hud_layers_total gauge");
                let _ = writeln!(out, "ollama_hud_layers_total {lt}");
            }
        }
    }

    if !snap.gpus.is_empty() {
        let _ = writeln!(
            out,
            "# HELP ollama_hud_gpu_utilization_percent GPU compute utilization percentage."
        );
        let _ = writeln!(out, "# TYPE ollama_hud_gpu_utilization_percent gauge");
        let _ = writeln!(
            out,
            "# HELP ollama_hud_gpu_memory_used_mib GPU VRAM currently allocated in MiB."
        );
        let _ = writeln!(out, "# TYPE ollama_hud_gpu_memory_used_mib gauge");
        let _ = writeln!(
            out,
            "# HELP ollama_hud_gpu_memory_total_mib GPU total VRAM in MiB."
        );
        let _ = writeln!(out, "# TYPE ollama_hud_gpu_memory_total_mib gauge");
        let _ = writeln!(
            out,
            "# HELP ollama_hud_gpu_temperature_celsius GPU temperature in Celsius."
        );
        let _ = writeln!(out, "# TYPE ollama_hud_gpu_temperature_celsius gauge");
        let _ = writeln!(
            out,
            "# HELP ollama_hud_gpu_power_watts GPU board power draw in Watts."
        );
        let _ = writeln!(out, "# TYPE ollama_hud_gpu_power_watts gauge");

        for g in &snap.gpus {
            let name = esc_label(g.name.as_deref().unwrap_or("unknown"));
            let labels = format!("gpu=\"{}\",name=\"{name}\"", g.index);
            if let Some(u) = g.util {
                let _ = writeln!(out, "ollama_hud_gpu_utilization_percent{{{labels}}} {u:.2}");
            }
            if let Some(m) = g.mem_used {
                let _ = writeln!(out, "ollama_hud_gpu_memory_used_mib{{{labels}}} {m:.2}");
            }
            if let Some(m) = g.mem_total {
                let _ = writeln!(out, "ollama_hud_gpu_memory_total_mib{{{labels}}} {m:.2}");
            }
            if let Some(t) = g.temp {
                let _ = writeln!(out, "ollama_hud_gpu_temperature_celsius{{{labels}}} {t:.2}");
            }
            if let Some(p) = g.power {
                let _ = writeln!(out, "ollama_hud_gpu_power_watts{{{labels}}} {p:.2}");
            }
        }
    }

    if let Some(sys) = &snap.win {
        let _ = writeln!(
            out,
            "# HELP ollama_hud_cpu_utilization_percent Total host CPU utilization percentage."
        );
        let _ = writeln!(out, "# TYPE ollama_hud_cpu_utilization_percent gauge");
        let _ = writeln!(
            out,
            "ollama_hud_cpu_utilization_percent {:.2}",
            sys.cpu.total
        );

        if let Some(pwr) = sys.cpu.power {
            let _ = writeln!(
                out,
                "# HELP ollama_hud_cpu_power_watts CPU package power draw in Watts."
            );
            let _ = writeln!(out, "# TYPE ollama_hud_cpu_power_watts gauge");
            let _ = writeln!(out, "ollama_hud_cpu_power_watts {pwr:.2}");
        }

        let used_bytes = sys.mem.total.saturating_sub(sys.mem.avail);
        let _ = writeln!(
            out,
            "# HELP ollama_hud_memory_used_bytes Host RAM used in bytes."
        );
        let _ = writeln!(out, "# TYPE ollama_hud_memory_used_bytes gauge");
        let _ = writeln!(out, "ollama_hud_memory_used_bytes {used_bytes}");

        let _ = writeln!(
            out,
            "# HELP ollama_hud_memory_total_bytes Host total RAM in bytes."
        );
        let _ = writeln!(out, "# TYPE ollama_hud_memory_total_bytes gauge");
        let _ = writeln!(out, "ollama_hud_memory_total_bytes {}", sys.mem.total);

        if let Some(hf) = sys.mem.hard_faults {
            let _ = writeln!(
                out,
                "# HELP ollama_hud_hard_faults_per_second Host hard page faults per second."
            );
            let _ = writeln!(out, "# TYPE ollama_hud_hard_faults_per_second gauge");
            let _ = writeln!(out, "ollama_hud_hard_faults_per_second {hf:.2}");
        }
    }

    let _ = writeln!(
        out,
        "# HELP ollama_hud_gpu_energy_joules_total Cumulative integrated GPU energy in Joules."
    );
    let _ = writeln!(out, "# TYPE ollama_hud_gpu_energy_joules_total counter");
    let _ = writeln!(
        out,
        "ollama_hud_gpu_energy_joules_total {:.3}",
        snap.energy.gpu_j
    );

    if let Some(cj) = snap.energy.cpu_j {
        let _ = writeln!(
            out,
            "# HELP ollama_hud_cpu_energy_joules_total Cumulative CPU package energy reported by the host in Joules."
        );
        let _ = writeln!(out, "# TYPE ollama_hud_cpu_energy_joules_total counter");
        let _ = writeln!(out, "ollama_hud_cpu_energy_joules_total {cj:.3}");
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CpuTelemetry, GpuInfo, LinkStatus, MemTelemetry, SystemTelemetry};

    #[test]
    fn draft_gauges_bound_cardinality_and_skip_unknown_and_cancelled_tasks() {
        use crate::drafts::DraftStats;
        use crate::models::TaskInfo;
        let task = |g, a| TaskInfo {
            request_id: Some("never_a_metric_label".into()),
            final_tokens: Some(100),
            drafts: Some(DraftStats::from_counts(g, a, "task_log")),
            ..Default::default()
        };
        let mut snap = Snapshot {
            runners: vec![RunnerView {
                recent_tasks: vec![
                    task(8, 8),
                    task(2, 0),
                    task(0, 0),
                    TaskInfo {
                        cancelled: Some(true),
                        ..task(500, 500)
                    },
                    TaskInfo {
                        final_tokens: None,
                        ..task(500, 0)
                    },
                    TaskInfo {
                        drafts: None,
                        ..task(500, 0)
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let txt = render_prometheus(&snap);
        assert!(txt.contains("ollama_hud_recent_draft_requests 4\n"));
        assert!(txt.contains("ollama_hud_recent_draft_measured_requests 3\n"));
        assert!(txt.contains("ollama_hud_recent_draft_zero_requests 1\n"));
        assert!(txt.contains("ollama_hud_recent_draft_acceptance_ratio 0.80000000\n"));
        assert!(txt.contains("ollama_hud_recent_draft_rejected_tokens 2\n"));
        assert!(!txt.contains("never_a_metric_label"));
        snap.runners[0].recent_tasks = vec![task(0, 0); 12];
        snap.runners[0].recent_tasks.push(task(2, 1));
        let txt = render_prometheus(&snap);
        assert!(txt.contains("ollama_hud_recent_draft_proposed_tokens 0\n"));
        assert!(!txt.contains("ollama_hud_recent_draft_acceptance_ratio"));
        snap.runners[0].draft_status = Some("ambiguous".into());
        assert!(!render_prometheus(&snap).contains("ollama_hud_recent_draft_"));
    }

    #[test]
    fn formats_valid_prometheus_text() {
        let snap = Snapshot {
            link: LinkStatus {
                ok: true,
                ..Default::default()
            },
            gpus: vec![GpuInfo {
                index: 0,
                name: Some("RTX 4090".into()),
                util: Some(88.0),
                mem_used: Some(12000.0),
                mem_total: Some(24576.0),
                temp: Some(67.0),
                power: Some(320.5),
                ..Default::default()
            }],
            win: Some(SystemTelemetry {
                cpu: CpuTelemetry {
                    total: 42.5,
                    power: Some(65.2),
                    ..Default::default()
                },
                mem: MemTelemetry {
                    total: 32_000_000_000,
                    avail: 16_000_000_000,
                    hard_faults: Some(12.0),
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        };
        let txt = render_prometheus(&snap);
        assert!(txt.contains("ollama_hud_up 1"));
        assert!(txt.contains("ollama_hud_gpu_power_watts{gpu=\"0\",name=\"RTX 4090\"} 320.50"));
        assert!(txt.contains("ollama_hud_cpu_power_watts 65.20"));
    }
}
