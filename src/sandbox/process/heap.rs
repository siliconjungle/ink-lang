//! The installed CLI's restricted worker budget covers actual live allocations.
//! An isolated worker allocates through Rust's System allocator, as do builds
//! without the `fast-heap` feature. Ordinary unmetered commands may instead use
//! a faster size-class allocator; see `store`. The language library never
//! selects its embedder's global allocator. OS and guest limits remain
//! independent.
use super::Result;
use serde::{Deserialize, Serialize};
use std::{
    alloc::{GlobalAlloc, Layout},
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
        OnceLock,
    },
};

const BOOT: usize = isize::MAX as usize;
const OFF: usize = usize::MAX;
/// Unmetered like `OFF`, but every request is counted. Never a valid budget.
const COUNTING: usize = usize::MAX - 1;
/// Names the setting that makes an ordinary command count its allocations.
pub const ALLOCATION_STATS: &str = "INK_ALLOC_STATS";

/// What an ordinary command asked of the allocator, in requested bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllocationStats {
    /// Fresh blocks, zeroed or not.
    pub allocations: u64,
    /// Resizes of an existing block.
    pub reallocations: u64,
    /// Bytes requested by both, counting a resize at its new size.
    pub requested_bytes: u64,
    pub peak_live_bytes: u64,
}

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
    store: store::Store,
    allocations: AtomicU64,
    reallocations: AtomicU64,
    requested: AtomicU64,
    live: AtomicU64,
    peak: AtomicU64,
}

impl WorkerHeap {
    pub const fn new() -> Self {
        Self {
            remaining: AtomicUsize::new(BOOT),
            lowest: AtomicUsize::new(BOOT),
            fixed: AtomicBool::new(false),
            store: store::Store::new(),
            allocations: AtomicU64::new(0),
            reallocations: AtomicU64::new(0),
            requested: AtomicU64::new(0),
            live: AtomicU64::new(0),
            peak: AtomicU64::new(0),
        }
    }

    /// Commit exactly once. Ordinary CLI commands permanently take the
    /// unmetered fast path. No registry or package data reaches this decision.
    /// The same decision selects the backing allocator: an isolated worker,
    /// and every refused start, stays on System.
    pub fn prepare_cli(&'static self, args: &[String]) -> bool {
        let [cmd, worker, stdio, flag, n] = args else {
            return self.prepare_ordinary();
        };
        if cmd != "sandbox" || worker != "worker" || stdio != "--stdio" || flag != "--isolated" {
            return self.prepare_ordinary();
        }
        self.store.select(store::Backend::System);
        let Ok(limit) = n.parse::<usize>() else {
            return false;
        };
        self.configure(Some(limit)) && INSTALLED.set((self, limit)).is_ok()
    }

