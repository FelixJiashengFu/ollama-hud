//! Platform-specific evidence. Missing permission is a missing measurement.
use sysinfo::{Pid, System};

/// A sampler belongs to a single runner lifetime. On Windows retain the
/// kernel process handle rather than repeatedly resolving a recyclable PID.
pub(super) struct RunnerMemory {
    pid: Pid,
    #[cfg(windows)]
    handle: std::os::windows::io::OwnedHandle,
    #[cfg(not(windows))]
    parent: Option<Pid>,
}

#[cfg(windows)]
impl RunnerMemory {
    pub(super) fn open(pid: Pid, _parent: Option<Pid>) -> Option<Self> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        };
        // SAFETY: query and zero-time wait only, never read the model's
        // address space. A successful OpenProcess returns one owned handle.
        let handle = unsafe {
            let raw = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid.as_u32(),
            );
            if raw.is_null() {
                return None;
            }
            OwnedHandle::from_raw_handle(raw)
        };
        Some(Self { pid, handle })
    }

    pub(super) fn bytes(&self, _sys: &mut System) -> Option<u64> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::WAIT_TIMEOUT,
            System::{
                ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
                Threading::{GetProcessId, WaitForSingleObject},
            },
        };
        let handle = self.handle.as_raw_handle();
        // SAFETY: self keeps the process object alive. Both waits are
        // nonblocking. Reject exit during the read and all API failures.
        unsafe {
            if GetProcessId(handle) != self.pid.as_u32()
                || WaitForSingleObject(handle, 0) != WAIT_TIMEOUT
            {
                return None;
            }
            let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            counters.cb = size;
            if K32GetProcessMemoryInfo(handle, &mut counters, size) == 0
                || WaitForSingleObject(handle, 0) != WAIT_TIMEOUT
            {
                return None;
            }
            // PeakWorkingSetSize covers the entire process lifetime.
            // Only the instantaneous working set belongs in this window.
            (counters.WorkingSetSize > 0).then_some(counters.WorkingSetSize as u64)
        }
    }
}

#[cfg(not(windows))]
impl RunnerMemory {
    pub(super) fn open(pid: Pid, parent: Option<Pid>) -> Option<Self> {
        (pid.as_u32() > 0).then_some(Self { pid, parent })
    }

    pub(super) fn bytes(&self, sys: &mut System) -> Option<u64> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
        let refreshed = sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[self.pid]),
            true,
            ProcessRefreshKind::nothing().with_memory(),
        );
        let process = sys.process(self.pid)?;
        if refreshed == 0 || self.parent.is_some() && process.parent() != self.parent {
            return None;
        }
        let bytes = process.memory();
        (bytes > 0).then_some(bytes)
    }
}

#[cfg(windows)]
pub fn swap(_sys: &System) -> Option<f64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{ENUM_PAGE_FILE_INFORMATION, EnumPageFilesW},
        SystemInformation::{GetSystemInfo, SYSTEM_INFO},
    };
    unsafe extern "system" fn sum(
        ctx: *mut std::ffi::c_void,
        info: *mut ENUM_PAGE_FILE_INFORMATION,
        _file: *const u16,
    ) -> i32 {
        if ctx.is_null() || info.is_null() {
            return 0;
        }
        // SAFETY: EnumPageFilesW calls synchronously with our unique stack
        // accumulator and a valid page-file record. Filenames are not retained.
        unsafe {
            *(ctx.cast::<u64>()) += (*info).TotalInUse as u64;
        }
        1
    }
    let mut pages = 0u64;
    // SAFETY: the callback and local structures remain live for the entire call.
    unsafe {
        let mut info: SYSTEM_INFO = std::mem::zeroed();
        GetSystemInfo(&mut info);
        let ok = EnumPageFilesW(Some(sum), std::ptr::addr_of_mut!(pages).cast());
        (ok != 0).then_some(pages as f64 * f64::from(info.dwPageSize) / 1048576.)
    }
}
#[cfg(not(windows))]
pub fn swap(sys: &System) -> Option<f64> {
    Some(sys.used_swap() as f64 / 1048576.)
}

#[cfg(target_os = "linux")]
pub fn rapl() -> Option<f64> {
    // Package 0 only. Nested power domains would double count energy.
    std::fs::read_to_string("/sys/class/powercap/intel-rapl:0/energy_uj")
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(|v| v as f64 / 1_000_000.)
}
#[cfg(not(target_os = "linux"))]
pub fn rapl() -> Option<f64> {
    None
}

#[cfg(target_os = "macos")]
pub async fn thermal() -> Option<bool> {
    let out = tokio::time::timeout(
        std::time::Duration::from_millis(650),
        tokio::process::Command::new("/usr/bin/pmset")
            .args(["-g", "therm"])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find(|s| s.contains("CPU_Speed_Limit"))
        .and_then(|s| s.split_once('=')?.1.trim().parse::<u64>().ok())
        .map(|n| n < 80)
}
#[cfg(not(target_os = "macos"))]
pub async fn thermal() -> Option<bool> {
    None
}

#[cfg(target_os = "macos")]
pub fn pressure() -> Option<&'static str> {
    let mut level: i32 = 0;
    let mut size = std::mem::size_of_val(&level);
    // SAFETY: integer output buffer of the declared size, no new value.
    let result = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            std::ptr::addr_of_mut!(level).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 || size != std::mem::size_of_val(&level) {
        return None;
    }
    match level {
        1 => Some("normal"),
        2 => Some("warning"),
        4 => Some("critical"),
        _ => None,
    }
}
#[cfg(not(target_os = "macos"))]
pub fn pressure() -> Option<&'static str> {
    None
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub fn gpu_name() -> Option<String> {
    let v = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()?;
    v.status
        .success()
        .then(|| String::from_utf8_lossy(&v.stdout).trim().to_string())
}
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
pub fn gpu_name() -> Option<String> {
    None
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn working_set_requires_the_same_pid_as_the_owned_handle() {
        let pid = std::process::id();
        let mut target = RunnerMemory::open(Pid::from_u32(pid), None).unwrap();
        let mut sys = System::new();
        assert!(target.bytes(&mut sys).is_some_and(|b| b > 0));
        target.pid = Pid::from_u32(pid.wrapping_add(1));
        assert!(target.bytes(&mut sys).is_none());
    }
}
