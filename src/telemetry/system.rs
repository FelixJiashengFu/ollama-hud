use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use regex::Regex;
use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System,
};
use tokio::time::sleep;

use crate::models::{CpuTelemetry, MemTelemetry, ProcessTelemetryWire, SystemTelemetry};
use crate::state::AppState;

static PORT_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"--port[=\s]+(\d+)").unwrap());
static RUNNER_ARG_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\srunner(\s|$)").unwrap());
static SERVE_ARG_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\sserve(\s|$)").unwrap());

#[derive(Default)]
struct PlatformExtras {
    #[cfg(not(windows))]
    last_hard_faults_total: Option<u64>,
    #[cfg(not(windows))]
    last_hard_faults_t: Option<Instant>,
    #[cfg(target_os = "linux")]
    last_rapl_uj: Option<u64>,
    #[cfg(target_os = "linux")]
    last_rapl_t: Option<Instant>,
    #[cfg(target_os = "linux")]
    cum_rapl_j: f64,
    #[cfg(windows)]
    win_pdh: Option<windows_native::WinCounters>,
}

#[derive(Default)]
struct ExtraSample {
    cpu_power_w: Option<f64>,
    cpu_energy_j: Option<f64>,
    hard_faults_sec: Option<f64>,
    pages_sec: Option<f64>,
    faults_sec: Option<f64>,
    commit_total: Option<u64>,
    commit_avail: Option<u64>,
    mem_load: Option<u32>,
    proc_gpu_mem: HashMap<u32, (u64, u64)>,
}

fn classify_role(name: &str, cmd: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower == "llama-server.exe"
        || lower == "llama-server"
        || lower == "ollama_llama_server.exe"
        || lower == "ollama_llama_server"
    {
        return "runner";
    }
    if RUNNER_ARG_RX.is_match(cmd) {
        return "runner";
    }
    if SERVE_ARG_RX.is_match(cmd) {
        return "serve";
    }
    if lower == "ollama app.exe" || lower == "ollama app" {
        return "tray";
    }
    "client"
}

fn is_ollama_process(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "ollama"
        || lower == "ollama.exe"
        || lower == "llama-server"
        || lower == "llama-server.exe"
        || lower == "ollama_llama_server"
        || lower == "ollama_llama_server.exe"
        || lower == "ollama app"
        || lower == "ollama app.exe"
}

