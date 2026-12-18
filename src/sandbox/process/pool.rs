//! Budget one host-controlled scheduling window, including replacements.
//! The host maps authenticated users to principal IDs. Never let a package
//! choose its own ID or create another pool to replenish spent resources.
use super::{wire, Mode, ProcessLimits, Result, Worker};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

/// The first two limits are simultaneous reservations. The rest can only
/// decrease over this pool's lifetime. Separate pools do not share counters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Quota {
    pub workers: u32,
    pub memory_bytes: u64,
    pub starts: u32,
    pub exchanges: u64,
    pub traffic_bytes: u64,
    pub active_time: Duration,
}
impl Default for Quota {
    fn default() -> Self {
        let exchange = ProcessLimits::default();
        Self {
            workers: 4,
            memory_bytes: 2 << 30,
            starts: 256,
            exchanges: exchange.exchanges,
            traffic_bytes: exchange.traffic_bytes,
            active_time: exchange.active_time,
        }
    }
}
impl Quota {
    fn validate(self) -> Result<()> {
        if self.workers == 0
            || self.starts == 0
            || self.memory_bytes == 0
            || self.exchanges == 0
            || self.traffic_bytes < (2 * wire::HEADER) as u64
            || self.active_time.is_zero()
        {
            return Err("invalid shared worker quota".into());
        }
        Ok(())
    }
    fn start(&mut self, memory: u64) {
        self.workers -= 1;
        self.memory_bytes -= memory;
        self.starts -= 1;
    }
    fn reserve(&mut self, time: Duration, traffic: u64) {
        self.active_time -= time;
        self.exchanges -= 1;
        self.traffic_bytes -= traffic;
    }
}

struct Accounts {
    total: Quota,
    initial: Quota,
    users: BTreeMap<u64, Quota>,
}

/// A clone shares both levels of accounting, including failed starts.
/// Every worker launched here requires native isolation. There is no
/// fallback to an ordinary worker when the OS cannot enforce it.
#[derive(Clone)]
pub struct WorkerPool(Arc<Mutex<Accounts>>);
impl WorkerPool {
    pub fn new(total: Quota, per_principal: Quota) -> Result<Self> {
        total.validate()?;
        per_principal.validate()?;
        Ok(Self(Arc::new(Mutex::new(Accounts {
            total,
            initial: per_principal,
            users: BTreeMap::new(),
        }))))
    }
    fn accounts(&self) -> Result<MutexGuard<'_, Accounts>> {
        self.0
            .lock()
            .map_err(|_| "worker quota accounting failed".into())
    }
    /// Snapshot of (total, principal) after concurrent reservations.
    pub fn remaining(&self, principal: u64) -> Result<(Quota, Quota)> {
        let a = self.accounts()?;
        Ok((
            a.total,
            a.users.get(&principal).copied().unwrap_or(a.initial),
        ))
    }
    fn acquire(&self, principal: u64, memory: u64) -> Result<Lease> {
        if memory == 0 || memory > isize::MAX as u64 {
            return Err("invalid worker memory reservation".into());
        }
        let mut a = self.accounts()?;
        let mut user = a.users.get(&principal).copied().unwrap_or(a.initial);
        for q in [a.total, user] {
            if q.starts == 0
                || q.workers == 0
                || q.memory_bytes < memory
                || q.active_time.is_zero()
                || q.exchanges == 0
                || q.traffic_bytes < (2 * wire::HEADER) as u64
            {
                return Err("worker pool start, capacity or lifetime quota".into());
            }
        }
        // Failed probes with arbitrary IDs do not allocate registry entries.
        // The total start budget bounds even the number of retired principals.
        a.total.start(memory);
        user.start(memory);
        a.users.insert(principal, user);
        Ok(Lease {
            pool: self.clone(),
            principal,
            memory,
        })
    }
    /// Launch the installed CLI with a per-child memory ceiling in bytes.
    /// The OS mechanism and accounting units are documented for each platform.
    pub fn spawn(
        &self,
        principal: u64,
        ink: &Path,
        mode: Mode<'_>,
        limits: ProcessLimits,
        memory_bytes: u64,
    ) -> Result<Worker> {
        let lease = self.acquire(principal, memory_bytes)?;
        Worker::launch(ink, mode, limits, Some(lease))
    }
}

