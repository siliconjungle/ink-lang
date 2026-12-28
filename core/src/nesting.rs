//! How deeply a program may nest. The compiler walks programs recursively, so
//! every walk stops at some bound rather than running out of stack. The bounds
//! at each check are the ones an ordinary 2 MiB thread can hold, in a debug
//! build too. On the compiler's own stack they are [`DEEP`] times larger, far
//! beyond anything a person writes: the `ink` command always runs there, and a
//! host that checks large programs can use [`with_compiler_stack`] itself.
//! Proof terms, stored values and packages from untrusted sources keep their
//! own, smaller budgets.
use std::cell::Cell;

/// What the compiler's stack holds, as a multiple of an ordinary thread's.
pub const DEEP: usize = 32;
/// Address space for that stack. Pages are committed as they are touched, so an
/// ordinary build uses a few hundred KB of it.
#[cfg(target_pointer_width = "64")]
const STACK_BYTES: usize = 1 << 30;
#[cfg(not(target_pointer_width = "64"))]
const STACK_BYTES: usize = 128 << 20;

thread_local! {
    static SCALE: Cell<usize> = const { Cell::new(1) };
}

/// The bound for a recursive walk: `ordinary` on an ordinary thread.
pub fn limit(ordinary: usize) -> usize {
    ordinary * SCALE.get()
}

/// Room for a walk whose debug frames outgrow an ordinary thread at the ordinary
/// bounds. Work already on the compiler's stack stays there, and WebAssembly has
/// no second stack to use.
pub fn with_headroom<T: Send>(bytes: usize, work: impl FnOnce() -> T + Send) -> std::io::Result<T> {
    if SCALE.get() == DEEP || cfg!(target_arch = "wasm32") {
        return Ok(work());
    }
    on_stack(bytes, 1, work)
}

/// Run `work` on a stack that holds the deepest accepted program. The reference
/// interpreter also recurses much further there.
pub fn with_compiler_stack<T: Send>(work: impl FnOnce() -> T + Send) -> std::io::Result<T> {
    if SCALE.get() == DEEP {
        return Ok(work());
    }
    on_stack(STACK_BYTES, DEEP, work)
}

fn on_stack<T: Send>(bytes: usize, scale: usize, work: impl FnOnce() -> T + Send) -> std::io::Result<T> {
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("ink".into())
            .stack_size(bytes)
            .spawn_scoped(scope, || {
                SCALE.set(scale);
                work()
            })?;
        Ok(worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
    })
}