    fn prepare_ordinary(&self) -> bool {
        let unmetered = self.configure(None);
        if unmetered && std::env::var_os(ALLOCATION_STATS).is_some_and(|v| !v.is_empty()) {
            self.count();
        }
        self.store.select(if unmetered {
            store::Backend::Fast
        } else {
            store::Backend::System
        });
        unmetered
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

    /// Start counting. Only an unmetered heap can count, and it stays
    /// unmetered: counting never refuses a request.
    fn count(&self) -> bool {
        self.remaining
            .compare_exchange(OFF, COUNTING, Relaxed, Relaxed)
            .is_ok()
    }

    /// The counts so far, or `None` for a heap that is not counting. Blocks
    /// made before counting began are not included.
    pub fn allocation_stats(&self) -> Option<AllocationStats> {
        (self.remaining.load(Relaxed) == COUNTING).then(|| AllocationStats {
            allocations: self.allocations.load(Relaxed),
            reallocations: self.reallocations.load(Relaxed),
            requested_bytes: self.requested.load(Relaxed),
            peak_live_bytes: self.peak.load(Relaxed),
        })
    }

    #[inline]
    fn counting(&self) -> bool {
        self.remaining.load(Relaxed) == COUNTING
    }
    fn grew(&self, bytes: usize) {
        self.requested.fetch_add(bytes as u64, Relaxed);
        let live = self.live.fetch_add(bytes as u64, Relaxed) + bytes as u64;
        self.peak.fetch_max(live, Relaxed);
    }
    // A block made before counting began can be released after it, so the
    // live total saturates instead of wrapping.
    fn shrank(&self, bytes: usize) {
        let _ = self.live.fetch_update(Relaxed, Relaxed, |live| {
            Some(live.saturating_sub(bytes as u64))
        });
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

// SAFETY: `store` returns every block to the allocator that produced it, for
// boot, unmetered and metered operation alike. Layout, alignment and zeroing
// semantics are preserved. Denied requests never reach the store. A failed
// realloc leaves the old block valid and charged. Reserve the full replacement
// before releasing the old one.
unsafe impl GlobalAlloc for WorkerHeap {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if self.unmetered() {
            return unsafe { self.store.alloc(layout) };
        }
        unsafe { self.metered_alloc(layout) }
    }
    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if self.unmetered() {
            return unsafe { self.store.alloc_zeroed(layout) };
        }
        unsafe { self.metered_alloc_zeroed(layout) }
    }
    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        if self.unmetered() {
            return unsafe { self.store.dealloc(p, layout) };
        }
        unsafe { self.metered_dealloc(p, layout) }
    }
    #[inline]
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if self.unmetered() {
            return unsafe { self.store.realloc(p, layout, size) };
        }
        unsafe { self.metered_realloc(p, layout, size) }
    }
}

impl WorkerHeap {
    /// `OFF` is permanent, so an unmetered command can skip the accounting
    /// calls, which would each return without changing anything.
    #[inline]
    fn unmetered(&self) -> bool {
        self.remaining.load(Relaxed) == OFF
    }
    #[inline(never)]
    unsafe fn metered_alloc(&self, layout: Layout) -> *mut u8 {
        if self.counting() {
            let p = unsafe { self.store.alloc(layout) };
            if !p.is_null() {
                self.allocations.fetch_add(1, Relaxed);
                self.grew(layout.size());
            }
            return p;
        }
        if !self.reserve(layout.size()) {
            return ptr::null_mut();
        }
        let p = unsafe { self.store.alloc(layout) };
        if p.is_null() {
            self.release(layout.size());
        }
        p
    }
    #[inline(never)]
    unsafe fn metered_alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if self.counting() {
            let p = unsafe { self.store.alloc_zeroed(layout) };
            if !p.is_null() {
                self.allocations.fetch_add(1, Relaxed);
                self.grew(layout.size());
            }
            return p;
        }
        if !self.reserve(layout.size()) {
            return ptr::null_mut();
        }
        let p = unsafe { self.store.alloc_zeroed(layout) };
        if p.is_null() {
            self.release(layout.size());
        }
        p
    }
    #[inline(never)]
    unsafe fn metered_dealloc(&self, p: *mut u8, layout: Layout) {
        if self.counting() {
            unsafe { self.store.dealloc(p, layout) };
            self.shrank(layout.size());
            return;
        }
        unsafe {
            self.store.dealloc(p, layout);
        }
        self.release(layout.size());
    }
    #[inline(never)]
    unsafe fn metered_realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if self.counting() {
            let q = unsafe { self.store.realloc(p, layout, size) };
            if !q.is_null() {
                self.reallocations.fetch_add(1, Relaxed);
                self.shrank(layout.size());
                self.grew(size);
            }
            return q;
        }
        if !self.reserve(size) {
            return ptr::null_mut();
        }
        let q = unsafe { self.store.realloc(p, layout, size) };
        self.release(if q.is_null() { size } else { layout.size() });
        q
    }
}

/// Without `fast-heap`, and on Wasm, every block comes from System.
#[cfg(not(all(feature = "fast-heap", not(target_arch = "wasm32"))))]
mod store {
    use std::alloc::{GlobalAlloc, Layout, System};

    #[derive(Clone, Copy)]
    pub(super) enum Backend {
        System,
        Fast,
    }

    pub(super) struct Store;

