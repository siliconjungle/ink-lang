# Running a metered Ink package in a worker

Use one worker per active package, [composition](composition.md) or
[procedural field](generation.md#continue-from-a-browser-or-node).
The host provides package bytes,
trust settings, storage and a [sandbox policy](sandbox.md). It chooses where
bytes come from and when to refresh them. No registry, account or application
framework is required.
Desktop Rust hosts can use the [same protocol in a supervised child](desktop-sandbox.md).

To accept typed records and links without any package execution, build the
[standalone data reader](data-packs.md#browser-and-node-reader) instead.

## Build

~~~sh
rustup target add wasm32-unknown-unknown
cargo build --locked --release --features bundled-sandbox
python3 tools/build_web_sandbox.py build/ink-worker
node tools/verify_web_sandbox.mjs target/release/ink build/ink-worker
~~~

Use a fresh output directory, Python 3 and a current Node with module workers
and Web Crypto. Add `--offline` to the build script for a populated Cargo
cache. To share a guest with other release targets, follow the
[release pin procedure](sandbox.md#share-a-trusted-compiler-across-release-targets).
The Node worker uses the built-in [Web Crypto implementation](https://nodejs.org/api/webcrypto.html)
directly. A browser worker needs Web Crypto in its secure context.
Ship the directory together. The module URLs are relative to
`sandbox.mjs`. The build checks the Wasm imports and exports and writes a
digest inventory to `ink-sandbox.json`. Pin the SDK itself through a trusted
release channel. A digest shipped alongside a replaced verifier cannot
authenticate the verifier.

Browsers require a secure context, module workers and permission to compile
the trusted Wasm module. Serve JavaScript with an appropriate MIME type.
Serve the Wasm as `application/wasm` without a redirect. Set the page and
worker CSP for the actual trusted origin. The test page uses
`default-src 'self'`, `script-src 'self' 'wasm-unsafe-eval'` and
`worker-src 'self'`. No guest source becomes JavaScript, a module URL, a
browser Wasm module or a WASI program.

## Signed sessions

~~~js
import {createSandbox, indexedDBCheckpoints} from './ink-worker/sandbox.mjs';

// Supply an independently pinned trust object and your own database name.
const store = indexedDBCheckpoints(databaseName);
const session = await createSandbox({trust, store, timeoutMs: 15000});
try {
  await session.refresh(catalogBytes);
  const {report, provenance} = await session.inspect(archiveBytes);
  const policy = await approvedPolicyFor(report, provenance);
  await session.open(archiveBytes, policy, previousSave);
  const result = await session.invoke('add', [2], async preview =>
    preview.events.every(event => allowedByHost(event)) &&
    await validResult(preview.result)
  );
  await persist(await session.save());
  for (const event of await session.pending()) {
    await deliverOnce(instanceId, event.commit, event.position, event);
    await session.acknowledge(event.commit, event.position);
    await persist(await session.save());
  }
} finally {
  session.close();
  await store.close();
}
~~~

The functions for approval, persistence and idempotent delivery belong to
the application. Use the [counter fixture](../examples/packages/counter)
for a working policy and calls. Keep the expected package digest, grants
and trust settings outside downloaded content. `inspect` is optional if the
host has a pinned policy. `open` always checks the package and grants. Use
`Uint8Array` for archive, catalog and save bytes. Omit a missing save.

* `refresh(bytes)` verifies a [signed catalog](package-registry.md), checks
  history and persists the checkpoint. `refresh()` checks the last locally
  retained signed bytes under the optional shorter `max_offline_age_seconds`
  policy as well. Zero disables reuse of an offline checkpoint. A failed update
  blocks admission until a successful refresh. Use one signature worker.
* Use a shared store for all sessions with the same registry ID and original
  authority. Keep that scope through planned key changes. The store
  implements `load(scope)` returning null or `{signature,catalog,observed}`,
  `current(scope)` returning the signature or null, and atomic
  `commit(scope,previousSignature,next)` returning a Boolean. The SDK ships
  IndexedDB and an ephemeral `memoryCheckpoints()` for one host lifetime.
  Share the same store object if using the latter. Rollback protection
  depends on retaining the latest checkpoint and a trustworthy clock. The
  included stores accept older records and retain the latest successful
  observation time in seconds on each new write.
* `await session.rotate(changeBytes, latestHeadBytes)` verifies the
  [signed transition](package-registry.md#replace-an-authority-during-normal-operation),
  advances the shared checkpoint and closes this worker. The second argument
  is optional. Store the returned policy before opening a new session.
  Reauthorize and restore only the last accepted save. An interrupted write
  can be retried with the same rotation and head.
* A shared checkpoint change is checked at admission and after asynchronous
  review. Another writer can still advance after the last check. Coordinate
  publication and delivery in the host for stricter ordering. New revocations
  become visible on refresh. An offline client can only use what it knows up
  to signed expiry or a shorter local maximum age. Keep checking policy
  before external delivery. A revoked session retains the last accepted save.
* The optional reviewer must return exactly `true` to accept. It gets a
  detached preview. A thrown error or refusal discards the candidate.
  A single-session rejection counts a fault. A composition veto cannot
  identify a faulty member, so it leaves member fault counters unchanged.
  Without a reviewer only the static policy applies.
  Serialize calls per session. Only accepted outcomes can be delivered.
  Use `status()`, `disable()` and `recover()` for host fault handling.
  Recovering checks grants and restores the accepted checkpoint.
* Keep wide integers exact with `BigInt`. Unsafe integral Numbers are
  rejected. Exact wide reads and writes require engines with JSON reviver
  source access and `JSON.rawJSON` respectively. Keep saves opaque.

## Linked packages

Check a proposed composition before installing code using the same
[public interface files](composition.md#review-a-plan-without-source) as the CLI.

~~~js
const preview = await worker.plan(plan, [
  {id: "sample", api: drawInterfaceBytes},
  {id: "total", api: counterInterfaceBytes},
], dependencyInterfaces)
const reviewedPlan = {...plan, interface_sha256: preview.interface_sha256}
~~~

Supply each .inki as bytes. The optional third argument is an array of
imported interface bytes. The worker accepts up to 8 MiB total. Previews
have no authority, do not access a package session and do not require a
catalog refresh. Pass the reviewed plan to `compose` to require a match.

Call `compose(plan, members, {budget, save})` in place of `open`.
Supply each member as `{id, archive, policy}`. Both options are optional.
All members use the worker's current catalog and the same pinned guest.
Each gets an isolated instance, its own permissions and a private outbox.

~~~js
await worker.refresh(catalogBytes)
const linked = await worker.compose(reviewedPlan, [
  {id: "sample", archive: drawBytes, policy: drawPolicy},
  {id: "total", archive: counterBytes, policy: counterPolicy},
], {save: previousSave})

const receipt = await worker.step({seed: 17, slot: 23}, async calls => {
  const n = calls.sample.result
  return n >= 1 && n <= 4 && calls.total.events.length === 1
})
await persistAtomically(await worker.save())
await deliverOnce(instanceId, linked.description.plan_sha256, "total",
                  receipt.stages.total.events[0])
~~~

The embedding supplies storage, instance identity, delivery and validation.
Drain retained events too. Call `pending("total")`, then
`acknowledge(commit, position, "total")` after delivery and persist again.
`status(id)`, `disable(id)` and `recover(id)` select a stage. If a publisher
is revoked at refresh, all members stop. A shared catalog change during review
prevents acceptance. Reauthorize the complete set before continuing.

The web profile caps the graph at four stages, 16 MiB of combined archives,
128 MiB of aggregate guest linear memory, 16 MiB of logical transfer, 4 MiB
of combined state and 4 MiB of combined pending data. Standard per-package
limits and the worker timeout also apply. Rejecting a change can require
recompiling the affected members on the next call. See the
[plan format and host responsibilities](composition.md).

## Bounded procedural fields

Call `openField(plan, members)` once to verify all archives and prepare
the pure generators. A member has a numeric `layer`, an `archive` byte
array and a host `policy`. Call `generate(plan, {budget, resume, sha256})`
with new edits and demand windows. The last two options travel together
when continuing a previous checkpoint. A pending receipt has no output.
Check `receipt.status` before applying any rows. The binary checkpoint is
portable to the CLI using the same compiler guest and package pins.
The [two-layer example](generation.md#generate-a-region-from-the-command-line)
covers the limits and trusted storage requirements.

## Explicit unsigned work

For local authoring, call `createSandbox({local:true})`, skip `refresh`,
then inspect and open the source archive with host-owned policy. This
disables publisher checks for that worker only. All guest limits and grant
checks remain active. Never fall back to this mode on verification failure.

## Shared worker budgets

```js
import {createSandboxPool} from './sandbox.mjs';
const pool = createSandboxPool({
  total: {workers: 4, memoryBytes: 2 * 1024 ** 3},
  perPrincipal: {workers: 2, starts: 16, exchanges: 100000},
});
const worker = await pool.spawn(7, {trust, store});
try {
  await worker.refresh(signedCatalogBytes);
  // Open, review, save and deliver through the usual trusted host.
} finally {
  await worker.close();
}
const {total, principal} = pool.remaining(7);
```

Keep a single pool per host accounting window. Use a host-assigned
nonnegative safe integer for each user. The total and per-user defaults
are four concurrent workers, 2 GiB of reserved outer Wasm linear memory,
256 launches, one million exchanges, 1 GiB of traffic and 3,600,000 active
milliseconds. A worker reserves its full 512 MiB maximum. Await closure
before reusing capacity. Lifetime limits survive replacements. Startup,
including readiness, consumes exchanges and active time. UTF-8 command,
input and reply bytes count as traffic. Active time rounds up to whole
milliseconds per exchange. Other users cannot spend the same reservations
while requests are in flight. Timeout and transport failures forfeit those
reservations.

This pool coordinates a single host realm. Other tabs, servers and host
processes need shared scheduling. It does not measure JavaScript heaps,
physical memory, graphics resources or CPU time outside a worker request.

## Resource model

The trusted worker checks its embedded interpreter digest and uses an
import-free outer module. Inside, Wasmi executes the same metered compiler
and evaluator guest as the native CLI. The guest has no imports. Signed and
unsigned packages are data. The worker never resolves package URLs. It reads
only its own modules and the pinned runtime.

The browser profile caps guest memory at 96 MiB, archives at 16 MiB and
state, pending and result data at 4 MiB each. Default limits are lower.
The outer linear memory ceiling is 512 MiB. This excludes browser, worker,
code and host buffers. Cap worker count, total memory, incoming message
sizes and work per frame. Reserve a smaller budget on constrained devices.
Each worker request has a 30 second timeout by default, configurable from
1 to 300,000 ms. Review functions and storage are host operations with
their own deadlines. A timeout or trap of the outer module terminates the
worker. Reopen from the last durably accepted save. The OS process and
browser engine remain trusted. Arrange additional isolation as appropriate.

## Conformance

The Node command above uses disposable test keys. Add
`--browser chromium`, `--browser firefox` or `--browser webkit` for the
loopback browser harness with the Playwright version from `bench/gpu`.
Only SDK assets and the test page are served. The harness compares save
bytes, fuel, events, generated rows and one preserved authored cell against
the native CLI. It exercises rejection, timeout-independent fuel limits,
recovery, corruption and revocation during review.

### Local reference measurements

Apple M4 Pro, default Cargo release settings, three fresh runs per engine.
Each column is the median across runs in milliseconds. Startup ends after
the worker handshake. Admission includes refresh, the deliberate invalid
archive check, separate inspection and open. The small call uses 32 timed
`clamp` requests after four warmups. The generator column uses 12 `fill`
requests including the authored row. Timings include messaging, policy,
review and checkpoint checks. Browsers use IndexedDB. Node uses memory.

| Engine | Startup | Admission | Small call p50 | Small call p95 | Cell p50 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Node 22.22.1 | 144 | 249 | 0.194 | 0.298 | 33.4 |
| Chrome 159 | 147 | 224 | 0.4 | 0.7 | 24.2 |
| Firefox 157 | 77 | 224 | <1 | 1 | 14 |
| WebKit 27.2 | 64 | 182 | 1 | 1 | 13 |

Firefox and WebKit report coarse timer readings. Keep instances warm and
schedule expensive algorithms asynchronously. These fixtures measure
specific programs and do not set a general per-frame work budget.

The release Wasm measured 9,628,134 bytes, 2,412,998 with gzip level 9.
In a separate size experiment with 16 codegen units, opt level 2 and LTO
off, using one static guest image removed a second copy. The worker went
from 16,984,060 to 9,646,765 bytes at that change. The native CLI went
from 54,712,768 to 47,309,168 bytes. These are compiler-profile and
platform-specific observations.
