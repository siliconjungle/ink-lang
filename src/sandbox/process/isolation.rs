//! Native containment for a single trusted worker binary. No executable,
//! path, operating system policy, or budget comes from guest data.
use super::Result;
use std::{
    io::{Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
};

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64"),
    target_endian = "little",
    target_pointer_width = "64"
))]
#[path = "isolation/linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "isolation/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "isolation/windows.rs"]
mod platform;
#[cfg(not(any(
    target_os = "macos",
    windows,
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64"),
        target_endian = "little",
        target_pointer_width = "64"
    )
)))]
mod platform {
    pub const PROFILE: &str = "unavailable";
    pub(super) fn enter(_: u64) -> super::Result<()> {
        Err("unsupported native isolation platform".into())
    }
}
pub(super) use platform::PROFILE;
type Pipes = (Process, Box<dyn Write + Send>, Box<dyn Read + Send>);

pub(in crate::sandbox::process) enum Process {
    Standard {
        child: Child,
        #[cfg(target_os = "macos")]
        monitor: Option<platform::Monitor>,
    },
    #[cfg(windows)]
    Container { _guard: platform::Container },
}
#[cfg(target_os = "macos")]
impl Process {
    pub(super) fn check_memory(&self) -> Result<()> {
        let Self::Standard { child, monitor } = self;
        if let Some(monitor) = monitor {
            monitor.check(child.id())?;
        }
        Ok(())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        match self {
            Self::Standard {
                child,
                #[cfg(target_os = "macos")]
                monitor,
            } => {
                #[cfg(target_os = "macos")]
                drop(monitor.take());
                let _ = child.kill();
                let _ = child.wait();
            }
            #[cfg(windows)]
            Self::Container { .. } => {} // The job handle and child have their own guard.
        }
    }
}

pub(super) fn launch(path: &Path, limit: Option<u64>) -> Result<Pipes> {
    let mut cmd = Command::new(path);
    cmd.args(["sandbox", "worker", "--stdio"]).env_clear();
    if let Some(memory) = limit {
        #[cfg(windows)]
        return platform::launch(path, memory);
        #[cfg(not(windows))]
        {
            if PROFILE == "unavailable" {
                return Err("native isolation unavailable on this target".into());
            }
            cmd.arg("--isolated")
                .arg(memory.to_string())
                .current_dir("/");
        }
    }
    let child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start sandbox worker: {e}"))?;
    let mut guarded = Process::Standard {
        child,
        #[cfg(target_os = "macos")]
        monitor: None,
    };
    match &mut guarded {
        Process::Standard {
            child,
            #[cfg(target_os = "macos")]
            monitor,
        } => {
            #[cfg(target_os = "macos")]
            if let Some(bytes) = limit {
                *monitor = Some(platform::Monitor::start(child.id(), bytes)?);
            }
            let output = child.stdout.take().ok_or("missing worker output")?;
            let input = child.stdin.take().ok_or("missing worker input")?;
            Ok((guarded, Box::new(input), Box::new(output)))
        }
        #[cfg(windows)]
        Process::Container { .. } => unreachable!(),
    }
}

pub(super) fn enter(memory: u64) -> Result<()> {
    if memory == 0 || memory > isize::MAX as u64 {
        return Err("invalid isolated worker memory limit".into());
    }
    platform::enter(memory)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn lower_limit(resource: Resource, limit: u64) -> Result<()> {
    // SAFETY: both calls operate on the current process and a valid rlimit.
    // Retain tighter inherited limits, including the existing soft limit.
    unsafe {
        let mut r = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if libc::getrlimit(resource, &mut r) != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        r.rlim_cur = r.rlim_cur.min(r.rlim_max).min(limit as libc::rlim_t);
        r.rlim_max = r.rlim_cur;
        if libc::setrlimit(resource, &r) != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    Ok(())
}
#[cfg(all(target_os = "linux", target_env = "gnu"))]
type Resource = libc::__rlimit_resource_t;
#[cfg(any(target_os = "macos", all(target_os = "linux", not(target_env = "gnu"))))]
type Resource = libc::c_int;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn check_deny(binary: &Path) -> Result<()> {
    // Never contact a server or accept a guest-selected path.
    let forbidden = |e: std::io::Error| e.kind() == std::io::ErrorKind::PermissionDenied;
    if !std::fs::File::open(binary).is_err_and(&forbidden)
        || !std::net::UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, 0)).is_err_and(forbidden)
    {
        return Err("native isolation did not deny file and socket probes".into());
    }
    Ok(())
}
