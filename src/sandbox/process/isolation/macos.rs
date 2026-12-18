use super::{check_deny, lower_limit, Result};
use std::{io, mem::size_of, sync::mpsc, thread, time::Duration};

// The platform's named profile is deprecated. A restricted launch must fail
// on an unsupported OS or inside an incompatible existing sandbox. No custom
// profile text, shell command, or guest-controlled entitlement is accepted.
pub const PROFILE: &str = "macos-pure-computation-v2";
unsafe extern "C" {
    // The SDK exports a C char array. Its symbol is the address of the
    // first byte, not a pointer stored in that array.
    static kSBXProfilePureComputation: libc::c_char;
    fn sandbox_init(
        profile: *const libc::c_char,
        flags: u64,
        error: *mut *mut libc::c_char,
    ) -> libc::c_int;
    fn sandbox_free_error(error: *mut libc::c_char);
}

fn close_extra_fds() -> Result<()> {
    // Run in the newly exec'd single-threaded CLI before constructing a
    // bridge. Request one more entry than the measured table size.
    let item = size_of::<libc::proc_fdinfo>();
    let pid = std::process::id() as i32;
    // SAFETY: the null pointer and zero capacity request the required size.
    let count =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if count <= 0 || count > 1 << 20 {
        return Err("cannot bound inherited descriptors".into());
    }
    let mut table = Vec::<libc::proc_fdinfo>::with_capacity(count as usize / item + 1);
    let cap = (table.capacity() * item) as i32;
    // SAFETY: proc_pidinfo writes no more than cap bytes. Only complete,
    // reported entries of this C integer record type are ever read.
    let used = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDLISTFDS,
            0,
            table.as_mut_ptr().cast(),
            cap,
        )
    };
    if used <= 0 || used >= cap || used as usize % item != 0 {
        return Err("invalid inherited descriptor list".into());
    }
    unsafe { table.set_len(used as usize / item) };
    for fd in table {
        // SAFETY: inherited extras have no owners in the new CLI.
        if fd.proc_fd > 2 && unsafe { libc::close(fd.proc_fd) } != 0 {
            return Err("could not close inherited descriptor".into());
        }
    }
    Ok(())
}

pub(super) fn enter(_: u64) -> Result<()> {
    let binary = std::env::current_exe().map_err(|e| e.to_string())?;
    close_extra_fds()?;
    lower_limit(libc::RLIMIT_CORE, 0)?;
    // SAFETY: kSBXProfilePureComputation is the fixed, named profile from
    // <sandbox.h>. Only the system-allocated error string is released.
    unsafe {
        let mut error = std::ptr::null_mut();
        let ok = sandbox_init(&raw const kSBXProfilePureComputation, 1, &mut error) == 0;
        if !error.is_null() {
            sandbox_free_error(error);
        }
        if !ok {
            return Err("macOS computation isolation unavailable".into());
        }
    }
    check_deny(&binary)
}

fn resident(pid: i32) -> io::Result<u64> {
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = size_of::<libc::proc_taskinfo>() as i32;
    // SAFETY: the kernel must initialize the entire C struct before use.
    unsafe {
        if libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        ) != size
        {
            return Err(io::Error::last_os_error());
        }
        Ok(info.assume_init().pti_resident_size)
    }
}

/// Query the kernel's lifetime high water mark even if a transient allocation
/// has already been released. Physical footprint and RSS use different OS
/// accounting rules, so keep the sampled RSS guard too.
fn footprint(pid: i32) -> io::Result<u64> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: RUSAGE_INFO_V4 specifies this exact output type. The final
    // parameter is typed as a pointer to the opaque SDK rusage_info_t.
    let result =
        unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, info.as_mut_ptr().cast()) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the query succeeded, and unused numeric fields were zeroed.
    let info = unsafe { info.assume_init() };
    let peak = info.ri_lifetime_max_phys_footprint;
    if peak == 0 {
        return Err(io::Error::other("missing lifetime footprint"));
    }
    Ok(peak.max(info.ri_phys_footprint))
}

pub(in crate::sandbox::process) struct Monitor {
    stop: mpsc::Sender<()>,
    thread: Option<thread::JoinHandle<()>>,
    limit: u64,
}
impl Monitor {
    pub(super) fn start(pid: u32, limit: u64) -> Result<Self> {
        let pid = pid as i32;
        let (tx, rx) = mpsc::channel();
        if resident(pid).map_err(|e| format!("worker resident size: {e}"))? > limit {
            return Err("worker exceeds resident memory limit".into());
        }
        let task = thread::Builder::new()
            .name("ink-worker-memory".into())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    rx.recv_timeout(Duration::from_millis(10))
                {
                    if !matches!(resident(pid), Ok(n) if n<=limit)
                        || !matches!(footprint(pid), Ok(n) if n<=limit)
                    {
                        // SAFETY: Process owns the unreaped child. Its drop
                        // joins us *before* waiting, preventing PID reuse.
                        unsafe {
                            libc::kill(pid, libc::SIGKILL);
                        }
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            stop: tx,
            thread: Some(task),
            limit,
        })
    }
    pub(super) fn check(&self, pid: u32) -> Result<()> {
        let peak = footprint(pid as i32).map_err(|e| format!("worker physical footprint: {e}"))?;
        if peak > self.limit {
            return Err("worker exceeded physical footprint limit".into());
        }
        Ok(())
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn peak_footprint_survives_release() {
        let pid = std::process::id() as i32;
        let before = super::footprint(pid).unwrap();
        let mut transient = vec![0u8; 8 << 20];
        for chunk in transient.chunks_mut(4096) {
            chunk[0] = 1;
        }
        std::hint::black_box(&transient);
        let during = super::footprint(pid).unwrap();
        drop(transient);
        let after = super::footprint(pid).unwrap();
        assert!(before > 0 && after >= during && during >= before);
    }
}