pub async fn run_system_collector(state: Arc<AppState>) {
    let (mut sys, mut extras) = tokio::task::spawn_blocking(|| {
        let mut sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything())
                .with_processes(ProcessRefreshKind::everything()),
        );
        sys.refresh_cpu_all();
        sys.refresh_memory();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        let extras = PlatformExtras::init();
        (sys, extras)
    })
    .await
    .expect("sysinfo init");

    // Short warm-up interval so the very first CPU percentage reading is accurate (<250ms total!)
    sleep(Duration::from_millis(250)).await;

    let mut prev_io: HashMap<u32, (u64, u64, Instant)> = HashMap::new();

    loop {
        let tick_start = Instant::now();
        let (returned_sys, returned_extras, returned_io, sample) =
            tokio::task::spawn_blocking(move || {
                sys.refresh_cpu_all();
                sys.refresh_memory();
                sys.refresh_processes(ProcessesToUpdate::All, true);

                let extra = extras.sample();
                let now_inst = Instant::now();
                let now_ms = Utc::now().timestamp_millis();

                let cpus = sys.cpus();
                let logical = cpus.len().max(1);
                let cpu_name = cpus
                    .first()
                    .map(|c| c.brand().trim().to_string())
                    .filter(|s| !s.is_empty());
                let total_cpu = (sys.global_cpu_usage() as f64).clamp(0.0, 100.0);
                let cores: Vec<f64> = cpus
                    .iter()
                    .map(|c| ((c.cpu_usage() as f64).clamp(0.0, 100.0) * 10.0).round() / 10.0)
                    .collect();
                let mhz = {
                    let freqs: Vec<u64> = cpus
                        .iter()
                        .map(|c| c.frequency())
                        .filter(|&f| f > 0)
                        .collect();
                    if freqs.is_empty() {
                        None
                    } else {
                        Some(freqs.iter().sum::<u64>() / freqs.len() as u64)
                    }
                };

                let total_mem = sys.total_memory();
                let avail_mem = sys.available_memory();
                let total_swap = sys.total_swap();
                let used_swap = sys.used_swap();
                let mem_load = extra.mem_load.unwrap_or_else(|| {
                    if total_mem > 0 {
                        (((total_mem.saturating_sub(avail_mem)) as f64 / total_mem as f64) * 100.0)
                            .round() as u32
                    } else {
                        0
                    }
                });

                let mut procs = Vec::new();
                let mut alive_pids = Vec::new();

                for (pid, proc_info) in sys.processes() {
                    let name = proc_info.name().to_string_lossy().to_string();
                    if !is_ollama_process(&name) {
                        continue;
                    }
                    let pid_u32 = pid.as_u32();
                    alive_pids.push(pid_u32);

                    let cmd_full: String = proc_info
                        .cmd()
                        .iter()
                        .map(|s| s.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let role = classify_role(&name, &cmd_full);
                    let port = PORT_RX
                        .captures(&cmd_full)
                        .and_then(|c| c[1].parse::<u16>().ok());

                    let disk = proc_info.disk_usage();
                    let (io_read, io_write) = if let Some((pr, pw, pt)) = prev_io.get(&pid_u32) {
                        let dt = now_inst.duration_since(*pt).as_secs_f64().max(0.001);
                        let rb = disk.total_read_bytes.saturating_sub(*pr) as f64 / dt;
                        let wb = disk.total_written_bytes.saturating_sub(*pw) as f64 / dt;
                        (Some(rb), Some(wb))
                    } else {
                        (None, None)
                    };
                    prev_io.insert(
                        pid_u32,
                        (disk.total_read_bytes, disk.total_written_bytes, now_inst),
                    );

                    // sysinfo reports CPU% in 0..100*logical; normalize to 0..100% of machine (matching sampler.ps1)
                    let cpu_pct = ((proc_info.cpu_usage() as f64 / logical as f64).max(0.0) * 10.0)
                        .round()
                        / 10.0;
                    let started = DateTime::from_timestamp(proc_info.start_time() as i64, 0)
                        .map(|dt| dt.to_rfc3339());
                    let gpu_mem = extra.proc_gpu_mem.get(&pid_u32).copied();

                    procs.push(ProcessTelemetryWire {
                        pid: pid_u32,
                        name,
                        role: role.to_string(),
                        port,
                        cmd: if role == "runner" || role == "client" {
                            Some(cmd_full)
                        } else {
                            None
                        },
                        cpu: cpu_pct,
                        ws: proc_info.memory(),
                        priv_bytes: proc_info
                            .virtual_memory()
                            .min(proc_info.memory().saturating_mul(4)),
                        threads: proc_info.tasks().map(|t| t.len()).unwrap_or(1),
                        handles: 0,
                        started,
                        io_read,
                        io_write,
                        faults: None,
                        peak_ws: None,
                        gpu_ded: gpu_mem.map(|(d, _)| d),
                        gpu_shared: gpu_mem.map(|(_, s)| s),
                    });
                }

                prev_io.retain(|pid, _| alive_pids.contains(pid));
                procs.sort_by_key(|p| p.pid);

                let metric_label = if cfg!(target_os = "windows") {
                    "Rust Native / Win32".to_string()
                } else if cfg!(target_os = "macos") {
                    "Rust Native / Mach".to_string()
                } else {
                    "Rust Native / procfs".to_string()
                };

                let sample = SystemTelemetry {
                    t: now_ms,
                    cpu: CpuTelemetry {
                        name: cpu_name,
                        logical,
                        metric: metric_label,
                        total: (total_cpu * 10.0).round() / 10.0,
                        cores,
                        mhz,
                        power: extra.cpu_power_w,
                        energy_j: extra.cpu_energy_j,
                    },
                    mem: MemTelemetry {
                        load: mem_load,
                        total: total_mem,
                        avail: avail_mem,
                        commit_total: extra
                            .commit_total
                            .unwrap_or(total_mem.saturating_add(total_swap)),
                        commit_avail: extra.commit_avail.unwrap_or(
                            avail_mem.saturating_add(total_swap.saturating_sub(used_swap)),
                        ),
                        swap_total: (total_swap > 0).then_some(total_swap as f64),
                        swap_used: (total_swap > 0).then_some(used_swap as f64),
                        hard_faults: extra.hard_faults_sec,
                        pages_sec: extra.pages_sec,
                        faults: extra.faults_sec,
                    },
                    procs,
                };
                (sys, extras, prev_io, sample)
            })
            .await
            .expect("sysinfo tick");

        sys = returned_sys;
        extras = returned_extras;
        prev_io = returned_io;

        let procs_snapshot = sample.procs.clone();
        {
            let mut inner = state.inner.write().expect("state lock");
            inner
                .energy
                .update_cpu_energy(sample.cpu.energy_j, sample.cpu.power, sample.t);
            inner.sys = Some(sample);
            inner.sys_err = None;
        }
        state.sync_runners_from_procs(&procs_snapshot);

        let spent = tick_start.elapsed();
        if spent < Duration::from_secs(1) {
            sleep(Duration::from_secs(1) - spent).await;
        }
    }
}