    impl Store {
        pub(super) const fn new() -> Self {
            Self
        }
        pub(super) fn select(&self, backend: Backend) {
            // System is the only allocator in this build.
            let _ = backend;
        }
        #[inline]
        pub(super) unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            unsafe { System.alloc(layout) }
        }
        #[inline]
        pub(super) unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            unsafe { System.alloc_zeroed(layout) }
        }
        #[inline]
        pub(super) unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
            unsafe { System.dealloc(p, layout) }
        }
        #[inline]
        pub(super) unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            unsafe { System.realloc(p, layout, size) }
        }
    }
}

/// The CLI learns whether it is an isolated worker only inside `main`, after
/// the Rust runtime and argument collection have already allocated. Those
/// early blocks come from a small static reserve that is never reused, so
/// every later block belongs to exactly one allocator, chosen once:
///
/// * an isolated worker keeps System. Its address-space limit and its initial
///   image check assume System's small footprint, so the size-class allocator
///   and its large virtual reservations never run there;
/// * an ordinary command uses mimalloc, which is where compilation spends a
///   large share of its time.
///
/// A start that needs more than the reserve before the choice settles on
/// System for the whole process. Reserve blocks are recognised by address
/// and are never passed to either allocator.
#[cfg(all(feature = "fast-heap", not(target_arch = "wasm32")))]
mod store {
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        cell::UnsafeCell,
        ptr,
        sync::atomic::{
            AtomicU8, AtomicUsize,
            Ordering::{AcqRel, Acquire, Relaxed},
        },
    };

    const RESERVE_BYTES: usize = 64 * 1024;
    const BOOTING: u8 = 0;
    const SYSTEM: u8 = 1;
    const FAST: u8 = 2;

    static FAST_HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;

    #[derive(Clone, Copy)]
    pub(super) enum Backend {
        System,
        Fast,
    }

    #[repr(align(64))]
    pub(super) struct Reserve {
        bytes: UnsafeCell<[u8; RESERVE_BYTES]>,
        next: AtomicUsize,
    }

    // SAFETY: `next` hands out each byte range at most once, so no two owners
    // ever share reserve memory.
    unsafe impl Sync for Reserve {}

    impl Reserve {
        pub(super) const fn new() -> Self {
            Self {
                bytes: UnsafeCell::new([0; RESERVE_BYTES]),
                next: AtomicUsize::new(0),
            }
        }
        #[inline]
        fn base(&self) -> *mut u8 {
            self.bytes.get().cast()
        }
        #[inline]
        pub(super) fn owns(&self, p: *mut u8) -> bool {
            (p as usize).wrapping_sub(self.base() as usize) < RESERVE_BYTES
        }
        /// Ranges are never returned, so a fresh range still holds the zeros
        /// the reserve started with.
        fn take(&self, layout: Layout) -> *mut u8 {
            let base = self.base() as usize;
            let mask = layout.align() - 1;
            let mut old = self.next.load(Relaxed);
            loop {
                let Some(start) = base
                    .checked_add(old)
                    .and_then(|at| at.checked_add(mask))
                    .map(|at| at & !mask)
                else {
                    return ptr::null_mut();
                };
                let Some(end) = start
                    .checked_add(layout.size())
                    .filter(|end| *end <= base + RESERVE_BYTES)
                else {
                    return ptr::null_mut();
                };
                match self
                    .next
                    .compare_exchange_weak(old, end - base, Relaxed, Relaxed)
                {
                    // SAFETY: `start..end` lies inside the reserve.
                    Ok(_) => return unsafe { self.base().add(start - base) },
                    Err(actual) => old = actual,
                }
            }
        }
    }

    static BOOT_RESERVE: Reserve = Reserve::new();

    pub(super) struct Store {
        backend: AtomicU8,
        #[cfg(test)]
        reserve: Option<&'static Reserve>,
    }

    impl Store {
        pub(super) const fn new() -> Self {
            Self {
                backend: AtomicU8::new(BOOTING),
                #[cfg(test)]
                reserve: None,
            }
        }
        #[cfg(test)]
        pub(super) fn with_reserve(reserve: &'static Reserve) -> Self {
            Self {
                backend: AtomicU8::new(BOOTING),
                reserve: Some(reserve),
            }
        }
        #[cfg(test)]
        pub(super) fn owns_boot_block(&self, p: *mut u8) -> bool {
            self.reserve().owns(p)
        }
        #[cfg(test)]
        pub(super) fn uses_fast_heap(&self) -> Option<bool> {
            match self.backend.load(Acquire) {
                BOOTING => None,
                chosen => Some(chosen == FAST),
            }
        }
        #[inline]
        fn reserve(&self) -> &'static Reserve {
            #[cfg(test)]
            if let Some(reserve) = self.reserve {
                return reserve;
            }
            &BOOT_RESERVE
        }

        /// The first choice is permanent. A later request, including one made
        /// after the reserve ran out, changes nothing.
        pub(super) fn select(&self, backend: Backend) {
            let chosen = match backend {
                Backend::System => SYSTEM,
                Backend::Fast => FAST,
            };
            let _ = self
                .backend
                .compare_exchange(BOOTING, chosen, AcqRel, Acquire);
        }

        // Acquire pairs with the release in `select`: whoever receives a
        // block from another thread also observes the choice it was made
        // under, so a block never reaches the other allocator.
        #[inline]
        pub(super) unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            match self.backend.load(Acquire) {
                FAST => unsafe { FAST_HEAP.alloc(layout) },
                SYSTEM => unsafe { System.alloc(layout) },
                _ => unsafe { self.boot(layout, false) },
            }
        }
        #[inline]
        pub(super) unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            match self.backend.load(Acquire) {
                FAST => unsafe { FAST_HEAP.alloc_zeroed(layout) },
                SYSTEM => unsafe { System.alloc_zeroed(layout) },
                _ => unsafe { self.boot(layout, true) },
            }
        }
        #[cold]
        #[inline(never)]
        unsafe fn boot(&self, layout: Layout, zeroed: bool) -> *mut u8 {
            let p = self.reserve().take(layout);
            if !p.is_null() {
                return p;
            }
            self.select(Backend::System);
            match (self.backend.load(Acquire), zeroed) {
                (FAST, false) => unsafe { FAST_HEAP.alloc(layout) },
                (FAST, true) => unsafe { FAST_HEAP.alloc_zeroed(layout) },
                (_, false) => unsafe { System.alloc(layout) },
                (_, true) => unsafe { System.alloc_zeroed(layout) },
            }
        }
        #[inline]
        pub(super) unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
            if self.reserve().owns(p) {
                return;
            }
            // Only reserve blocks exist before the choice.
            match self.backend.load(Acquire) {
                FAST => unsafe { FAST_HEAP.dealloc(p, layout) },
                _ => unsafe { System.dealloc(p, layout) },
            }
        }
        #[inline]
        pub(super) unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            if self.reserve().owns(p) {
                return unsafe { self.leave_reserve(p, layout, size) };
            }
            match self.backend.load(Acquire) {
                FAST => unsafe { FAST_HEAP.realloc(p, layout, size) },
                _ => unsafe { System.realloc(p, layout, size) },
            }
        }
        #[cold]
        #[inline(never)]
        unsafe fn leave_reserve(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            let Ok(grown) = Layout::from_size_align(size, layout.align()) else {
                return ptr::null_mut();
            };
            let q = unsafe { self.alloc(grown) };
            if !q.is_null() {
                // SAFETY: both blocks are live and distinct; the old one
                // holds `layout.size()` bytes and the new one `size`.
                unsafe { ptr::copy_nonoverlapping(p, q, layout.size().min(size)) };
            }
            q
        }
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

