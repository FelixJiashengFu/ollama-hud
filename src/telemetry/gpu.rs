use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::time::sleep;

use crate::models::GpuInfo;
use crate::state::AppState;

const GPU_FIELDS: &[&str] = &[
    "index",
    "name",
    "utilization.gpu",
    "utilization.memory",
    "memory.used",
    "memory.total",
    "temperature.gpu",
    "power.draw",
    "power.limit",
    "clocks.sm",
    "clocks.mem",
    "clocks.max.sm",
    "clocks.max.mem",
    "fan.speed",
    "pstate",
    "pcie.link.gen.current",
    "pcie.link.width.current",
    "clocks_event_reasons.active",
];

pub async fn run_gpu_collector(state: Arc<AppState>) {
    // 1. Try NVIDIA (Windows / Linux)
    if let Some(fields) = probe_nvidia_fields().await {
        run_nvidia_smi_loop(state, fields).await;
        return;
    }

    // 2. macOS Apple Silicon (IOAccelerator via ioreg, no sudo required)
    #[cfg(target_os = "macos")]
    {
        if run_apple_silicon_loop(state.clone()).await {
            return;
        }
    }

    // 3. Linux AMD DRM sysfs fallback (zero subprocess overhead)
    #[cfg(target_os = "linux")]
    {
        if run_linux_amd_sysfs_loop(state.clone()).await {
            return;
        }
    }

    let mut inner = state.inner.write().expect("state lock");
    inner.gpu_err = Some("未检测到受支持的 GPU 遥测（nvidia-smi / Metal / ROCm）".to_string());
}