pub(super) struct Lease {
    pool: WorkerPool,
    principal: u64,
    pub memory: u64,
}
impl Lease {
    // Never hold the shared lock while a child runs or a caller reviews.
    // Reserve the largest possible reply and active window before sending.
    pub fn begin(&self, fixed: u64, maximum: usize, timeout: Duration) -> Result<Charge> {
        let mut a = self.pool.accounts()?;
        let user = a.users[&self.principal];
        let time = timeout.min(a.total.active_time).min(user.active_time);
        let allowance = a.total.traffic_bytes.min(user.traffic_bytes);
        if time.is_zero() || a.total.exchanges == 0 || user.exchanges == 0 || allowance < fixed {
            return Err("shared worker exchange, traffic or active time quota".into());
        }
        let payload = (allowance - fixed).min(maximum as u64);
        let traffic = fixed + payload;
        a.total.reserve(time, traffic);
        a.users
            .get_mut(&self.principal)
            .unwrap()
            .reserve(time, traffic);
        Ok(Charge {
            pool: self.pool.clone(),
            principal: self.principal,
            timeout: time,
            maximum: payload as usize,
        })
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut a) = self.pool.accounts() {
            a.total.workers += 1;
            a.total.memory_bytes += self.memory;
            let q = a.users.get_mut(&self.principal).unwrap();
            q.workers += 1;
            q.memory_bytes += self.memory;
        }
    }
}

/// Aborted transports forfeit their whole reservation. A complete reply,
/// including an error reply, pays for the actual time and framed bytes.
pub(super) struct Charge {
    pool: WorkerPool,
    principal: u64,
    pub timeout: Duration,
    pub maximum: usize,
}
impl Charge {
    pub fn complete(self, elapsed: Duration, bytes: usize) -> Result<()> {
        let mut a = self.pool.accounts()?;
        let unused = self
            .maximum
            .checked_sub(bytes)
            .ok_or("worker reply exceeded quota")? as u64;
        let refund = |q: &mut Quota| {
            q.active_time += self.timeout.saturating_sub(elapsed);
            q.traffic_bytes += unused;
        };
        refund(&mut a.total);
        refund(a.users.get_mut(&self.principal).unwrap());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn quota() -> Quota {
        Quota {
            workers: 2,
            memory_bytes: 20,
            starts: 3,
            exchanges: 4,
            traffic_bytes: 300,
            active_time: Duration::from_millis(100),
        }
    }
    #[test]
    fn overlapping_reservations_do_not_double_spend_or_refill_after_drop() {
        let pool = WorkerPool::new(
            quota(),
            Quota {
                workers: 1,
                ..quota()
            },
        )
        .unwrap();
        let a = pool.acquire(1, 11).unwrap();
        assert!(pool.acquire(1, 1).is_err());
        assert!(pool.acquire(2, 10).is_err());
        let b = pool.clone().acquire(2, 9).unwrap();
        let first = a.begin(40, 190, Duration::from_millis(75)).unwrap();
        let second = b.begin(40, 200, Duration::from_secs(1)).unwrap();
        assert_eq!(second.maximum, 30);
        assert_eq!(second.timeout, Duration::from_millis(25));
        assert!(a.begin(10, 1, Duration::from_millis(1)).is_err());
        first.complete(Duration::from_millis(10), 15).unwrap();
        drop(second);
        drop((a, b));
        let (all, one) = pool.remaining(1).unwrap();
        assert_eq!(
            all,
            Quota {
                workers: 2,
                memory_bytes: 20,
                starts: 1,
                exchanges: 2,
                traffic_bytes: 175,
                active_time: Duration::from_millis(65)
            }
        );
        assert_eq!(one.traffic_bytes, 245);
        assert_eq!(one.exchanges, 3);
        assert_eq!(one.active_time, Duration::from_millis(90));
        drop(pool.acquire(2, 10).unwrap());
        assert!(pool.acquire(99, 1).is_err());
        assert_eq!(pool.accounts().unwrap().users.len(), 2);
    }
    #[test]
    fn concurrent_principals_cannot_overbook_one_slot() {
        let pool = WorkerPool::new(
            Quota {
                workers: 1,
                ..quota()
            },
            quota(),
        )
        .unwrap();
        let gate = std::sync::Barrier::new(12);
        std::thread::scope(|scope| {
            let results: Vec<_> = (0..12)
                .map(|principal| {
                    scope.spawn({
                        let gate = &gate;
                        let pool = pool.clone();
                        move || {
                            let r = pool.acquire(principal, 15);
                            gate.wait();
                            r.is_ok()
                        }
                    })
                })
                .collect();
            assert_eq!(
                results
                    .into_iter()
                    .filter_map(|h| h.join().ok())
                    .filter(|s| *s)
                    .count(),
                1
            );
        });
        assert_eq!(pool.remaining(1).unwrap().0.starts, 2);
    }
}
