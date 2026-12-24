# Supervising a desktop sandbox

A trusted host can launch an installed Ink CLI for one package or one
[checked plan](composition.md). The child runs the same
[metered compiler guest](sandbox.md) and the same admission, review and
catalog code as the [web worker](web-sandbox.md). Keep one worker alive
across calls. A stopped child cannot publish another proposal. Its last
durable checkpoint belongs to the embedding application.

## Require a worker from the CLI

Append `--isolated` to `ink sandbox inspect`, `run`, `replay`, `bench`,
`plan` or `compose`. Each command starts one restricted child with the
same profile as `ink sandbox doctor`. All calls in the command share that
child. The [generation command](generation.md#generate-a-region-from-the-command-line)
also accepts `--isolated` and manages its own pool. An unsupported platform,
failed launch, timeout or over-budget request fails the command. The
direct path used when the option is absent runs the metered Wasm guest in
the CLI process for source operations.

For a local, trusted authoring fixture run the following from a checkout.

~~~sh
ink sandbox doctor
ink package pack examples/packages/counter -o counter.inkpkg
ink sandbox inspect counter.inkpkg --isolated
ink sandbox run counter.inkpkg examples/packages/counter/host-policy.json \
  examples/packages/counter/calls.json --state counter.save \
  --record counter.trace --isolated
ink sandbox replay counter.inkpkg examples/packages/counter/host-policy.json \
  counter.trace --isolated
~~~

For these six commands the JSON field `isolation` identifies the actual
worker profile. [Generation](generation.md) uses a pool across layers and
reports the boolean `isolated`. All seven commands reserve `--isolated` before
parsing file names. Use `./--isolated` to name a file literally.
In `bench`, `startup_us` includes launch and admission.
Each call time includes the proposal and acceptance exchanges. Checkpoint
serialization at the end is outside those times.

The trusted parent opens the requested files and checks any signed catalog
against the exact in-memory archives, including their package metadata.
It passes bytes over private pipes. For `plan`, the child parses the public
interface files. For executable inputs, compilation and evaluation stay
in the child. No registry token or storage path is passed as a worker
capability. With catalog options, authorization is checked again before
publication. A changed or unavailable catalog can therefore fail a command
after it has finished computing. Use `--offline` with an unexpired verified
cache to perform both checks locally. See the
[two-author example](../examples/composition/README.md) for the full cycle.

The worker has a 512 MiB reservation. Its protocol accepts commands up to
6 MiB, archive payloads up to 16 MiB and checkpoint inputs up to 24 MiB.
An interface preview is limited to 8 MiB across all interfaces. One package
can request at most 96 MiB of guest linear memory and 4 MiB each of state,
pending events and results. A composition allows up to four stages with
128 MiB combined linear memory, 16 MiB of transfers, 4 MiB of combined state
and 4 MiB of combined pending events. Lower host and policy limits apply.
A direct session can be too large to reopen in a restricted worker.

## Restricted worker pool

For untrusted desktop content, launch through `WorkerPool::spawn`. First run
`ink sandbox doctor` with the installed binary under the actual deployment
account. This command starts a disposable worker with a 512 MiB reservation.
Use `--memory-mib N` for a different size. A failed policy, mismatched worker
or unavailable OS mechanism stops startup. Never retry such a failure by
silently calling the less restrictive `Worker::spawn`.

~~~no_run
use verified_language::sandbox::process::{Mode, ProcessLimits, Quota, WorkerPool};
use std::path::Path;
use verified_language::package_registry::Trust;

fn launch(installed: &Path, trust: &Trust) -> Result<(), String> {
    let host = Quota { workers: 4, memory_bytes: 2 << 30, ..Quota::default() };
    let user = Quota { workers: 2, memory_bytes: 1 << 30,
        starts: 32, exchanges: 200_000, ..host };
    let pool = WorkerPool::new(host, user)?;
    // One authenticated user selected by the embedding host.
    let alice = 7;
    let mut worker = pool.spawn(alice, installed, Mode::Registry(trust),
        ProcessLimits::default(), 512 << 20)?;
    assert!(worker.isolation().is_some());
    // Refresh with signed bytes and the last durable head before opening.
    worker.close();
    let (_, remaining) = pool.remaining(alice)?;
    assert_eq!(remaining.starts, 31);
    Ok(())
}
~~~

Keep one pool for an entire accounting window. Clones share counters. The
host binds principals to authenticated identities, including all their
packages. A replacement consumes another start and keeps all previous
charges. Slots and reserved memory return after closure. Attempts that
reach process setup consume a start even if the OS rejects the executable.
The global start limit also bounds the number of stored principal IDs.

The pool reserves the active time window and maximum reply bytes under
one lock before sending a request. Other users cannot spend the same
capacity concurrently. A completed reply returns unused time and bytes,
including for guest errors. A failed transport forfeits the reservation.
The limits include setup frames and reviews. Host code outside the exchange
and idle review time do not consume active time. A scheduling failure can
retire a worker even if capacity may later return. Use `Review::abort` to
retire during a pending review and restore from durable state. Quotas
are local to this pool. Persist service-level limits separately when hosts
restart or share users across processes or machines.

| Deployment | Native restrictions | Memory accounting |
| --- | --- | --- |
| Linux x86-64 and AArch64, little-endian | Close nonstandard descriptors, disable core dumps and privilege gains, install an architecture-checked [seccomp filter](https://docs.kernel.org/userspace-api/seccomp_filter.html) for the non-JIT interpreter. File opens, network and process creation are denied. Requires `close_range`, procfs and filter synchronization. | Hard address space limit including the executable. Reject an oversized image at startup. |
| macOS CLI | Close inherited descriptors and request the named pure-computation profile from the system SDK. The API is deprecated. It can fail inside another sandbox. For a signed application, evaluate [App Sandbox](https://developer.apple.com/documentation/security/app-sandbox) and the release packaging independently. | The parent samples resident bytes and the [kernel's lifetime peak physical footprint](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/resource.h) every 10 ms. It also checks the footprint before accepting each reply. A limit breach or measurement failure retires the child. A spike can occur before detection. Physical footprint and resident bytes measure different things. |
| Windows 10+ | Create the worker in a fresh [AppContainer](https://learn.microsoft.com/en-us/windows/win32/secauthz/implementing-an-appcontainer) with no added capabilities. Pass only its standard handles. Require a single-process [job](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects) with kill-on-close. Install the executable where the container can run it. The launcher does not change file permissions. | Per-process committed memory limit in the job. Validate on Windows before release. |

The restricted CLI and its launcher must agree on the v2 profile. The
CLI charges each request through its [Rust allocator](https://doc.rust-lang.org/std/alloc/trait.GlobalAlloc.html)
against the worker's memory limit. The budget includes live allocations
from startup. Resizing reserves the entire new buffer before crediting
the old one. A request that cannot fit fails before reaching the system
allocator. Rust may abort the worker on allocation failure. Recover from
the last accepted save. Ordinary commands turn off metering, and library
consumers retain their own allocator.

With the default `fast-heap` feature, ordinary commands also allocate
through mimalloc. An isolated worker always keeps the system allocator, so
its address-space limit and initial image check are unchanged. The choice
is made once, from the same arguments that select metering. See the
[measurement](../reports/cli-fast-heap-2026-12-24/README.md).

`ink sandbox doctor` reports `rust_heap` with the limit, live bytes and
the peak reservation so far. `Worker::heap_usage()` charges one exchange.
These figures cover requested Rust allocation sizes. They exclude allocator
overhead, stacks, direct OS mappings and memory allocated outside this
allocator. The OS controls above and the guest limits remain necessary.

The trusted child signals readiness before receiving any configuration
or package bytes. Unix workers first check that reading their executable
and binding a loopback datagram socket are denied. No packets are sent.
The Windows child checks its token and job membership. These checks detect
configuration mistakes. Continue to authenticate the installed CLI itself.
Keep the guest's independent memory, fuel, allocation and effect limits.
Size the host for its own buffers, I/O threads and OS overhead as well.

## Keep a region open for editing

Use [the isolated generation API](generation.md#reuse-a-region-from-rust)
for an editor that repeatedly runs the same pure algorithms over a moving
window. Pass a shared worker pool, the host's principal, the absolute path
to the installed CLI, a connected registry client and host-approved members.
A member holds an archive and a policy for exactly one layer.

~~~no_run
use std::{collections::BTreeMap, path::Path, sync::atomic::AtomicBool};
use verified_language::{
    generation::isolated::{Accepted, Member, Receipt, Workers},
    package_registry::Client,
    sandbox::process::WorkerPool,
};

fn generate(
    pool: &WorkerPool, principal: u64, cli: &Path, catalog: &Client<'_>,
    members: BTreeMap<u32, Member<'_>>, start: &[u8], edit: &[u8],
    cancel: &AtomicBool, validate: impl Fn(&Receipt<'_>) -> Result<(), String>,
) -> Result<Accepted, String> {
    let workers = Workers::new(pool, principal, cli);
    let mut session = workers.verified(catalog, start, members)?;
    let first = session.generate(start, 64, None, cancel, &validate)?;
    let next = session.generate(edit, 64, Some(first.resume()), cancel, &validate)?;
    Ok(next)
}
~~~

The two [example requests](../examples/regions/start.json) fit in 64
evaluations each. For larger plans, a batch can return a pending receipt.
Check `receipt.output` in the review. If it is absent, keep the checkpoint
private and resume the same plan until complete. The callback can reject
any proposal. It must leave external state untouched. Cancellation or
a catalog change during review can still stop delivery. Commit the new
field and its trusted digest only after success.

The coordinator checks the signed catalog and all package identities.
The restricted child receives an already selected archive and grant. It
runs in local mode with no registry access. Refresh the host cache on your
own schedule. A changed cache checkpoint or expired admission requires a
new session. An offline process learns of a revocation through a refresh.
Choose an acceptable maximum age for offline use.

## Running the example

Install the Rust Wasm target and build the two binaries from the same checkout.

~~~sh
rustup target add wasm32-unknown-unknown
cargo build --locked --release --features bundled-sandbox --bin ink --example worker_bench
target/release/examples/worker_bench "$PWD/target/release/ink"
target/release/examples/worker_bench "$PWD/target/release/ink" --isolated
cargo build --locked --release --features bundled-sandbox --example worker_load
target/release/examples/worker_load "$PWD/target/release/ink" 50000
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

### Isolated launch and recovery measurements

On the same class of Apple M4 Pro, a second comparison used six pairs
per mode. The supervised and restricted children gave identical outcomes
to their respective in-process controls on 306 proposals each. The local
release build used optimization level 2, 16 code generation units and no
LTO. The steady-state difference is small relative to run-to-run variation.

| Median | Supervised | Restricted pool |
| --- | ---: | ---: |
| Launch and admission | 142.34 ms | 142.77 ms |
| Steady call, decision, save, acknowledgement and second save | 0.578 ms | 0.568 ms |
| First call after a rejected review | 10.94 ms | 10.99 ms |

The [load test](../examples/worker_load.rs) runs five users in one pool.
Four independently compare results with the expected counter progression.
Each hashes the entire sequence of saves before and after event delivery.
All four histories matched at 50,000 commits per user. The run included
1,250 rejected proposals, 1,500 invalid arguments, 500 recoveries and 68
worker replacements during review or outbox replay. The fifth user reached
the fuel limit 1,875 times with unchanged saved state. The pool charged
1,016,984 exchanges and 466,013,227 framed bytes in 48.83 seconds.
This is one fixture on one Mac, with in-memory saves, no service traffic
and no external event delivery. Measure representative loads separately.

### Allocation accounting measurements

Five alternating pairs of 10,000 accepted calls on the M4 Pro used the
same guest bytes and checked all four save histories in each pair. Each
run used four successful users plus a fifth hitting its fuel limit. The
table compares the old profile with v2, including the extra usage queries.
The calls overlap between users. Timings are observations on this fixture.

| Median | v1 | v2 |
| --- | ---: | ---: |
| Per-user median call across 20 histories | 0.622 ms | 0.627 ms |
| Entire run | 2.552 s | 2.619 s |
| Ordinary CLI source check, 25 trials | 16.34 ms | 16.50 ms |

A longer v2 run on each of macOS and an Ubuntu ARM64 VM completed 100,000
commits per successful user. Each host recorded 2,034,010 exchanges,
3,750 fuel traps, 1,000 recoveries and 134 replacements. The four history
digests matched across hosts. The largest observed Rust reservations were
37,345,529 and 37,335,097 bytes respectively. The elapsed times were 124.76
and 137.00 seconds. The hosts shared one machine during these checks.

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
Wasm, including compilation. The standalone `Worker::spawn` API and private
`--stdio` command retain the account's OS permissions. The pool adds a
mandatory native handshake. A child boundary alone cannot contain a compromised
runtime. Seek independent security review before public deployment.
Systems that prohibit child processes can embed the metered `Session` API
subject to their own execution, scheduling and deployment rules.

See Rust's [process lifetime](https://doc.rust-lang.org/std/process/struct.Child.html),
[environment clearing](https://doc.rust-lang.org/std/process/struct.Command.html#method.env_clear)
and [bounded receive](https://doc.rust-lang.org/std/sync/mpsc/struct.Receiver.html#method.recv_timeout)
documentation and the [WebAssembly security model](https://webassembly.org/docs/security/).