#[cfg(test)]
mod counting_tests {
    use super::*;

    #[test]
    fn only_an_unmetered_heap_counts_and_counting_never_refuses() {
        // A budgeted or undecided heap cannot be switched to counting.
        let h = WorkerHeap::new();
        assert!(!h.count());
        assert!(h.configure(Some(64)));
        assert!(!h.count());
        assert_eq!(h.allocation_stats(), None);
        assert_eq!(h.remaining.load(Relaxed), 64);

        let h = WorkerHeap::new();
        assert!(h.configure(None));
        assert_eq!(h.allocation_stats(), None);
        assert!(h.count());
        assert!(!h.unmetered());
        let small = Layout::from_size_align(40, 8).unwrap();
        let large = Layout::from_size_align(1 << 20, 16).unwrap();
        // SAFETY: each layout describes exactly the live block it is used
        // with, and no block is read after it is released or moved.
        unsafe {
            let a = h.alloc(small);
            let b = h.alloc_zeroed(large);
            assert!(!a.is_null() && !b.is_null());
            assert_eq!(std::slice::from_raw_parts(b, 64), &[0u8; 64]);
            *a = 9;
            let a = h.realloc(a, small, 100);
            assert_eq!(*a, 9);
            h.dealloc(b, large);
            let a = h.realloc(a, Layout::from_size_align(100, 8).unwrap(), 10);
            h.dealloc(a, Layout::from_size_align(10, 8).unwrap());
        }
        assert_eq!(
            h.allocation_stats(),
            Some(AllocationStats {
                allocations: 2,
                reallocations: 2,
                requested_bytes: 40 + (1 << 20) + 100 + 10,
                peak_live_bytes: (1 << 20) + 100,
            })
        );
        assert_eq!(h.live.load(Relaxed), 0);
        // The sentinel is never treated as a budget.
        assert_eq!(h.remaining.load(Relaxed), COUNTING);
        // Releasing a block that predates counting cannot wrap the total.
        h.shrank(1 << 30);
        assert_eq!(h.live.load(Relaxed), 0);
    }
}

