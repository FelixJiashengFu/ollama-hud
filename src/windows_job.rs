//! Keep a temporary process tree scoped to its HUD owner, even if the HUD
//! is terminated externally while the child has inherited an open pipe.
use anyhow::{Context, Result, ensure};
use tokio::process::Child;

pub fn contain(child: &Child) -> Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::*;
    // SAFETY: this is a fresh unnamed job. Our own child is the only process
    // we add. Closing the last handle releases its descendants on HUD exit.
    unsafe {
        let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        ensure!(!h.is_null(), "Unable to create a private process job");
        let owner = OwnedHandle::from_raw_handle(h);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        ensure!(
            SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                std::ptr::addr_of!(limits).cast(),
                std::mem::size_of_val(&limits) as u32
            ) != 0,
            "Could not configure job containment"
        );
        ensure!(
            AssignProcessToJobObject(h, child.raw_handle().context("Runner already stopped")?) != 0,
            "Process containment unavailable"
        );
        Ok(owner)
    }
}