impl PlatformExtras {
    #[cfg(windows)]
    fn init() -> Self {
        Self {
            win_pdh: windows_native::WinCounters::new(),
        }
    }

    #[cfg(not(windows))]
    fn init() -> Self {
        Self::default()
    }

    fn sample(&mut self) -> ExtraSample {
        let mut out = ExtraSample::default();

        #[cfg(target_os = "linux")]
        {
            self.sample_linux(&mut out);
        }
        #[cfg(target_os = "macos")]
        {
            self.sample_macos(&mut out);
        }
        #[cfg(windows)]
        {
            self.sample_windows(&mut out);
        }

        out
    }

    #[cfg(target_os = "linux")]
    fn sample_linux(&mut self, out: &mut ExtraSample) {
        let now = Instant::now();
        // 1. Hard page faults (pgmajfault) from /proc/vmstat
        if let Ok(vmstat) = std::fs::read_to_string("/proc/vmstat") {
            for line in vmstat.lines() {
                if let Some(rest) = line.strip_prefix("pgmajfault ")
                    && let Ok(val) = rest.trim().parse::<u64>()
                {
                    if let (Some(prev), Some(pt)) =
                        (self.last_hard_faults_total, self.last_hard_faults_t)
                    {
                        let dt = now.duration_since(pt).as_secs_f64().max(0.001);
                        out.hard_faults_sec = Some(val.saturating_sub(prev) as f64 / dt);
                    }
                    self.last_hard_faults_total = Some(val);
                    self.last_hard_faults_t = Some(now);
                    break;
                }
            }
        }

        // 2. Linux RAPL package energy from /sys/class/powercap/intel-rapl:*/energy_uj
        let mut total_uj: u64 = 0;
        let mut found = false;
        if let Ok(entries) = std::fs::read_dir("/sys/class/powercap") {
            for entry in entries.flatten() {
                let fname = entry.file_name().to_string_lossy().to_string();
                // Top-level sockets are intel-rapl:0, intel-rapl:1 (no second colon)
                if fname.starts_with("intel-rapl:") && fname.matches(':').count() == 1 {
                    let ej_path = entry.path().join("energy_uj");
                    if let Ok(raw) = std::fs::read_to_string(ej_path)
                        && let Ok(uj) = raw.trim().parse::<u64>()
                    {
                        total_uj = total_uj.saturating_add(uj);
                        found = true;
                    }
                }
            }
        }
        if found {
            if let (Some(prev_uj), Some(pt)) = (self.last_rapl_uj, self.last_rapl_t) {
                let dt = now.duration_since(pt).as_secs_f64().max(0.001);
                if total_uj >= prev_uj {
                    let delta_j = (total_uj - prev_uj) as f64 / 1_000_000.0;
                    self.cum_rapl_j += delta_j;
                    out.cpu_power_w = Some(delta_j / dt);
                    out.cpu_energy_j = Some(self.cum_rapl_j);
                }
            }
            self.last_rapl_uj = Some(total_uj);
            self.last_rapl_t = Some(now);
        }
    }

    #[cfg(target_os = "macos")]
    fn sample_macos(&mut self, out: &mut ExtraSample) {
        let now = Instant::now();
        if let Ok(res) = std::process::Command::new("vm_stat").output() {
            let text = String::from_utf8_lossy(&res.stdout);
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("Pageins:") {
                    let digits: String = rest.chars().filter(|c| c.is_ascii_digit()).collect();
                    if let Ok(val) = digits.parse::<u64>() {
                        if let (Some(prev), Some(pt)) =
                            (self.last_hard_faults_total, self.last_hard_faults_t)
                        {
                            let dt = now.duration_since(pt).as_secs_f64().max(0.001);
                            out.hard_faults_sec = Some(val.saturating_sub(prev) as f64 / dt);
                        }
                        self.last_hard_faults_total = Some(val);
                        self.last_hard_faults_t = Some(now);
                    }
                    break;
                }
            }
        }
    }

    #[cfg(windows)]
    fn sample_windows(&mut self, out: &mut ExtraSample) {
        if let Some((load, commit_total, commit_avail)) = windows_native::global_memory_status() {
            out.mem_load = Some(load);
            out.commit_total = Some(commit_total);
            out.commit_avail = Some(commit_avail);
        }
        if let Some(pdh) = self.win_pdh.as_mut() {
            pdh.collect(out);
        }
    }
}