async fn probe_nvidia_fields() -> Option<Vec<String>> {
    let v1: Vec<String> = GPU_FIELDS.iter().map(|s| s.to_string()).collect();
    let v2: Vec<String> = GPU_FIELDS
        .iter()
        .map(|s| {
            if *s == "clocks_event_reasons.active" {
                "clocks_throttle_reasons.active".to_string()
            } else {
                s.to_string()
            }
        })
        .collect();
    let v3: Vec<String> = GPU_FIELDS[..GPU_FIELDS.len() - 1]
        .iter()
        .map(|s| s.to_string())
        .collect();

    for fields in [v1, v2, v3] {
        let query = format!("--query-gpu={}", fields.join(","));
        let out = Command::new("nvidia-smi")
            .args([&query, "--format=csv,noheader,nounits"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .await;
        match out {
            Ok(o) if o.status.success() => return Some(fields),
            Ok(_) => continue,
            Err(_) => return None, // nvidia-smi not installed
        }
    }
    None
}

fn parse_opt_f64(raw: &str) -> Option<f64> {
    if raw.starts_with('[') || raw.is_empty() {
        return None;
    }
    let v = raw.parse::<f64>().ok()?;
    v.is_finite().then_some(v)
}

fn parse_opt_u32(raw: &str) -> Option<u32> {
    if raw.starts_with('[') || raw.is_empty() {
        return None;
    }
    raw.parse::<u32>().ok()
}

fn parse_opt_text(raw: &str) -> Option<String> {
    if raw.starts_with('[') || raw.is_empty() {
        None
    } else {
        Some(raw.to_string())
    }
}

pub fn parse_nvidia_csv_line(line: &str, field_count: usize, now_ms: i64) -> Option<GpuInfo> {
    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
    if parts.len() < field_count || parts.len() < 17 {
        return None;
    }
    Some(GpuInfo {
        index: parts[0].parse::<usize>().unwrap_or(0),
        name: parse_opt_text(parts[1]),
        util: parse_opt_f64(parts[2]),
        mem_util: parse_opt_f64(parts[3]),
        mem_used: parse_opt_f64(parts[4]),
        mem_total: parse_opt_f64(parts[5]),
        temp: parse_opt_f64(parts[6]),
        power: parse_opt_f64(parts[7]),
        power_limit: parse_opt_f64(parts[8]),
        sm_clock: parse_opt_f64(parts[9]),
        mem_clock: parse_opt_f64(parts[10]),
        sm_clock_max: parse_opt_f64(parts[11]),
        mem_clock_max: parse_opt_f64(parts[12]),
        fan: parse_opt_f64(parts[13]),
        pstate: parse_opt_text(parts[14]),
        pcie_gen: parse_opt_u32(parts[15]),
        pcie_width: parse_opt_u32(parts[16]),
        reasons: parts.get(17).and_then(|s| parse_opt_text(s)),
        t: now_ms,
        vendor: Some("nvidia".to_string()),
    })
}

async fn run_nvidia_smi_loop(state: Arc<AppState>, fields: Vec<String>) {
    let query = format!("--query-gpu={}", fields.join(","));
    let field_count = fields.len();

    loop {
        let mut child = match Command::new("nvidia-smi")
            .args([&query, "--format=csv,noheader,nounits", "-lms", "500"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                state.inner.write().expect("state lock").gpu_err = Some(e.to_string());
                sleep(Duration::from_secs(2)).await;
                continue;
            }
        };

        state.inner.write().expect("state lock").gpu_err = None;
        let started = Instant::now();
        let mut stale = 0u32;

        if let Some(stdout) = child.stdout.take() {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let now = Utc::now().timestamp_millis();
                let Some(gpu) = parse_nvidia_csv_line(&line, field_count, now) else {
                    continue;
                };
                if gpu.util.is_none() && gpu.mem_used.is_none() && gpu.power.is_none() {
                    stale += 1;
                    if stale >= 6 {
                        state.inner.write().expect("state lock").gpu_err =
                            Some("nvidia-smi 返回 N/A，正在重启".to_string());
                        break;
                    }
                    continue;
                }
                stale = 0;
                {
                    let mut inner = state.inner.write().expect("state lock");
                    inner.energy.add_gpu_power(gpu.index, gpu.power, now);
                    inner.gpus.insert(gpu.index, gpu);
                }
                if started.elapsed() > Duration::from_secs(15 * 60) {
                    break;
                }
            }
        }

        let _ = child.kill().await;
        sleep(Duration::from_secs(1)).await;
    }
}

/// Parses Apple Silicon `ioreg -r -d 1 -c IOAccelerator` output without requiring sudo.
pub fn parse_apple_ioreg(raw: &str, total_mem_bytes: u64, now_ms: i64) -> Option<GpuInfo> {
    if !raw.contains("PerformanceStatistics") {
        return None;
    }
    let extract_str = |key: &str| -> Option<String> {
        let needle = format!("\"{key}\" = \"");
        let start = raw.find(&needle)? + needle.len();
        let rest = &raw[start..];
        let end = rest.find('"')?;
        Some(rest[..end].to_string())
    };
    let extract_num = |key: &str| -> Option<f64> {
        let needle = format!("\"{key}\"=");
        let pos = raw.find(&needle)?;
        let rest = &raw[pos + needle.len()..];
        let num_str: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        num_str.parse::<f64>().ok()
    };
    let extract_top_u64 = |key: &str| -> Option<u64> {
        let needle = format!("\"{key}\" = ");
        let pos = raw.find(&needle)?;
        let rest = &raw[pos + needle.len()..];
        let num_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        num_str.parse::<u64>().ok()
    };

    let model = extract_str("model").unwrap_or_else(|| "Apple Silicon GPU".to_string());
    let cores = extract_top_u64("gpu-core-count");
    let display_name = match cores {
        Some(c) => format!("{model} ({c}-core Metal)"),
        None => format!("{model} (Metal)"),
    };

    let dev_util = extract_num("Device Utilization %");
    let renderer_util = extract_num("Renderer Utilization %");
    let in_use_bytes = extract_num("In use system memory");
    let alloc_bytes = extract_num("Alloc system memory");

    let mem_used_mib = alloc_bytes
        .or(in_use_bytes)
        .map(|b| (b / (1024.0 * 1024.0)).round());
    // Apple Silicon Metal recommended max working set is ~75% of unified memory.
    let mem_total_mib = if total_mem_bytes > 0 {
        Some(((total_mem_bytes as f64 * 0.75) / (1024.0 * 1024.0)).round())
    } else {
        None
    };

    Some(GpuInfo {
        index: 0,
        name: Some(display_name),
        util: dev_util.or(renderer_util),
        mem_util: renderer_util,
        mem_used: mem_used_mib,
        mem_total: mem_total_mib,
        temp: None,
        power: None,
        power_limit: None,
        sm_clock: None,
        mem_clock: None,
        sm_clock_max: None,
        mem_clock_max: None,
        fan: None,
        pstate: Some("Metal".to_string()),
        pcie_gen: None,
        pcie_width: None,
        reasons: None,
        t: now_ms,
        vendor: Some("apple".to_string()),
    })
}

#[cfg(target_os = "macos")]
async fn run_apple_silicon_loop(state: Arc<AppState>) -> bool {
    let total_mem = Command::new("sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .await
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok())
        .unwrap_or(0);

    let first = Command::new("ioreg")
        .args(["-r", "-d", "1", "-c", "IOAccelerator"])
        .output()
        .await
        .ok();
    let Some(first_out) = first else {
        return false;
    };
    let text = String::from_utf8_lossy(&first_out.stdout);
    if parse_apple_ioreg(&text, total_mem, Utc::now().timestamp_millis()).is_none() {
        return false;
    }

    loop {
        if let Ok(out) = Command::new("ioreg")
            .args(["-r", "-d", "1", "-c", "IOAccelerator"])
            .output()
            .await
        {
            let now = Utc::now().timestamp_millis();
            let raw = String::from_utf8_lossy(&out.stdout);
            if let Some(gpu) = parse_apple_ioreg(&raw, total_mem, now) {
                let mut inner = state.inner.write().expect("state lock");
                inner.gpu_err = None;
                inner.gpus.insert(0, gpu);
            }
        }
        sleep(Duration::from_millis(600)).await;
    }
}

#[cfg(target_os = "linux")]
async fn run_linux_amd_sysfs_loop(state: Arc<AppState>) -> bool {
    use std::path::PathBuf;

    let find_cards = || -> Vec<(usize, PathBuf)> {
        let mut cards = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if let Some(idx_str) = name.strip_prefix("card")
                    && let Ok(idx) = idx_str.parse::<usize>()
                {
                    let dev = entry.path().join("device");
                    if dev.join("gpu_busy_percent").exists() {
                        cards.push((idx, dev));
                    }
                }
            }
        }
        cards.sort_by_key(|(idx, _)| *idx);
        cards
    };

    let cards = find_cards();
    if cards.is_empty() {
        return false;
    }

    loop {
        let now = Utc::now().timestamp_millis();
        for (slot, (_card_idx, dev)) in cards.iter().enumerate() {
            let read_num = |p: PathBuf| -> Option<f64> {
                std::fs::read_to_string(p)
                    .ok()?
                    .trim()
                    .parse::<f64>()
                    .ok()
            };
            let util = read_num(dev.join("gpu_busy_percent"));
            let mem_used = read_num(dev.join("mem_info_vram_used")).map(|b| b / (1024.0 * 1024.0));
            let mem_total =
                read_num(dev.join("mem_info_vram_total")).map(|b| b / (1024.0 * 1024.0));

            let mut temp = None;
            let mut power = None;
            let mut power_limit = None;
            if let Ok(hwmons) = std::fs::read_dir(dev.join("hwmon")) {
                for hw in hwmons.flatten() {
                    let hp = hw.path();
                    if temp.is_none() {
                        temp = read_num(hp.join("temp1_input")).map(|v| v / 1000.0);
                    }
                    if power.is_none() {
                        power = read_num(hp.join("power1_average")).map(|v| v / 1_000_000.0);
                    }
                    if power_limit.is_none() {
                        power_limit = read_num(hp.join("power1_cap")).map(|v| v / 1_000_000.0);
                    }
                }
            }

            let gpu = GpuInfo {
                index: slot,
                name: Some("AMD Radeon GPU (ROCm/DRM)".to_string()),
                util,
                mem_util: None,
                mem_used,
                mem_total,
                temp,
                power,
                power_limit,
                sm_clock: None,
                mem_clock: None,
                sm_clock_max: None,
                mem_clock_max: None,
                fan: None,
                pstate: None,
                pcie_gen: None,
                pcie_width: None,
                reasons: None,
                t: now,
                vendor: Some("amd".to_string()),
            };
            let mut inner = state.inner.write().expect("state lock");
            inner.gpu_err = None;
            inner.energy.add_gpu_power(slot, gpu.power, now);
            inner.gpus.insert(slot, gpu);
        }
        sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_csv() {
        let line = "0, NVIDIA GeForce RTX 2080, 44, 30, 7802, 8192, 54, 98.06, 276.00, 1965, 7000, 2160, 7000, 0, P2, 3, 8, 0x0000000000000001";
        let g = parse_nvidia_csv_line(line, 18, 12345).unwrap();
        assert_eq!(g.name.as_deref(), Some("NVIDIA GeForce RTX 2080"));
        assert_eq!(g.util, Some(44.0));
        assert_eq!(g.mem_used, Some(7802.0));
        assert_eq!(g.power, Some(98.06));
        assert_eq!(g.pcie_gen, Some(3));
        assert_eq!(g.reasons.as_deref(), Some("0x0000000000000001"));
    }

    #[test]
    fn parses_apple_silicon_ioreg() {
        let sample = r#"
      "PerformanceStatistics" = {"Alloc system memory"=4185079808,"Tiler Utilization %"=41,"Renderer Utilization %"=40,"Device Utilization %"=41,"In use system memory"=933068800}
      "model" = "Apple M2"
      "gpu-core-count" = 8
"#;
        let g = parse_apple_ioreg(sample, 16 * 1024 * 1024 * 1024, 999).unwrap();
        assert_eq!(g.name.as_deref(), Some("Apple M2 (8-core Metal)"));
        assert_eq!(g.util, Some(41.0));
        assert_eq!(g.mem_util, Some(40.0));
        assert_eq!(g.mem_used, Some(3991.0));
        assert_eq!(g.mem_total, Some(12288.0));
    }
}
