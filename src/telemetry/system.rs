use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System,
    UpdateKind,
};
use tokio::time::sleep;

use crate::models::{CpuTelemetry, MemTelemetry, ProcessTelemetryWire, SystemTelemetry};
use crate::state::AppState;

#[derive(Default)]
struct PlatformExtras {
    #[cfg(not(windows))]
    last_hard_faults_total: Option<u64>,
    #[cfg(not(windows))]
    last_hard_faults_t: Option<Instant>,
    #[cfg(target_os = "linux")]
    last_rapl: Option<(
        Instant,
        std::collections::BTreeMap<std::path::PathBuf, RaplCounter>,
    )>,
    #[cfg(target_os = "linux")]
    cum_rapl_j: f64,
    #[cfg(windows)]
    win_pdh: Option<windows_native::WinCounters>,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
struct RaplCounter {
    energy_uj: u64,
    max_uj: Option<u64>,
}

#[cfg(target_os = "linux")]
impl RaplCounter {
    fn delta(self, previous: Self) -> Option<u64> {
        if self.energy_uj >= previous.energy_uj {
            Some(self.energy_uj - previous.energy_uj)
        } else {
            let max = self.max_uj.filter(|&max| {
                Some(max) == previous.max_uj && max > previous.energy_uj && max > self.energy_uj
            })?;
            Some(max - previous.energy_uj + self.energy_uj)
        }
    }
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

fn classify_role(name: &str, subcommand: Option<&str>) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower == "llama-server.exe"
        || lower == "llama-server"
        || lower == "ollama_llama_server.exe"
        || lower == "ollama_llama_server"
    {
        return "runner";
    }
    if subcommand == Some("runner") {
        return "runner";
    }
    if subcommand == Some("serve") {
        return "serve";
    }
    if lower == "ollama app.exe" || lower == "ollama app" {
        return "tray";
    }
    "client"
}

fn runner_port(args: &[std::borrow::Cow<'_, str>]) -> Option<u16> {
    args.iter()
        .enumerate()
        .skip(1)
        .filter_map(|(i, arg)| {
            if arg == "--port" {
                args.get(i + 1).map(|s| s.as_ref())
            } else {
                arg.strip_prefix("--port=")
            }
        })
        .filter_map(|port| port.parse().ok())
        .rfind(|&port| port > 0)
}

/// Redact at collection time, before command text can reach a snapshot,
/// parsed flags, LAN client or recording. Client argv is never published.
fn runner_command(args: &[std::borrow::Cow<'_, str>]) -> String {
    let mut redact_next = false;
    let mut out = Vec::with_capacity(args.len());
    for arg in args {
        if redact_next {
            out.push("[redacted]".into());
            redact_next = false;
            continue;
        }
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_ref(), false), |(f, _)| (f, true));
        if matches!(
            flag,
            "--api-key"
                | "--api-key-file"
                | "--hf-token"
                | "-hft"
                | "--access-token"
                | "--mcp-server"
                | "--mcp-servers"
                | "--model-url"
                | "-mu"
                | "--rpc-key"
                | "--prompt"
                | "-p"
                | "--system-prompt"
                | "-sys"
                | "--chat-template"
                | "--chat-template-kwargs"
                | "--initial-prompt"
                | "--json-schema"
                | "--grammar"
                | "--reasoning-budget-message"
                | "--password"
                | "--token"
        ) {
            if inline {
                out.push(format!("{flag}=[redacted]"));
            } else {
                out.push(flag.to_owned());
                redact_next = true;
            }
        } else if arg.contains(char::is_whitespace) {
            out.push(format!("\"{arg}\""));
        } else {
            out.push(arg.to_string());
        }
    }
    out.join(" ")
}

/// Resolve parentage within the same process snapshot. A private server's
/// log cannot identify another service's runners even for the same digest.
fn in_scope(mut pid: u32, root: Option<u32>, parent: impl Fn(u32) -> Option<u32>) -> bool {
    let Some(root) = root else { return true };
    for _ in 0..32 {
        if pid == root {
            return true;
        }
        match parent(pid) {
            Some(next) if next != 0 && next != pid => pid = next,
            _ => return false,
        }
    }
    false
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

#[cfg(target_os = "linux")]
fn process_memory_and_threads(pid: u32) -> (Option<u64>, Option<usize>) {
    let threads = std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("Threads:")?.trim().parse().ok())
        });
    let private_resident = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
        .ok()
        .and_then(|smaps| {
            smaps
                .lines()
                .filter_map(|line| {
                    let (field, value) = line.split_once(':')?;
                    if matches!(field, "Private_Clean" | "Private_Dirty" | "Private_Hugetlb") {
                        value.split_whitespace().next()?.parse::<u64>().ok()
                    } else {
                        None
                    }
                })
                .reduce(u64::saturating_add)
                .map(|kib| kib.saturating_mul(1024))
        });
    (private_resident, threads)
}

