# Supervising a desktop sandbox

A trusted host can launch an installed Ink CLI for one package or one
[checked plan](composition.md). The child runs the same
[metered compiler guest](sandbox.md) and the same admission, review and
catalog code as the [web worker](web-sandbox.md). Keep one worker alive
across calls. A stopped child cannot publish another proposal. Its last
durable checkpoint belongs to the embedding application.

## Running the example

Install the Rust Wasm target and build the two binaries from the same checkout.

~~~sh
rustup target add wasm32-unknown-unknown
cargo build --locked --release --features bundled-sandbox --bin ink --example worker_bench
target/release/examples/worker_bench "$PWD/target/release/ink"
~~~

The [example](../examples/worker_bench.rs) uses the local counter fixture.
It alternates the order of six pairs of runs. Each run contains 51 proposals,
two explicit rejections and two restarts of the guest inside the worker.
It compares the previews, outcomes, fuel, event cursors, full save and
post-acknowledgement save. Its final exercise keeps a healthy worker running
while a second receives truncated archives, exhausted compilation budgets,
denied entries and invalid arguments. The report contains raw nanoseconds.
No disk flush, network download, rendering or external event delivery is timed.

On an Apple M4 Pro, both runners produced matching outcomes and checkpoint
bytes for all 306 proposals per runner. The separate worker rejected 64
invalid or fuel-limited admissions and 128 denied or ill-typed calls.
Its healthy peer made nine matching commits, including one after the other
worker exhausted its exchange allowance.

| Operation, median | Embedded session | Supervised child |
| --- | ---: | ---: |
| Admission, 6 pairs | 8.25 ms | 142.04 ms |
| Steady call, review, save, acknowledgement and second save, 276 pairs | 0.496 ms | 0.569 ms |
| First such call after rejection, 12 pairs | 10.82 ms | 10.89 ms |

This release build used optimization level 2, 16 code generation units and
no LTO. Admission includes process startup and guest digest comparison for
the child. The embedded host reuses process-level initialization across runs.
The short counter example measures transport and serialization overhead.
It cannot predict timings for larger inputs. Keep a worker for the active
session instead of spawning one per call.

## Host decisions

The application selects an absolute path to a trusted, installed binary.
Never take this path, a trust root, an expected hash, a policy or a budget
from a downloaded package. Pin the executable through the installation
mechanism. The guest hash reported by the handshake lets a trusted host check
for a build mismatch. It cannot authenticate the executable reporting it.

Use `Mode::Local` for an explicit local preview. For distributed packages
use `Mode::Registry(&trust)` with the host's [registry settings](package-registry.md).
Use one signature worker per process. Supply catalog bytes with `refresh`.
Persist the last verified catalog and its separately protected signature.
On restart pass both as the previous head, even when working offline.
Reject a failed or inactive refresh. A worker retains the last head for
rollback checks while admission is suspended. The host selects the transport,
the refresh schedule and the shared checkpoint store. Coordinate concurrent
hosts there and refresh reviews if another host accepted a newer head.
Revocation takes effect once observed. A worker cannot learn of a remote
revocation while offline. Approval also checks expiry against the system clock.

An embedding can keep external actions out of review. Here the caller
persists the candidate's accepted state and outbox before any delivery.

~~~no_run
use verified_language::sandbox::{Policy, process::Worker};
use serde_json::json;

fn update(
    worker: &mut Worker,
    archive: &[u8],
    policy: &Policy,
    previous: Option<&[u8]>,
    persist: impl FnOnce(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    worker.open(archive, policy, previous)?;
    let request = worker.propose("add", &json!([3]))?;
    let allowed = request.preview().result["value"].as_u64()
        .is_some_and(|n| n <= 70);
    if !allowed {
        return request.reject();
    }
    request.accept()?;
    let checkpoint = worker.save()?;
    if let Err(error) = persist(&checkpoint) {
        worker.close();
        return Err(error);
    }
    Ok(())
}
~~~

Call `open` only once per child. Subsequent calls start at `propose`.
The review exclusively borrows the worker. Dropping it sends a rejection.
The host still validates application-specific invariants and each requested
effect. A single-package rejection counts toward its fault threshold.
Rejecting an entire plan discards peer candidates without blaming each peer.
Use `plan` to preview public interface bytes before admitting source.
Use `compose` in place of `open` and `step` in place of `propose` for a plan.
The preview grants no authority. Plan approval is atomic across all stages.

Deliver from the durable outbox with idempotency keys scoped to the save,
member, commit and position. Acknowledge delivered events and persist again.
On any ambiguous failure during acceptance, saving or persistence, close
the worker. Restore only the last independently confirmed durable generation
in a newly authorized child. A caller can lose the response to a completed
commit. Never deliver from an unconfirmed response or from a preview.
Protect stored bytes against tampering, stale writes and rollback.

## Limits and trust boundary

| Default | Scope |
| --- | --- |
| 30 seconds | One request, from submission through pipe write and reply read |
| 1 hour | Cumulative active exchanges, excluding idle review time |
| 1,000,000 exchanges | Includes setup, errors, reviews, saves and acknowledgements |
| 1 GiB | Total framed traffic in both directions |
| 6, 16 and 24 MiB | Command, primary bytes and auxiliary bytes per request |
| 24 MiB | Maximum reply including checkpoint data, before the frame header |
| 4 stages | One worker plan, up to 128 MiB aggregate guest linear memory |

Use `restrict` to reduce the remaining limits, including while reviewing.
Traffic and elapsed-time limits complement the guest fuel and allocation
limits. The worker profile also caps archives, outputs, pending events and
state. A single I/O thread handles both pipe directions. Exhaustion, invalid
framing and unexpected disconnection retire the worker. Closing and dropping
the handle both terminate and reap the child. Normal guest errors leave the
channel usable. A timeout bounds how long the caller waits for a reply.
Process creation, caller-side encoding, decoding, scheduling delays and
termination or reaping can add time. Use a scheduler outside the UI thread.

The desktop command is `ink sandbox worker --stdio`. It uses private pipes
and a cleared environment. Treat the protocol as an internal, versioned
interface between trusted binaries. Do not expose the pipes as a network
service or give any guest their handles. Each package runs in import-free
Wasm, including compilation. The trusted CLI still has the OS permissions of
its account. Add platform-specific privilege reduction, total resident-memory
and process-count controls, scheduler limits and independent security review
as appropriate. A child boundary alone cannot contain a compromised runtime.
Systems that prohibit child processes can embed the metered `Session` API
subject to their own execution, scheduling and deployment rules.

See Rust's [process lifetime](https://doc.rust-lang.org/std/process/struct.Child.html),
[environment clearing](https://doc.rust-lang.org/std/process/struct.Command.html#method.env_clear)
and [bounded receive](https://doc.rust-lang.org/std/sync/mpsc/struct.Receiver.html#method.recv_timeout)
documentation and the [WebAssembly security model](https://webassembly.org/docs/security/).