#[cfg(all(test, feature = "fast-heap", not(target_arch = "wasm32")))]
mod staged_store_tests {
    use super::*;

    fn booting() -> &'static WorkerHeap {
        let reserve = Box::leak(Box::new(store::Reserve::new()));
        Box::leak(Box::new(WorkerHeap {
            store: store::Store::with_reserve(reserve),
            ..WorkerHeap::new()
        }))
    }

    // Exercise one allocator choice end to end: blocks made before the choice
    // stay usable, are never handed to the chosen allocator, and move out of
    // the reserve intact when they grow.
    fn boot_blocks_survive_the_choice(backend: store::Backend, fast: bool) {
        let h = booting();
        let small = Layout::from_size_align(24, 8).unwrap();
        let page = Layout::from_size_align(96, 4096).unwrap();
        // SAFETY: every layout describes exactly the live block it is used
        // with, and no block is read after it is released or moved.
        unsafe {
            let a = h.alloc(small);
            let z = h.alloc_zeroed(page);
            assert!(h.store.owns_boot_block(a) && h.store.owns_boot_block(z));
            assert_ne!(a, z);
            assert_eq!((z as usize) % 4096, 0);
            assert_eq!(std::slice::from_raw_parts(z, 96), &[0u8; 96]);
            assert_eq!(h.store.uses_fast_heap(), None);
            for i in 0..24 {
                *a.add(i) = i as u8 + 1;
            }

            h.store.select(backend);
            assert_eq!(h.store.uses_fast_heap(), Some(fast));
            let later = h.alloc_zeroed(page);
            assert!(!later.is_null() && !h.store.owns_boot_block(later));
            assert_eq!((later as usize) % 4096, 0);
            assert_eq!(std::slice::from_raw_parts(later, 96), &[0u8; 96]);

            let grown = h.realloc(a, small, 4000);
            assert!(!grown.is_null() && !h.store.owns_boot_block(grown));
            let expected: Vec<u8> = (1..=24).collect();
            assert_eq!(std::slice::from_raw_parts(grown, 24), &expected[..]);
            let shrunk = h.realloc(grown, Layout::from_size_align(4000, 8).unwrap(), 5);
            assert_eq!(std::slice::from_raw_parts(shrunk, 5), &expected[..5]);

            h.dealloc(z, page);
            h.dealloc(later, page);
            h.dealloc(shrunk, Layout::from_size_align(5, 8).unwrap());
        }
        assert_eq!(h.remaining.load(Relaxed), BOOT);
    }

    #[test]
    fn boot_blocks_survive_a_system_choice() {
        boot_blocks_survive_the_choice(store::Backend::System, false);
    }
    #[test]
    fn boot_blocks_survive_a_fast_choice() {
        boot_blocks_survive_the_choice(store::Backend::Fast, true);
    }

    #[test]
    fn the_first_choice_is_permanent() {
        let h = booting();
        h.store.select(store::Backend::System);
        h.store.select(store::Backend::Fast);
        assert_eq!(h.store.uses_fast_heap(), Some(false));
        let h = booting();
        h.store.select(store::Backend::Fast);
        h.store.select(store::Backend::System);
        assert_eq!(h.store.uses_fast_heap(), Some(true));
    }

    #[test]
    fn an_exhausted_reserve_settles_on_system() {
        let h = booting();
        let chunk = Layout::from_size_align(24 * 1024, 16).unwrap();
        // SAFETY: as above.
        unsafe {
            let a = h.alloc(chunk);
            let b = h.alloc(chunk);
            assert!(h.store.owns_boot_block(a) && h.store.owns_boot_block(b));
            assert_eq!(h.store.uses_fast_heap(), None);
            let c = h.alloc_zeroed(chunk);
            assert!(!c.is_null() && !h.store.owns_boot_block(c));
            assert_eq!(h.store.uses_fast_heap(), Some(false));
            assert!(std::slice::from_raw_parts(c, chunk.size())
                .iter()
                .all(|byte| *byte == 0));
            // A late ordinary start keeps the allocator that owns `c`.
            assert!(h.prepare_ordinary());
            assert_eq!(h.store.uses_fast_heap(), Some(false));
            let tail = h.alloc(Layout::from_size_align(8, 8).unwrap());
            assert!(!tail.is_null() && !h.store.owns_boot_block(tail));
            h.dealloc(tail, Layout::from_size_align(8, 8).unwrap());
            h.dealloc(c, chunk);
            h.dealloc(b, chunk);
            h.dealloc(a, chunk);
        }
        assert_eq!(h.remaining.load(Relaxed), OFF);
    }

    #[test]
    fn only_an_ordinary_start_takes_the_fast_heap() {
        let h = booting();
        assert!(h.prepare_cli(&["check".into(), "a.ink".into(), "--json".into()]));
        assert_eq!(h.store.uses_fast_heap(), Some(true));
        assert_eq!(h.remaining.load(Relaxed), OFF);

        // Five ordinary arguments are not a worker request.
        let h = booting();
        let five = ["sandbox", "run", "a.inkz", "policy.json", "calls.json"];
        assert!(h.prepare_cli(&five.map(String::from)));
        assert_eq!(h.store.uses_fast_heap(), Some(true));

        // A worker request stays on System even when its limit is refused.
        let h = booting();
        let worker = ["sandbox", "worker", "--stdio", "--isolated", "many"];
        assert!(!h.prepare_cli(&worker.map(String::from)));
        assert_eq!(h.store.uses_fast_heap(), Some(false));
        let h = booting();
        let worker = ["sandbox", "worker", "--stdio", "--isolated", "0"];
        assert!(!h.prepare_cli(&worker.map(String::from)));
        assert_eq!(h.store.uses_fast_heap(), Some(false));

        // A second commit is refused and cannot change the allocator.
        let h = booting();
        assert!(h.prepare_ordinary());
        assert!(!h.prepare_ordinary());
        assert_eq!(h.store.uses_fast_heap(), Some(true));
    }

    #[test]
    fn concurrent_boot_claims_never_overlap() {
        let h = booting();
        let layout = Layout::from_size_align(40, 8).unwrap();
        let mut blocks: Vec<usize> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        (0..64)
                            // SAFETY: fresh blocks, never accessed.
                            .map(|_| unsafe { h.alloc(layout) } as usize)
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|w| w.join().unwrap())
                .collect()
        });
        blocks.sort_unstable();
        assert_eq!(blocks.len(), 512);
        assert!(blocks
            .iter()
            .all(|p| h.store.owns_boot_block(*p as *mut u8)));
        assert!(blocks.windows(2).all(|w| w[1] - w[0] >= 40));
    }
}
