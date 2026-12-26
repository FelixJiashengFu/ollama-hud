//! Experiment-only meters. Host RAM, process RSS, device VRAM and allocated
//! buffers are different quantities. Never add them to estimate a "total".
mod platform;
use super::{
    catalog::{local_command, program},
    fingerprint,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::task::JoinHandle;

const MIB: f64 = 1048576.0;
const RETAIN: usize = 4096;
// At 55 ms the old 4096-sample buffer held only 225 s. Preserve the full
// 240 s request timeout plus the subsequent log/slot queries.
const RSS_RETAIN: usize = 5120;
const RSS_PERIOD: Duration = Duration::from_millis(55);
const RSS_STALE: Duration = Duration::from_secs(2);
const RSS_LOST: &str = "Runner working-set telemetry lost while enforcing memory limit";
const NVIDIA: &str = "--query-gpu=name,driver_version,memory.total,memory.used,power.draw,temperature.gpu,utilization.gpu,clocks.sm";
fn number(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.)
}
fn gpu_row(text: &str) -> Option<Value> {
    let mut v = text.split(',').map(str::trim);
    Some(
        json!({"name":v.next()?,"driver":v.next()?,"vram_mib":number(v.next()?),
        "gpu_mib":number(v.next()?),"gpu_w":number(v.next()?),"temp_c":number(v.next()?),
        "gpu_pct":number(v.next()?),"clock_mhz":number(v.next()?)}),
    )
}
async fn gpu_info() -> Option<Value> {
    let binary = program("nvidia-smi")?;
    let out = tokio::time::timeout(
        Duration::from_secs(6),
        local_command(&binary)
            .args([NVIDIA, "--format=csv,noheader,nounits"])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    let data = String::from_utf8_lossy(&out.stdout);
    let mut board = gpu_row(data.lines().next()?)?;
    board["count"] = json!(data.lines().filter_map(gpu_row).count());
    Some(board)
}

pub async fn hardware() -> Value {
    let mut sys = System::new();
    sys.refresh_cpu_all();
    sys.refresh_memory();
    let gpu = gpu_info().await.unwrap_or_default();
    let name = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim())
        .unwrap_or("unknown");
    let gpu_name = gpu["name"]
        .as_str()
        .map(String::from)
        .or_else(platform::gpu_name);
    let mut info = json!({"cpu":name,"threads":sys.cpus().len(),"gpu":gpu_name,"vram_mib":gpu["vram_mib"],
        "arch":std::env::consts::ARCH,"ram_mib":sys.total_memory()/1048576});
    info["fingerprint"] = json!(fingerprint(info.to_string().as_bytes()));
    info["os"] = json!(System::long_os_version().unwrap_or_else(|| std::env::consts::OS.into()));
    info["driver"] = gpu["driver"].clone();
    info["nvidia_boards"] = gpu["count"].clone();
    info["available_mib"] = json!(crate::telemetry::system::available_bytes(&sys) / 1048576);
    info["gpu_used_mib"] = gpu["gpu_mib"].clone();
    info["swap_mib"] = json!(platform::swap(&sys));
    info["memory_pressure"] = json!(platform::pressure());
    info["power_available"] = json!(gpu["gpu_w"].is_number() || platform::rapl().is_some());
    info["unified_memory"] = json!(cfg!(all(target_os = "macos", target_arch = "aarch64")));
    info
}

#[derive(Default)]
struct Series {
    gpu: VecDeque<(Instant, Value)>,
    host: VecDeque<(Instant, Value)>,
    working_set: VecDeque<(Instant, Value)>,
    runner: Option<Arc<platform::RunnerMemory>>,
    // Armed only after a runner with an explicit memory limit is confirmed.
    last_required_rss: Option<Instant>,
    parent: Option<Pid>,
    swap_start: Option<f64>,
    stop: Option<String>,
    warm_count: usize,
    pressure_count: usize,
    swap_count: usize,
    last_temperature: Option<Instant>,
}