#[cfg(windows)]
mod windows_native {
    use super::ExtraSample;
    use std::mem::MaybeUninit;
    use windows_sys::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PDH_MORE_DATA, PDH_RAW_COUNTER,
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhExpandWildCardPathW,
        PdhGetFormattedCounterValue, PdhGetRawCounterValue, PdhOpenQueryW,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn expand_wildcard(pattern: &str) -> Vec<String> {
        let wide = to_wide(pattern);
        let mut len: u32 = 0;
        let status = unsafe {
            PdhExpandWildCardPathW(
                std::ptr::null(),
                wide.as_ptr(),
                std::ptr::null_mut(),
                &mut len,
                0,
            )
        };
        if (status != 0 && status != PDH_MORE_DATA) || len < 2 {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        let status2 = unsafe {
            PdhExpandWildCardPathW(
                std::ptr::null(),
                wide.as_ptr(),
                buf.as_mut_ptr(),
                &mut len,
                0,
            )
        };
        if status2 != 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for slice in buf.split(|&c| c == 0) {
            if slice.is_empty() {
                break;
            }
            out.push(String::from_utf16_lossy(slice));
        }
        out
    }

    pub fn global_memory_status() -> Option<(u32, u64, u64)> {
        unsafe {
            let mut st = MaybeUninit::<MEMORYSTATUSEX>::zeroed();
            (*st.as_mut_ptr()).dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(st.as_mut_ptr()) != 0 {
                let s = st.assume_init();
                Some((s.dwMemoryLoad, s.ullTotalPageFile, s.ullAvailPageFile))
            } else {
                None
            }
        }
    }

    pub struct WinCounters {
        query: isize,
        hard_faults: Option<isize>,
        pages_sec: Option<isize>,
        faults_sec: Option<isize>,
        pkg_power: Vec<isize>,
        pkg_energy: Vec<isize>,
    }

    impl WinCounters {
        pub fn new() -> Option<Self> {
            unsafe {
                let mut query: isize = 0;
                if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
                    return None;
                }
                let add = |path: &str| -> Option<isize> {
                    let w = to_wide(path);
                    let mut h: isize = 0;
                    if PdhAddEnglishCounterW(query, w.as_ptr(), 0, &mut h) == 0 {
                        Some(h)
                    } else {
                        None
                    }
                };
                let hard_faults = add(r"\Memory\Pages Input/sec");
                let pages_sec = add(r"\Memory\Pages/sec");
                let faults_sec = add(r"\Memory\Page Faults/sec");
                let pkg_power: Vec<isize> = expand_wildcard(r"\Energy Meter(*_PKG)\Power")
                    .into_iter()
                    .filter_map(|p| add(&p))
                    .collect();
                let pkg_energy: Vec<isize> = expand_wildcard(r"\Energy Meter(*_PKG)\Energy")
                    .into_iter()
                    .filter_map(|p| add(&p))
                    .collect();
                let _ = PdhCollectQueryData(query);
                Some(Self {
                    query,
                    hard_faults,
                    pages_sec,
                    faults_sec,
                    pkg_power,
                    pkg_energy,
                })
            }
        }

        fn read_double(counter: isize) -> Option<f64> {
            unsafe {
                let mut val = MaybeUninit::<PDH_FMT_COUNTERVALUE>::zeroed();
                if PdhGetFormattedCounterValue(
                    counter,
                    PDH_FMT_DOUBLE,
                    std::ptr::null_mut(),
                    val.as_mut_ptr(),
                ) == 0
                {
                    let v = val.assume_init().Anonymous.doubleValue;
                    v.is_finite().then_some(v)
                } else {
                    None
                }
            }
        }

        fn read_raw_i64(counter: isize) -> Option<i64> {
            unsafe {
                let mut raw = MaybeUninit::<PDH_RAW_COUNTER>::zeroed();
                if PdhGetRawCounterValue(counter, std::ptr::null_mut(), raw.as_mut_ptr()) == 0 {
                    Some(raw.assume_init().FirstValue)
                } else {
                    None
                }
            }
        }

        pub fn collect(&mut self, out: &mut ExtraSample) {
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return;
                }
            }
            out.hard_faults_sec = self.hard_faults.and_then(Self::read_double);
            out.pages_sec = self.pages_sec.and_then(Self::read_double);
            out.faults_sec = self.faults_sec.and_then(Self::read_double);

            if !self.pkg_power.is_empty() {
                let sum_mw: f64 = self
                    .pkg_power
                    .iter()
                    .filter_map(|&h| Self::read_double(h))
                    .filter(|&v| v >= 0.0)
                    .sum();
                out.cpu_power_w = Some(sum_mw / 1000.0);
            }
            if !self.pkg_energy.is_empty() {
                let sum_j: f64 = self
                    .pkg_energy
                    .iter()
                    .filter_map(|&h| Self::read_raw_i64(h))
                    .filter(|&v| v >= 0)
                    .map(|raw| raw as f64 * 3.6e-9) // pWh -> J
                    .sum();
                out.cpu_energy_j = Some(sum_j);
            }
        }
    }

    impl Drop for WinCounters {
        fn drop(&mut self) {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
        }
    }
}