#[cfg(not(target_os = "linux"))]
fn process_memory_and_threads(_pid: u32) -> (Option<u64>, Option<usize>) {
    (None, None)
}

pub async fn run_system_collector(state: Arc<AppState>) {
    let owner = state.private_ollama_pid;
    let process_kind = ProcessRefreshKind::nothing()
        .with_cpu()
        .with_memory()
        .with_disk_usage()
        .with_cmd(UpdateKind::OnlyIfNotSet);
    let (mut sys, mut extras) = tokio::task::spawn_blocking(move || {
        let sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything())
                .with_processes(process_kind),
        );
        let extras = PlatformExtras::init();
        (sys, extras)
    })
    .await
    .expect("sysinfo init");

    sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL).await;

    let mut prev_io: HashMap<(u32, u64), (u64, u64, Instant)> = HashMap::new();

    loop {
        let tick_start = Instant::now();
        let (returned_sys, returned_extras, returned_io, sample) =
            tokio::task::spawn_blocking(move || {
                sys.refresh_cpu_all();
                sys.refresh_memory();
                sys.refresh_processes_specifics(ProcessesToUpdate::All, true, process_kind);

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
                let avail_mem = available_bytes(&sys);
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
                let mut alive_pids = std::collections::HashSet::new();

                for (pid, proc_info) in sys.processes() {
                    let name = proc_info.name().to_string_lossy().to_string();
                    if !is_ollama_process(&name) {
                        continue;
                    }
                    let pid_u32 = pid.as_u32();
                    if !in_scope(pid_u32, owner, |current| {
                        let child = sys.process(sysinfo::Pid::from_u32(current))?;
                        let id = child.parent()?;
                        let parent = sys.process(id)?;
                        (parent.start_time() <= child.start_time()).then(|| id.as_u32())
                    }) {
                        continue;
                    }
                    let process_key = (pid_u32, proc_info.start_time());
                    alive_pids.insert(process_key);

                    let args: Vec<_> = proc_info
                        .cmd()
                        .iter()
                        .map(|s| s.to_string_lossy())
                        .collect();
                    let role = classify_role(&name, args.get(1).map(|s| s.as_ref()));
                    let (port, cmd) = if role == "runner" {
                        (runner_port(&args), Some(runner_command(&args)))
                    } else {
                        (None, None)
                    };

                    let disk = proc_info.disk_usage();
                    let (io_read, io_write) = if let Some((pr, pw, pt)) = prev_io.get(&process_key)
                    {
                        let dt = now_inst.duration_since(*pt).as_secs_f64().max(0.001);
                        let rate =
                            |curr: u64, prev| curr.checked_sub(prev).map(|bytes| bytes as f64 / dt);
                        (
                            rate(disk.total_read_bytes, *pr),
                            rate(disk.total_written_bytes, *pw),
                        )
                    } else {
                        (None, None)
                    };
                    prev_io.insert(
                        process_key,
                        (disk.total_read_bytes, disk.total_written_bytes, now_inst),
                    );

                    // sysinfo reports CPU% in 0..100*logical; normalize to 0..100% of machine (matching sampler.ps1)
                    let cpu_pct =
                        ((proc_info.cpu_usage() as f64 / logical as f64).clamp(0.0, 100.0) * 10.0)
                            .round()
                            / 10.0;
                    let started = DateTime::from_timestamp(proc_info.start_time() as i64, 0)
                        .map(|dt| dt.to_rfc3339());
                    let gpu_mem = extra.proc_gpu_mem.get(&pid_u32).copied();
                    let (priv_bytes, threads) = process_memory_and_threads(pid_u32);

                    procs.push(ProcessTelemetryWire {
                        pid: pid_u32,
                        name,
                        role: role.to_string(),
                        port,
                        cmd,
                        cpu: cpu_pct,
                        ws: proc_info.memory(),
                        priv_bytes,
                        threads,
                        handles: None,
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

        // Powercap top-level package counters, excluding subzones to avoid double counting.
        let mut current = std::collections::BTreeMap::new();
        if let Ok(entries) = std::fs::read_dir("/sys/class/powercap") {
            for entry in entries.flatten() {
                let fname = entry.file_name().to_string_lossy().to_string();
                if let Some(id) = fname
                    .strip_prefix("intel-rapl:")
                    .or_else(|| fname.strip_prefix("amd-rapl:"))
                    && id.parse::<u32>().is_ok()
                {
                    let path = entry.path();
                    let read_counter = |name| {
                        std::fs::read_to_string(path.join(name))
                            .ok()?
                            .trim()
                            .parse()
                            .ok()
                    };
                    if let Some(energy_uj) = read_counter("energy_uj") {
                        current.insert(
                            path.clone(),
                            RaplCounter {
                                energy_uj,
                                max_uj: read_counter("max_energy_range_uj"),
                            },
                        );
                    }
                }
            }
        }
        if !current.is_empty()
            && let Some((previous_t, previous)) = &self.last_rapl
            && previous.len() == current.len()
        {
            let dt = now.duration_since(*previous_t).as_secs_f64();
            // After suspend a counter might have wrapped more than once. A multi-kW delta
            // for a single socket also indicates a reset or a change of counter source.
            if (0.001..=10.0).contains(&dt)
                && let Some(total_uj) = current.iter().try_fold(0_u64, |total, (path, counter)| {
                    let delta = counter.delta(*previous.get(path)?)?;
                    (delta as f64 <= dt * 5_000.0 * 1_000_000.0)
                        .then(|| total.saturating_add(delta))
                })
            {
                let delta_j = total_uj as f64 / 1_000_000.0;
                self.cum_rapl_j += delta_j;
                out.cpu_power_w = Some(delta_j / dt);
                out.cpu_energy_j = Some(self.cum_rapl_j);
            }
        }
        self.last_rapl = (!current.is_empty()).then_some((now, current));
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

/// Both the cockpit and Lab use the same headroom estimate. On macOS,
/// sysinfo 0.33 subtracts the compressor from free + inactive + purgeable,
/// which can report zero even when GiB of cache can be reclaimed. Use the
/// free + inactive convention from psutil. This is *not* a pressure signal.
/// https://github.com/giampaolo/psutil/blob/master/psutil/_psosx.py
pub(crate) fn available_bytes(sys: &sysinfo::System) -> u64 {
    #[cfg(target_os = "macos")]
    if let Some(bytes) = mac_available_bytes().filter(|n| *n <= sys.total_memory()) {
        return bytes;
    }
    sys.available_memory()
}

#[cfg(target_os = "macos")]
#[allow(deprecated)] // libc exposes the same Mach bindings used by sysinfo.
fn mac_available_bytes() -> Option<u64> {
    // Keep a single host send right for the lifetime of this process.
    static HOST: std::sync::OnceLock<libc::mach_port_t> = std::sync::OnceLock::new();
    // SAFETY: all fields are integers, the out pointer and count describe one
    // vm_statistics64 struct in Mach integer units. Read only after success.
    unsafe {
        let host = *HOST.get_or_init(|| libc::mach_host_self());
        let mut stats: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let rc = libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            std::ptr::addr_of_mut!(stats).cast(),
            &mut count,
        );
        if rc != libc::KERN_SUCCESS {
            return None;
        }
        let size = u64::try_from(libc::sysconf(libc::_SC_PAGESIZE)).ok()?;
        vm_headroom(&stats, count, size)
    }
}

#[cfg(target_os = "macos")]
fn vm_headroom(stats: &libc::vm_statistics64, count: u32, page_size: u64) -> Option<u64> {
    // XNU can return an earlier revision of the structure. The reported count
    // is in integer_t words. Only read fields covered by that revision.
    // https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/kern/host.c
    let required =
        std::mem::offset_of!(libc::vm_statistics64, inactive_count) + size_of::<libc::natural_t>();
    if page_size == 0
        || count > libc::HOST_VM_INFO64_COUNT
        || count as usize * size_of::<libc::integer_t>() < required
    {
        return None;
    }
    // free_count already includes speculative pages.
    (u64::from(stats.free_count) + u64::from(stats.inactive_count)).checked_mul(page_size)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn mach_headroom_accepts_older_revisions_and_rejects_truncation() {
    // SAFETY: a zero-initialized Mach VM statistics record contains integers only.
    let mut stats: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    stats.free_count = 120;
    stats.inactive_count = 380;
    stats.compressor_page_count = 600;
    for words in [
        3,
        libc::HOST_VM_INFO64_COUNT - 2,
        libc::HOST_VM_INFO64_COUNT,
    ] {
        assert_eq!(vm_headroom(&stats, words, 16384), Some(500 * 16384));
    }
    assert_eq!(vm_headroom(&stats, 2, 16384), None);
    assert_eq!(
        vm_headroom(&stats, libc::HOST_VM_INFO64_COUNT + 1, 16384),
        None
    );
    assert_eq!(vm_headroom(&stats, 3, 0), None);
    assert_eq!(vm_headroom(&stats, 3, u64::MAX), None);
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn mach_available_memory_fits_physical_ram() {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    assert!(sys.total_memory() > 0);
    // Some VMs withhold Mach counters entirely. The collector must then use
    // the sysinfo fallback, keeping the same admission and pressure limits.
    if let Some(bytes) = mac_available_bytes() {
        assert!(bytes <= sys.total_memory());
    }
    assert!(available_bytes(&sys) <= sys.total_memory());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_engine_excludes_peer_runners_and_unrelated_lab_jobs() {
        // 1 owns private Ollama 10 and a separate test process 20.
        // 30 is a second independent server with the same model.
        let parent = |pid| match pid {
            10 | 20 => Some(1),
            11 => Some(10),
            12 => Some(11),
            21 => Some(20),
            31 => Some(30),
            _ => None,
        };
        for pid in [10, 11, 12] {
            assert!(in_scope(pid, Some(10), parent));
        }
        for pid in [1, 20, 21, 30, 31, 99] {
            assert!(!in_scope(pid, Some(10), parent));
            assert!(in_scope(pid, None, parent));
        }
        assert!(!in_scope(42, Some(10), |p| Some(p ^ 1)));
    }

    #[test]
    fn redacts_runner_keys_and_prompt_arguments_before_sampling() {
        let args = [
            "llama-server",
            "--api-key",
            "private-key",
            "--hf-token=private-token",
            "--chat-template",
            "private template",
            "--model",
            "model path",
            "--port=1234",
            "--prompt=private text",
            "-hft",
            "private-access",
            "--ctx-size",
            "4096",
        ]
        .map(std::borrow::Cow::Borrowed);
        let command = runner_command(&args);
        assert!(!command.contains("private"));
        let flags = crate::state::parse_flags(&command);
        assert_eq!(flags["--ctx-size"], "4096");
        assert_eq!(flags["--port"], "1234");
        assert_eq!(flags["--model"], "model path");
        assert_eq!(flags["--api-key"], "[redacted]");
        assert_eq!(flags["--hf-token"], "[redacted]");
    }

    #[test]
    fn detects_runner_subcommands_and_explicit_port_arguments() {
        assert_eq!(classify_role("ollama", Some("run")), "client");
        assert_eq!(classify_role("ollama.EXE", Some("runner")), "runner");
        assert_eq!(classify_role("llama-server", None), "runner");
        let args = [
            "/apps/ollama",
            "runner",
            "--model",
            "/my path/blob",
            "--port=49462",
        ]
        .into_iter()
        .map(std::borrow::Cow::Borrowed)
        .collect::<Vec<_>>();
        assert_eq!(runner_port(&args), Some(49462));
        let args = [
            "/apps/ollama",
            "runner",
            "--not-a-port=123",
            "--port",
            "65536",
        ]
        .into_iter()
        .map(std::borrow::Cow::Borrowed)
        .collect::<Vec<_>>();
        assert_eq!(runner_port(&args), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn computes_powercap_wraparound_only_with_a_stable_range() {
        let before = RaplCounter {
            energy_uj: 990,
            max_uj: Some(1000),
        };
        let wrapped = RaplCounter {
            energy_uj: 10,
            max_uj: Some(1000),
        };
        assert_eq!(wrapped.delta(before), Some(20));
        assert_eq!(
            RaplCounter {
                max_uj: None,
                ..wrapped
            }
            .delta(before),
            None
        );
    }
}

#[cfg(windows)]
mod windows_native {
    use super::ExtraSample;
    use std::mem::MaybeUninit;
    use windows_sys::Win32::System::Performance::{
        PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
        PDH_MORE_DATA, PDH_RAW_COUNTER, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
        PdhExpandWildCardPathW, PdhGetFormattedCounterValue, PdhGetRawCounterValue, PdhOpenQueryW,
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
                    let val = val.assume_init();
                    let v = val.Anonymous.doubleValue;
                    (matches!(val.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA)
                        && v.is_finite()
                        && v >= 0.0)
                        .then_some(v)
                } else {
                    None
                }
            }
        }

        fn read_raw_i64(counter: isize) -> Option<i64> {
            unsafe {
                let mut raw = MaybeUninit::<PDH_RAW_COUNTER>::zeroed();
                if PdhGetRawCounterValue(counter, std::ptr::null_mut(), raw.as_mut_ptr()) == 0 {
                    let raw = raw.assume_init();
                    (matches!(raw.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA)
                        && raw.FirstValue >= 0)
                        .then_some(raw.FirstValue)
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
                out.cpu_power_w = self
                    .pkg_power
                    .iter()
                    .try_fold(0.0, |sum, &h| Some(sum + Self::read_double(h)?))
                    .map(|sum_mw| sum_mw / 1000.0);
            }
            if !self.pkg_energy.is_empty() {
                out.cpu_energy_j = self.pkg_energy.iter().try_fold(0.0, |sum, &h| {
                    Some(sum + Self::read_raw_i64(h)? as f64 * 3.6e-9)
                }); // pWh -> J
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