fn push(rows: &mut VecDeque<(Instant, Value)>, v: Value) {
    push_at(rows, Instant::now(), v, RETAIN);
}

fn push_at(rows: &mut VecDeque<(Instant, Value)>, t: Instant, v: Value, capacity: usize) {
    if rows.len() >= capacity {
        rows.pop_front();
    }
    rows.push_back((t, v));
}

type Shared = Arc<Mutex<Series>>;
pub struct Sensors {
    data: Shared,
    started: Instant,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Sensors {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

async fn gpu_loop(data: Shared) {
    let Some(binary) = program("nvidia-smi") else {
        #[cfg(target_os = "macos")]
        apple_loop(data).await;
        return;
    };
    let Ok(mut child) = local_command(&binary)
        .args([
            "-i",
            "0",
            NVIDIA,
            "--format=csv,noheader,nounits",
            "-lms",
            "100",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    #[cfg(windows)]
    let Ok(_job) = crate::windows_job::contain(&child) else {
        data.lock().unwrap().stop = Some("Cannot contain the GPU sampler".into());
        return;
    };
    let Some(out) = child.stdout.take() else {
        return;
    };
    let mut lines = BufReader::new(out).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(v) = gpu_row(&line) {
            let mut d = data.lock().unwrap();
            let heat = v["temp_c"].as_f64().unwrap_or_default();
            if v["temp_c"].is_number() {
                d.last_temperature = Some(Instant::now());
            }
            d.warm_count = if heat >= 85. { d.warm_count + 1 } else { 0 };
            if d.warm_count >= 3 || heat >= 90. {
                d.stop.get_or_insert("GPU temperature safety limit".into());
            }
            push(&mut d.gpu, v);
        }
    }
    let _ = child.wait().await;
}
#[cfg(target_os = "macos")]
async fn apple_loop(data: Shared) {
    loop {
        let cmd = tokio::process::Command::new("/usr/sbin/ioreg")
            .args(["-r", "-d", "1", "-c", "IOAccelerator"])
            .kill_on_drop(true)
            .output();
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(2), cmd).await
            && let Some(g) = crate::telemetry::gpu::parse_apple_ioreg(
                &String::from_utf8_lossy(&out.stdout),
                0,
                0,
            )
        {
            // The Metal heap is unified memory. Do not count it as free VRAM.
            push(
                &mut data.lock().unwrap().gpu,
                json!({"gpu_pct":g.util,"unified_gpu_mib":g.mem_used}),
            );
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
impl Series {
    fn select_runner(&mut self, runner: Option<Arc<platform::RunnerMemory>>, parent: Option<Pid>) {
        self.working_set.clear();
        self.last_required_rss = None;
        self.parent = parent;
        self.runner = runner;
    }

    fn rss_stale(&self, now: Instant) -> bool {
        self.last_required_rss
            .is_some_and(|t| now.saturating_duration_since(t) >= RSS_STALE)
    }

    fn record_rss(
        &mut self,
        reader: &Arc<platform::RunnerMemory>,
        sampled_at: Instant,
        bytes: Option<u64>,
        limit: u64,
    ) {
        // PID and parent can both be identical across a switch. A stale
        // observation must never stop the new runner or pollute its peak.
        if self.runner.as_ref().is_none_or(|r| !Arc::ptr_eq(r, reader)) {
            return;
        }
        if self.rss_stale(sampled_at) {
            self.stop.get_or_insert_with(|| RSS_LOST.into());
            return;
        }
        let Some(bytes) = bytes.filter(|b| *b > 0) else {
            if self.parent.is_some() {
                // Loader discovery can race an initial runner replacement.
                // An active run instead retains its exact original handle.
                self.runner = None;
            }
            return;
        };
        if self.last_required_rss.is_some() {
            self.last_required_rss = Some(sampled_at);
        }
        if limit > 0 && bytes > limit.saturating_mul(1_048_576) {
            self.stop
                .get_or_insert_with(|| "Runner working set exceeded the study limit".into());
        }
        push_at(
            &mut self.working_set,
            sampled_at,
            json!({"memory_mib":bytes as f64 / MIB}),
            RSS_RETAIN,
        );
    }
}

fn sample_rss(data: &Shared, sys: &mut System, limit: u64) {
    let Some(reader) = data.lock().unwrap().runner.clone() else {
        return;
    };
    let bytes = reader.bytes(sys);
    let sampled_at = Instant::now();
    data.lock()
        .unwrap()
        .record_rss(&reader, sampled_at, bytes, limit);
}

async fn rss_loop(data: Shared, limit: u64) {
    // Slow thermal checks and loader discovery must not delay short requests.
    let mut sys = System::new();
    let mut clock = tokio::time::interval(RSS_PERIOD);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        clock.tick().await;
        sample_rss(&data, &mut sys, limit);
    }
}

async fn host_loop(data: Shared) {
    let mut sys = System::new();
    let mut last_thermal = None;
    let mut last_check = None;
    let mut previous: Option<(Instant, f64)> = None;
    loop {
        let owner = {
            let d = data.lock().unwrap();
            d.parent.filter(|_| d.runner.is_none())
        };
        sys.refresh_memory();
        sys.refresh_cpu_usage();
        if let Some(owner) = owner {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing(),
            );
            let mut runners = sys.processes().values().filter(|p| {
                p.parent() == Some(owner)
                    && p.name()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .contains("llama-server")
            });
            let runner = runners
                .next()
                .map(|v| v.pid())
                .filter(|_| runners.next().is_none())
                .and_then(|pid| platform::RunnerMemory::open(pid, Some(owner)))
                .map(Arc::new);
            let mut d = data.lock().unwrap();
            if d.parent == Some(owner) && d.runner.is_none() {
                d.runner = runner;
            }
        }
        let available = crate::telemetry::system::available_bytes(&sys) as f64 / MIB;
        let swap = platform::swap(&sys);
        if last_check.is_none_or(|t: Instant| t.elapsed() > Duration::from_secs(4)) {
            last_thermal = platform::thermal().await;
            last_check = Some(Instant::now());
        }
        let now = Instant::now();
        let rapl = platform::rapl();
        let cpu_w = previous.zip(rapl).and_then(|((t, old), j)| {
            let span = now.duration_since(t).as_secs_f64();
            (j >= old && span > 0.0 && span < 1.0).then_some((j - old) / span)
        });
        previous = rapl.map(|j| (now, j));
        {
            let mut d = data.lock().unwrap();
            let delta = swap
                .map(|m| m - *d.swap_start.get_or_insert(m))
                .unwrap_or_default();
            d.pressure_count = if available < 1024. {
                d.pressure_count + 1
            } else {
                0
            };
            d.swap_count = if delta > 768. { d.swap_count + 1 } else { 0 };
            let pressure = platform::pressure();
            let stop = if pressure == Some("critical") {
                Some("Critical system memory pressure")
            } else if available < 640. || d.pressure_count >= 5 {
                Some("Low available RAM")
            } else if d.swap_count >= 8 {
                Some("Sustained swap growth above 768 MiB")
            } else if last_thermal == Some(true) {
                Some("Host thermal pressure")
            } else {
                None
            };
            if let Some(reason) = stop {
                d.stop.get_or_insert(reason.into());
            }
            let first = d.host.is_empty();
            push(
                &mut d.host,
                json!({"available_mib":available,"swap_mib":swap,
                "cpu_pct":previous_cpu(&sys,first),"cpu_w":cpu_w,"package_counter_j":rapl,"thermal_pressure":last_thermal,"memory_pressure":pressure}),
            );
        }
        tokio::time::sleep(Duration::from_millis(220)).await;
    }
}
fn previous_cpu(sys: &System, first: bool) -> Option<f32> {
    (!first && !sys.cpus().is_empty()).then(|| sys.global_cpu_usage())
}

impl Sensors {
    pub fn new(limit: u64) -> Self {
        let data = Shared::default();
        let tasks = vec![
            tokio::spawn(gpu_loop(data.clone())),
            tokio::spawn(host_loop(data.clone())),
            tokio::spawn(rss_loop(data.clone(), limit)),
        ];
        Self {
            data,
            tasks,
            started: Instant::now(),
        }
    }
    pub fn stop_reason(&self) -> Option<String> {
        let d = self.data.lock().unwrap();
        if d.stop.is_some() {
            return d.stop.clone();
        }
        if d.rss_stale(Instant::now()) {
            return Some(RSS_LOST.into());
        }
        let stale = Duration::from_secs(8);
        if d.host.back().map_or(self.started, |p| p.0).elapsed() > stale {
            return Some("Host telemetry stalled".into());
        }
        if d.last_temperature.is_some_and(|t| t.elapsed() > stale) {
            return Some("GPU temperature sensor lost".into());
        }
        None
    }
    pub fn set_runner(&self, pid: Option<u32>) {
        let runner = pid
            .and_then(|p| platform::RunnerMemory::open(Pid::from_u32(p), None))
            .map(Arc::new);
        self.data.lock().unwrap().select_runner(runner, None);
    }
    pub fn watch_loader(&self, root: u32, native: bool) {
        if native {
            self.set_runner(Some(root));
        } else {
            self.data
                .lock()
                .unwrap()
                .select_runner(None, Some(Pid::from_u32(root)));
        }
    }
    pub fn enforce_runner(&self, pid: Option<u32>, limit: u64) -> Result<()> {
        let runner = pid
            .and_then(|p| platform::RunnerMemory::open(Pid::from_u32(p), None))
            .map(Arc::new);
        if limit > 0 {
            let bytes = runner.as_ref().and_then(|r| r.bytes(&mut System::new()));
            let checked = Instant::now();
            let mut d = self.data.lock().unwrap();
            d.select_runner(runner, None);
            if bytes.is_none_or(|b| b > limit.saturating_mul(1_048_576)) {
                let reason = "Runner working-set limit exceeded or unavailable";
                d.stop.get_or_insert_with(|| reason.into());
                anyhow::bail!("Safety stop: {reason}");
            }
            d.last_required_rss = Some(checked);
        } else {
            self.data.lock().unwrap().select_runner(runner, None);
        }
        Ok(())
    }
    pub fn check_load(&self, model: &Value, c: &super::Config, ctx: u32, hw: &Value) -> Result<()> {
        let mut sys = System::new();
        sys.refresh_memory();
        let available = crate::telemetry::system::available_bytes(&sys) / 1048576;
        let d = self.data.lock().unwrap();
        let free_vram = d
            .gpu
            .back()
            .filter(|(t, _)| t.elapsed().as_secs() < 2)
            .and_then(|(_, g)| {
                Some((g["vram_mib"].as_f64()? - g["gpu_mib"].as_f64()?).max(0.) as u64)
            })
            .unwrap_or(0);
        admission(
            model,
            c,
            ctx,
            available,
            if single_board(hw) { free_vram } else { 0 },
        )
    }

    pub async fn bracket(&self, end: Instant) {
        for _ in 0..14 {
            let ready = {
                let d = self.data.lock().unwrap();
                let cpu = d
                    .host
                    .back()
                    .is_none_or(|(t, v)| !v["package_counter_j"].is_number() || *t >= end);
                let gpu = d
                    .gpu
                    .back()
                    .is_none_or(|(t, v)| !v["gpu_w"].is_number() || *t >= end);
                cpu && gpu
            };
            if ready {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    pub fn measure(
        &self,
        row: &mut Value,
        start: Instant,
        end: Instant,
        exclusive: bool,
        board_matches: bool,
    ) {
        let d = self.data.lock().unwrap();
        let mut samples = vec![];
        for (series, keys) in [
            (&d.working_set, &["memory_mib"][..]),
            (
                &d.host,
                &[
                    "cpu_pct",
                    "available_mib",
                    "swap_mib",
                    "cpu_w",
                    "thermal_pressure",
                    "memory_pressure",
                ][..],
            ),
            (
                &d.gpu,
                &[
                    "gpu_pct",
                    "gpu_mib",
                    "temp_c",
                    "gpu_w",
                    "clock_mhz",
                    "unified_gpu_mib",
                ][..],
            ),
        ] {
            for (t, v) in series
                .iter()
                .rev()
                .take_while(|(t, _)| *t >= start)
                .filter(|(t, _)| *t <= end)
            {
                let mut sample = json!({"ms":t.duration_since(start).as_millis()});
                for key in keys {
                    if !v[*key].is_null() {
                        sample[*key] = v[*key].clone();
                    }
                }
                samples.push(sample);
            }
        }
        samples.sort_by_key(|s| s["ms"].as_u64());
        row["runner_samples"] = json!(
            samples
                .iter()
                .filter(|s| s["memory_mib"].is_number())
                .count()
        );
        for (out, key, op) in [
            ("peak_memory_mib", "memory_mib", "max"),
            ("peak_gpu_mib", "gpu_mib", "max"),
            ("min_available_mib", "available_mib", "min"),
            ("gpu_temp_c", "temp_c", "max"),
            ("swap_mib", "swap_mib", "last"),
            ("cpu_pct", "cpu_pct", "mean"),
            ("gpu_pct", "gpu_pct", "mean"),
            ("cpu_w", "cpu_w", "mean"),
            ("gpu_w", "gpu_w", "mean"),
        ] {
            let values = samples
                .iter()
                .filter_map(|s| s[key].as_f64())
                .collect::<Vec<_>>();
            row[out] = json!(match op {
                "min" => values.into_iter().reduce(f64::min),
                "max" => values.into_iter().reduce(f64::max),
                "last" => values.last().copied(),
                _ => (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64),
            });
        }
        row["thermal_pressure"] = json!(
            samples
                .iter()
                .filter_map(|s| s["thermal_pressure"].as_bool())
                .reduce(|a, b| a || b)
        );
        row["memory_pressure"] = json!(
            samples
                .iter()
                .filter_map(|s| s["memory_pressure"].as_str())
                .max_by_key(|v| match *v {
                    "critical" => 2,
                    "warning" => 1,
                    _ => 0,
                })
        );
        let gpu = board_matches
            .then(|| integrate(&d.gpu, "gpu_w", start, end))
            .flatten();
        let cpu = counter_energy(&d.host, start, end);
        row["board_scope"] = json!(if board_matches {
            "active_nvidia_0"
        } else {
            "device_0_only"
        });
        let source = match (gpu, cpu) {
            (Some(_), Some(_)) => "nvidia-smi:0+powercap:package",
            (Some(_), None) => "nvidia-smi:0",
            (None, Some(_)) => "powercap:package",
            _ => "",
        };
        if exclusive && !source.is_empty() {
            let joules = gpu.unwrap_or_default() + cpu.unwrap_or_default();
            row["energy_source"] = json!(source);
            row["energy_j"] = json!(joules);
            row["gpu_j"] = json!(gpu);
            row["cpu_j"] = json!(cpu);
            row["power_w"] = json!(joules / (end - start).as_secs_f64());
        }
        // Compact long records only after calculating metrics at the original cadence.
        let step = samples.len().div_ceil(240).max(1);
        row["sample_stride"] = json!(step);
        row["samples"] = json!(samples.into_iter().step_by(step).collect::<Vec<_>>());
    }
}

pub fn single_board(hw: &Value) -> bool {
    hw["nvidia_boards"] == 1 && std::env::var_os("CUDA_VISIBLE_DEVICES").is_none_or(|v| v == "0")
}

fn admission(
    model: &Value,
    c: &super::Config,
    ctx: u32,
    available: u64,
    free_vram: u64,
) -> Result<()> {
    let size = model["size_bytes"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or_else(|| anyhow::anyhow!("Missing model size"))?
        .div_ceil(1048576);
    let slots = u64::from(ctx) * c.parallel as u64;
    let kv = if let Some(n) = model["kv_f16_bytes_per_token"].as_u64().filter(|n| *n > 0) {
        n.saturating_mul(slots).div_ceil(1048576)
    } else {
        // Admission reserves, not KV estimates. Hybrid/SWA shapes are not
        // interchangeable with dense GQA. Require conservative extra headroom.
        match slots {
            0..=2048 => 768,
            2049..=4096 => 1536,
            4097..=8192 => 3072,
            8193..=16384 => 6144,
            _ => 12288,
        }
    };
    let full = c.gpu_layers < 0
        || model["block_count"]
            .as_u64()
            .is_some_and(|blocks| c.gpu_layers as u64 > blocks);
    let host_mapping =
        cfg!(windows) && c.backend == "llama-server" && model["native_load_mode"] != "none";
    let credit = if full && !host_mapping {
        free_vram.saturating_sub(384)
    } else {
        0
    };
    let required = size
        .saturating_add(kv)
        .saturating_add(512)
        .saturating_sub(credit)
        .max(512);
    ensure!(
        available >= 1536 && available.saturating_sub(1152) >= required,
        "RAM safety reserve: {available} MiB available, {free_vram} MiB device free, host allowance {required} MiB plus reserve. Reduce context or use a smaller quantization"
    );
    ensure!(
        c.memory_limit_mib == 0 || c.memory_limit_mib >= required,
        "Estimated host allocation exceeds study limit"
    );
    Ok(())
}

fn counter_energy(
    series: &VecDeque<(Instant, Value)>,
    start: Instant,
    end: Instant,
) -> Option<f64> {
    let mut last = None;
    let mut initial = None;
    for (t, v) in series
        .iter()
        .skip_while(|(t, _)| start.saturating_duration_since(*t) > Duration::from_millis(600))
    {
        let Some(n) = v["package_counter_j"].as_f64() else {
            if *t >= start {
                return None;
            }
            last = None;
            continue;
        };
        if let Some((prev, j)) = last
            && *t >= start
        {
            let dt = t.duration_since(prev).as_secs_f64();
            if n < j || dt <= 0. || dt > 0.6 {
                return None;
            }
            let interp = |x: Instant| j + (n - j) * (x - prev).as_secs_f64() / dt;
            if prev <= start {
                initial = Some(interp(start));
            }
            if *t >= end {
                let result: f64 = interp(end) - initial?;
                return (result > 0.).then_some(result);
            }
        }
        last = Some((*t, n));
    }
    None
}

/// Bracket both boundaries; reject sensor gaps and requests with fewer than
/// two samples inside them. Keep the device scope; do not subtract idle power.
fn integrate(
    series: &VecDeque<(Instant, Value)>,
    key: &str,
    start: Instant,
    end: Instant,
) -> Option<f64> {
    let mut recent = series.iter().rev().skip_while(|(t, _)| *t > end).peekable();
    let t = recent.peek()?.0;
    let (b_end, last) = series.iter().find(|(time, _)| *time >= end)?;
    let mut b = *b_end;
    let mut right = last[key].as_f64()?;
    let mut energy = 0.;
    let mut count = 0;
    if t < start {
        return None;
    }
    for (a, s) in recent {
        if *a == b {
            continue;
        }
        let left = s[key].as_f64()?;
        let dt = (b - *a).as_secs_f64();
        if dt > 0.60 {
            return None;
        }
        let lo = (*a).max(start);
        let hi = b.min(end);
        let interp = |x: Instant| left + (right - left) * (x - *a).as_secs_f64() / dt;
        energy += (interp(lo) + interp(hi)) * 0.5 * (hi - lo).as_secs_f64();
        if *a >= start {
            count += 1;
        }
        if *a <= start {
            return (count >= 2 && energy > 0.).then_some(energy);
        }
        b = *a;
        right = left;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manual_sensors() -> Sensors {
        Sensors {
            data: Shared::default(),
            started: Instant::now(),
            tasks: vec![],
        }
    }

    #[test]
    fn short_requests_only_count_in_window_samples_from_this_runner() {
        let t = Instant::now();
        let sensors = Sensors {
            data: Shared::default(),
            started: t,
            tasks: vec![],
        };
        let ms = |v| t + Duration::from_millis(v);
        sensors.set_runner(Some(std::process::id()));
        sensors.data.lock().unwrap().working_set = [(0, 720), (55, 512), (110, 513), (165, 900)]
            .map(|(n, rss)| (ms(n), json!({"memory_mib":rss})))
            .into();
        let mut row = json!({});
        sensors.measure(&mut row, ms(35), ms(155), true, false);
        assert_eq!(row["runner_samples"], 2);
        assert_eq!(row["peak_memory_mib"], 513.);
        assert_eq!(row["samples"][0]["ms"], 20);
        assert!(row["min_available_mib"].is_null());
        sensors.measure(&mut row, ms(56), ms(109), true, false);
        assert_eq!(row["runner_samples"], 0);
        assert!(row["peak_memory_mib"].is_null());
        sensors.set_runner(None);
        sensors.measure(&mut row, ms(35), ms(155), true, false);
        assert!(row["peak_memory_mib"].is_null());
    }

    #[test]
    fn targeted_working_set_sample_can_enforce_limit_before_host_tick() {
        let s = manual_sensors();
        s.watch_loader(std::process::id(), true);
        sample_rss(&s.data, &mut System::new(), 0);
        let mut d = s.data.lock().unwrap();
        assert!(d.working_set[0].1["memory_mib"].as_f64().unwrap() > 0.);
        let reader = d.runner.clone().unwrap();
        d.record_rss(&reader, Instant::now(), Some(2 * 1_048_576), 1);
        assert!(d.stop.as_deref().unwrap().contains("working set"));
    }

    #[test]
    fn missing_memory_does_not_fabricate_a_zero_or_reset_the_deadline() {
        let s = manual_sensors();
        s.enforce_runner(Some(std::process::id()), u64::MAX)
            .unwrap();
        let mut d = s.data.lock().unwrap();
        let reader = d.runner.clone().unwrap();
        let start = d.last_required_rss.unwrap();
        d.record_rss(&reader, start + RSS_PERIOD, None, u64::MAX);
        d.record_rss(&reader, start + 2 * RSS_PERIOD, Some(0), u64::MAX);
        assert!(d.working_set.is_empty());
        assert_eq!(d.last_required_rss, Some(start));
        assert!(!d.rss_stale(start + RSS_PERIOD));
        let recovered = start + 3 * RSS_PERIOD;
        d.record_rss(&reader, recovered, Some(1_048_576), u64::MAX);
        assert_eq!(d.working_set[0].0, recovered);
        assert_eq!(d.working_set[0].1["memory_mib"], 1.);
        assert!(!d.rss_stale(start + RSS_STALE));
        d.record_rss(&reader, recovered + RSS_STALE, None, u64::MAX);
        assert_eq!(d.stop.as_deref(), Some(RSS_LOST));
        assert_eq!(d.working_set.len(), 1);
    }

    #[test]
    fn dead_meter_is_detected_even_if_no_more_samples_arrive() {
        let s = manual_sensors();
        s.enforce_runner(Some(std::process::id()), u64::MAX)
            .unwrap();
        s.data.lock().unwrap().last_required_rss = Some(Instant::now() - RSS_STALE);
        assert_eq!(s.stop_reason().as_deref(), Some(RSS_LOST));
        s.set_runner(None);
        assert_eq!(s.stop_reason(), None);
        assert!(s.enforce_runner(None, 128).is_err());
        assert!(s.stop_reason().unwrap().contains("unavailable"));
    }

    #[test]
    fn loader_unload_and_same_pid_reselection_reject_stale_readings() {
        let s = manual_sensors();
        let pid = std::process::id();
        s.watch_loader(pid, false);
        assert!(s.data.lock().unwrap().last_required_rss.is_none());
        s.watch_loader(pid, true);
        let prior = s.data.lock().unwrap().runner.clone().unwrap();
        let later = Instant::now() + RSS_STALE * 2;
        s.data.lock().unwrap().record_rss(&prior, later, None, 1);
        assert!(s.stop_reason().is_none());
        s.enforce_runner(Some(pid), u64::MAX).unwrap();
        let current = {
            let mut d = s.data.lock().unwrap();
            d.record_rss(&prior, later, Some(100 * 1_048_576), 1);
            assert!(d.working_set.is_empty());
            assert!(d.stop.is_none());
            d.runner.clone().unwrap()
        };
        s.set_runner(None);
        s.data.lock().unwrap().record_rss(&current, later, None, 1);
        assert!(s.stop_reason().is_none());
        s.enforce_runner(Some(pid), 0).unwrap();
        let mut d = s.data.lock().unwrap();
        let unlimited = d.runner.clone().unwrap();
        d.record_rss(&unlimited, later, None, 0);
        assert!(d.last_required_rss.is_none());
        assert!(d.stop.is_none());
        assert!(d.working_set.is_empty());
    }
    #[test]
    fn energy_brackets_and_rejects_short_samples_or_gaps() {
        let t = Instant::now();
        let ms = |v| t + Duration::from_millis(v);
        let samples = [0, 100, 200, 300, 1200]
            .map(|n| (ms(n), json!({"w":n/10})))
            .into();
        assert!((integrate(&samples, "w", ms(50), ms(250)).unwrap() - 3.).abs() < 1e-9);
        assert!(integrate(&samples, "w", ms(50), ms(150)).is_none());
        assert!(integrate(&samples, "w", ms(50), ms(900)).is_none());
        assert!(integrate(&samples, "w", ms(50), ms(1300)).is_none());
    }
    #[test]
    fn unsupported_readings_are_missing() {
        let v = gpu_row("GPU, 1, 4096, 32, [N/A], 40, 0, 1530").unwrap();
        assert!(v["gpu_w"].is_null());
        assert_eq!(v["gpu_pct"], 0.);
    }
    #[test]
    fn partial_offload_and_unknown_kv_do_not_get_free_memory() {
        let model = json!({"size_bytes":5_u64*1024*1048576,"block_count":36,"kv_f16_bytes_per_token":147456});
        let mut c = super::super::Config::default();
        assert!(admission(&model, &c, 2048, 2600, 6500).is_ok());
        if cfg!(windows) {
            c.backend = "llama-server".into();
            assert!(admission(&model, &c, 2048, 2600, 6500).is_err());
            let mut direct = model.clone();
            direct["native_load_mode"] = json!("none");
            assert!(admission(&direct, &c, 2048, 2600, 6500).is_ok());
            c.backend = "ollama".into();
        }
        c.gpu_layers = 1;
        assert!(admission(&model, &c, 2048, 2600, 6500).is_err());
        c.gpu_layers = -1;
        c.parallel = 4;
        assert!(admission(&json!({"size_bytes":5000000000_u64}), &c, 32768, 4000, 6500).is_err());
        c.memory_limit_mib = 64;
        assert!(admission(&model, &c, 1024, 16000, 9000).is_err());
    }
    #[test]
    fn package_counter_uses_differences_not_shifted_watts() {
        let t = Instant::now();
        let ms = |v| t + Duration::from_millis(v);
        let readings = [(0, 50), (100, 52), (200, 60), (300, 1)]
            .map(|(n, j)| (ms(n), json!({"package_counter_j":j})))
            .into();
        assert_eq!(counter_energy(&readings, ms(50), ms(150)), Some(5.));
        assert_eq!(counter_energy(&readings, ms(150), ms(275)), None);
    }
}
