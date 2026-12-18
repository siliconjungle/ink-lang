//! The installed CLI's restricted worker budget covers actual live allocations
//! made through Rust's System allocator. The language library never selects
//! its embedder's global allocator. OS and guest limits remain independent.
use super::Result;
use serde::{Deserialize, Serialize};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        OnceLock,
    },
};

const BOOT: usize = isize::MAX as usize;
const OFF: usize = usize::MAX;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct HeapUsage {
    pub limit_bytes: usize,
    pub live_bytes: usize,
    /// May include old and new buffers simultaneously during a reallocation.
    pub peak_reserved_bytes: usize,
}

static INSTALLED: OnceLock<(&'static WorkerHeap, usize)> = OnceLock::new();

/// Only the trusted CLI installs this as its global allocator. Start counting
/// before main so a preexisting allocation can never grant spurious credit.
#[doc(hidden)]
pub struct WorkerHeap {
    remaining: AtomicUsize,
    lowest: AtomicUsize,
    fixed: AtomicBool,
}

impl WorkerHeap {
    pub const fn new() -> Self {
        Self {
            remaining: AtomicUsize::new(BOOT),
            lowest: AtomicUsize::new(BOOT),
            fixed: AtomicBool::new(false),
        }
    }

    /// Commit exactly once. Ordinary CLI commands permanently take the
    /// unmetered fast path. No registry or package data reaches this decision.
    pub fn prepare_cli(&'static self, args: &[String]) -> bool {
        let [cmd, worker, stdio, flag, n] = args else {
            return self.configure(None);
        };
        if cmd != "sandbox" || worker != "worker" || stdio != "--stdio" || flag != "--isolated" {
            return self.configure(None);
        }
        let Ok(limit) = n.parse::<usize>() else {
            return false;
        };
        self.configure(Some(limit)) && INSTALLED.set((self, limit)).is_ok()
    }

    fn configure(&self, limit: Option<usize>) -> bool {
        if self.fixed.swap(true, Relaxed) {
            return false;
        }
        let Some(limit) = limit else {
            self.remaining.store(OFF, Relaxed);
            return true;
        };
        if limit == 0 || limit > BOOT {
            return false;
        }
        // Retain the charge for all live allocations, even across startup.
        let discount = BOOT - limit;
        let Ok(before) = self
            .remaining
            .fetch_update(Relaxed, Relaxed, |left| left.checked_sub(discount))
        else {
            return false;
        };
        self.lowest.fetch_min(before - discount, Relaxed);
        true
    }

    // Use only atomics and non-panicking arithmetic in allocator callbacks.
    // Never allocate, call a logger, acquire a mutex, or unwind here.
    #[inline]
    fn reserve(&self, size: usize) -> bool {
        let mut old = self.remaining.load(Relaxed);
        loop {
            if old == OFF {
                return true;
            }
            let Some(new) = old.checked_sub(size) else {
                return false;
            };
            match self
                .remaining
                .compare_exchange_weak(old, new, Relaxed, Relaxed)
            {
                Ok(_) => {
                    if new < self.lowest.load(Relaxed) {
                        self.lowest.fetch_min(new, Relaxed);
                    }
                    return true;
                }
                Err(actual) => old = actual,
            }
        }
    }
    #[inline]
    fn release(&self, size: usize) {
        let mut old = self.remaining.load(Relaxed);
        loop {
            if old == OFF {
                return;
            }
            let Some(new) = old.checked_add(size).filter(|n| *n <= BOOT) else {
                std::process::abort()
            };
            match self
                .remaining
                .compare_exchange_weak(old, new, Relaxed, Relaxed)
            {
                Ok(_) => return,
                Err(actual) => old = actual,
            }
        }
    }
}

// SAFETY: use the same System allocator for every operation, including boot
// and unmetered commands. Layout, alignment and zeroing semantics are preserved.
// Denied requests never reach System. A failed realloc leaves the old block
// valid and charged. Reserve the full replacement before releasing the old one.
unsafe impl GlobalAlloc for WorkerHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !self.reserve(layout.size()) {
            return ptr::null_mut();
        }
        let p = unsafe { System.alloc(layout) };
        if p.is_null() {
            self.release(layout.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if !self.reserve(layout.size()) {
            return ptr::null_mut();
        }
        let p = unsafe { System.alloc_zeroed(layout) };
        if p.is_null() {
            self.release(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe {
            System.dealloc(p, layout);
        }
        self.release(layout.size());
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if !self.reserve(size) {
            return ptr::null_mut();
        }
        let q = unsafe { System.realloc(p, layout, size) };
        self.release(if q.is_null() { size } else { layout.size() });
        q
    }
}

pub(super) fn usage(memory: u64) -> Result<HeapUsage> {
    let &(heap, limit) = INSTALLED.get().ok_or("missing worker heap budget")?;
    if memory != limit as u64 {
        return Err("worker heap limit mismatch".into());
    }
    let live_bytes = limit
        .checked_sub(heap.remaining.load(Relaxed))
        .ok_or("invalid live heap accounting")?;
    let peak_reserved_bytes = limit
        .checked_sub(heap.lowest.load(Relaxed))
        .ok_or("invalid heap peak")?;
    Ok(HeapUsage {
        limit_bytes: limit,
        live_bytes,
        peak_reserved_bytes: peak_reserved_bytes.max(live_bytes),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_startup_cost_cannot_be_freed_twice_or_waived() {
        let h = WorkerHeap::new();
        assert!(h.reserve(9));
        assert!(!h.configure(Some(8)));
        assert!(!h.configure(None));
        let h = WorkerHeap::new();
        assert!(h.reserve(9));
        assert!(h.configure(Some(10)));
        assert!(!h.reserve(2));
        h.release(9);
        assert!(h.reserve(10));
        assert!(!h.reserve(1));
        assert!(!h.configure(None));
        h.release(10);
        assert_eq!(h.remaining.load(Relaxed), 10);
    }
    #[test]
    fn zeroed_aligned_and_failed_reallocations_have_exact_credit() {
        let h = WorkerHeap::new();
        assert!(h.configure(Some(128)));
        let layout = Layout::from_size_align(48, 32).unwrap();
        // SAFETY: layouts describe exactly the live blocks. Never access a
        // failed allocation or the old pointer after a successful realloc.
        unsafe {
            let p = h.alloc_zeroed(layout);
            assert!(!p.is_null());
            assert_eq!((p as usize) % 32, 0);
            assert_eq!(std::slice::from_raw_parts(p, 48), &[0u8; 48]);
            *p = 77;
            assert!(h.realloc(p, layout, 81).is_null());
            assert_eq!(*p, 77);
            assert_eq!(h.remaining.load(Relaxed), 80);
            let q = h.realloc(p, layout, 80);
            assert!(!q.is_null());
            assert_eq!(*q, 77);
            assert!(h.alloc(Layout::from_size_align(49, 1).unwrap()).is_null());
            h.dealloc(q, Layout::from_size_align(80, 32).unwrap());
        }
        assert_eq!(h.remaining.load(Relaxed), 128);
        assert_eq!(h.lowest.load(Relaxed), 0);
    }
    #[test]
    fn concurrent_claims_never_oversubscribe_or_replenish() {
        let h = WorkerHeap::new();
        assert!(h.configure(Some(401)));
        let successes = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..128 {
                        if h.reserve(5) {
                            successes.fetch_add(1, Relaxed);
                        }
                    }
                });
            }
        });
        assert_eq!(successes.load(Relaxed), 80);
        assert_eq!(h.remaining.load(Relaxed), 1);
        h.release(400);
        assert_eq!(h.remaining.load(Relaxed), 401);
    }
}
