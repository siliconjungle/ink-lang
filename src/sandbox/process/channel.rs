//! The blocking pipe operations live off the calling thread. A child that
//! never reads a request is covered by the same deadline as one that hangs
//! after reading it. There is one exchange and no queue of pending calls.
use super::{isolation, pool::Lease, wire, Result};
use std::{
    io,
    path::Path,
    sync::mpsc::{self, SyncSender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Additional deployment limits independent of the deterministic Wasm caps.
/// Every request counts, including configuration, rejected calls and saves.
#[derive(Clone, Copy, Debug)]
pub struct ProcessLimits {
    pub request_timeout: Duration,
    pub active_time: Duration,
    pub exchanges: u64,
    pub traffic_bytes: u64,
}
impl Default for ProcessLimits {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(30),
            active_time: Duration::from_secs(3600),
            exchanges: 1_000_000,
            traffic_bytes: 1 << 30,
        }
    }
}

struct Exchange {
    slots: [Vec<u8>; 3],
    maximum: usize,
    reply: mpsc::Sender<io::Result<(u32, Vec<u8>)>>,
}
pub(super) struct Channel {
    child: Option<isolation::Process>,
    sender: Option<SyncSender<Exchange>>,
    task: Option<JoinHandle<()>>,
    pub remaining: ProcessLimits,
    lease: Option<Lease>,
    banner_bytes: usize,
}
impl Channel {
    pub fn start(path: &Path, limits: ProcessLimits, lease: Option<Lease>) -> Result<Self> {
        if !path.is_absolute() {
            return Err("provide an absolute path to a trusted ink executable".into());
        }
        if limits.request_timeout.is_zero()
            || limits.active_time.is_zero()
            || limits.exchanges == 0
            || limits.traffic_bytes < (2 * wire::HEADER) as u64
        {
            return Err("invalid worker budget".into());
        }
        // A trusted host installs this binary. Never select a command, a
        // directory, an environment value or an argument from package data.
        let isolated = lease.is_some();
        let (child, mut input, mut output) =
            isolation::launch(path, lease.as_ref().map(|l| l.memory))?;
        let mut link = Self {
            child: Some(child),
            sender: None,
            task: None,
            remaining: limits,
            lease,
            banner_bytes: if isolated {
                wire::HEADER + isolation::PROFILE.len()
            } else {
                0
            },
        };
        let (tx, rx) = mpsc::sync_channel::<Exchange>(1);
        link.sender = Some(tx);
        link.task = Some(
            thread::Builder::new()
                .name("ink-worker-io".into())
                .spawn(move || {
                    let mut needs_banner = isolated;
                    for request in rx {
                        if needs_banner {
                            let ready = wire::read_reply(&mut output, 128);
                            let banner = isolation::PROFILE.as_bytes();
                            if !matches!(ready, Ok((wire::JSON, ref data)) if data == banner) {
                                let error = "native isolation unavailable or incompatible worker";
                                let _ = request.reply.send(Err(io::Error::other(error)));
                                break;
                            }
                            needs_banner = false;
                        }
                        let result = wire::write_request(&mut input, &request.slots)
                            .and_then(|_| wire::read_reply(&mut output, request.maximum));
                        let failed = result.is_err();
                        if request.reply.send(result).is_err() || failed {
                            break;
                        }
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(link)
    }
    pub fn closed(&self) -> bool {
        self.child.is_none()
    }
    pub fn isolation(&self) -> Option<&'static str> {
        self.lease.as_ref().map(|_| isolation::PROFILE)
    }
    pub fn close(&mut self) {
        self.sender.take();
        // Reap the process before returning the slot and memory reservation.
        drop(self.child.take());
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
        self.lease.take();
    }
    pub fn stop<T>(&mut self, cause: impl Into<String>) -> Result<T> {
        self.close();
        Err(cause.into())
    }
    pub fn exchange(&mut self, slots: [Vec<u8>; 3], expected: u32) -> Result<Vec<u8>> {
        let size = wire::size(slots.each_ref().map(Vec::len)).map_err(|e| e.to_string())?
            + std::mem::take(&mut self.banner_bytes);
        let tx = self.sender.as_ref().ok_or("closed sandbox worker")?;
        let mut timeout = self
            .remaining
            .request_timeout
            .min(self.remaining.active_time);
        if timeout.is_zero() || self.remaining.exchanges == 0 {
            return self.stop("worker active time or exchange limit");
        }
        let Some(remaining) = self
            .remaining
            .traffic_bytes
            .checked_sub((size + wire::HEADER) as u64)
        else {
            return self.stop("worker traffic limit");
        };
        let mut maximum = remaining.min(wire::MAX_REPLY as u64) as usize;
        let charge = if let Some(lease) = &self.lease {
            match lease.begin((size + wire::HEADER) as u64, maximum, timeout) {
                Ok(c) => {
                    maximum = c.maximum;
                    timeout = c.timeout;
                    Some(c)
                }
                Err(e) => return self.stop(e),
            }
        } else {
            None
        };
        let (reply, rx) = mpsc::channel();
        self.remaining.exchanges -= 1;
        let start = Instant::now();
        if tx
            .try_send(Exchange {
                slots,
                maximum,
                reply,
            })
            .is_err()
        {
            return self.stop("worker transport unavailable");
        }
        let result = rx.recv_timeout(timeout.saturating_sub(start.elapsed()));
        // Check the kernel's lifetime footprint before accepting a reply.
        // The child is still owned here and the check counts towards the deadline.
        #[cfg(target_os = "macos")]
        if matches!(&result, Ok(Ok(_))) {
            if let Some(child) = &self.child {
                if let Err(e) = child.check_memory() {
                    return self.stop(e);
                }
            }
        }
        let elapsed = start.elapsed();
        self.remaining.active_time = self.remaining.active_time.saturating_sub(elapsed);
        if elapsed >= timeout || matches!(result, Err(mpsc::RecvTimeoutError::Timeout)) {
            return self.stop("sandbox worker wall time limit");
        }
        let (kind, bytes) = match result {
            Ok(Ok(value)) => value,
            Ok(Err(e)) => return self.stop(format!("sandbox worker transport: {e}")),
            Err(_) => return self.stop("sandbox worker disconnected"),
        };
        if let Some(c) = charge {
            if let Err(e) = c.complete(elapsed, bytes.len()) {
                return self.stop(e);
            }
        }
        self.remaining.traffic_bytes = remaining - bytes.len() as u64;
        match kind {
            wire::ERROR => Err(String::from_utf8_lossy(&bytes).into_owned()),
            k if k == expected => Ok(bytes),
            _ => self.stop("unexpected sandbox worker response"),
        }
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.close();
    }
}
