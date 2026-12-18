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

## Review a signed transfer

The [portable data guide](portable-data.md#transfer-signed-records) covers
native saves. The browser and Node workers use the same checked record codec,
schema planning and signed package checks. They return candidate bytes. The
host owns persistence, concurrency and any single-owner transfer rules.

Use [the reader](data-packs.md#browser-and-node-reader) for an installation
that only needs data. Use an execution worker for a conversion. Both require
a verified catalog. An unsigned local preview cannot perform a transfer.

```js
const worker = await createSandbox({trust, store});
try {
  await worker.refresh(signedCatalog);
  const type = 'ink:sample.counter/v1/Count';
  await worker.openTransfer({
    data_policy: hostDataPolicy,
    targets: {[type]: 2}, required: [type],
    preserve_unknown: true, step_budget: 32,
  }, [inputInterfaces, nextInterface], [{
    type_id: type, from: 1, archive: converterBytes,
    policy: {package_sha256: approvedPackage, entries: {upgrade: {}}},
  }]);

  const request = {pin: approvedData, roots: ['item-0'], previous: baseBytes};
  const proposal = await worker.preflightTransfer(pack, request);
  if (proposal.plan.blocked.length) throw Error(proposal.plan.blocked.join(', '));
  checkSelectedRecordsAndLinks(proposal.items);
  const accepted = await worker.transfer(pack, request, (receipt, candidate) =>
    checkValuesAndLinks(receipt.items, receipt.upgraded, candidate)
  );
  await publishIfCurrent(accepted.receipt, accepted.document);
} finally {
  await worker.close();
}
```

The last three functions in the example are supplied by the application.
Use a fixed copy of the request and pack through review. The worker verifies
each call independently. To create a new document use `previous: null`.
Otherwise supply the current authenticated portable document. Omitting it
or submitting empty or corrupted bytes fails.

* Each host interface input is UTF-8 bytes for one `.inki` file or an array
  containing one release and its imports. Supply earlier and later releases
  separately. `data_policy` is the host's parsed [type policy](data-packs.md).
  A known input type left out of `targets` may survive as opaque bytes.
  Set `preserve_unknown` to false to block that case.
* Each converter receives one decoded old value. Pin its canonical
  `package_sha256` separately from the signed archive's exact byte digest.
  The worker checks both and requires an effect-free function with no
  additional grants. A conversion edge increments the schema version by
  one. Optional `add_fields` entries are pairs of type ID and old version
  for checked additive edges such as a new Option field.
* `preflightTransfer` checks the entire signed pack, the selected link
  closure, ID collisions, available schemas and the aggregate step count.
  It reports incompatibilities without calling converters. Missing or invalid
  input throws. Inspect indirect links and authorize the full closure before
  asking a converter to see values. The reader uses the same API and returns
  `plan: null` because it performs no conversions.
* `transfer` requires a review function that returns or resolves to exactly
  `true` to accept. It receives detached copies. The returned receipt has
  `source`, `items`, `converters`, `plan`, `upgraded`, `previous_sha256`,
  `document_sha256`, `document_bytes`, `records` and a decimal string
  `revision`. Each converter identifies its schema edge, entry, canonical
  package pin and signed release. The digest and revision cover the full
  candidate. Existing destination records never enter a converter.
* Pass an optional `signal` in the request. Cancellation is checked before
  dispatch, after computation and after review. Close the worker to interrupt
  ongoing computation. A declined, cancelled, revoked or stale proposal
  returns no accepted document. Keep effects out of both callbacks.
* Recheck the application's authority, pinned head, freshness and previous
  save digest in the host transaction before storing either the candidate
  or any side effects. The worker's final checkpoint read cannot lock an
  external store. One worker uses one trusted catalog. Native Rust hosts can
  also use independent data and converter registries.

The transfer profile allows 1 to 4 isolated metered converters per worker,
128 MiB of aggregate linear memory limits, 16 MiB of source archives, 16
release interface sets totaling 8 MiB and up to 256 migration steps. Each
request admits at most 4,096 roots and 4,096 selected records. The pack,
previous document, proposed document and JSON review each have an 8 MiB
limit. A destination has at most 65,536 records and 262,144 links. The SDK's
general request, data policy, time and pool limits still apply.

See [the example and cross-platform test](../examples/transfers/README.md)
for a live approval, a revocation and an exact native comparison.

### Commit a transfer locally

Both worker profiles support an optional transaction. The built-in
`indexedDBCheckpoints(name)` keeps the document in the same database as
the catalog. `memoryCheckpoints()` provides the same operations for a
process-local trial. A host can also keep using `transfer` with its own
database, signing service or storage API.

~~~js
// Use an application-owned slot. Make creation an explicit host decision.
const slot = 'profile-7';
const previous = await worker.loadDocument(slot);
if (previous === null && !creatingNewProfile) throw Error('Missing save');
const request = {pin: approvedData, roots: ['item-0'], previous};
const preview = await worker.preflightTransfer(pack, request);
if (preview.plan?.blocked.length) throw Error(preview.plan.blocked.join(', '));
checkSelectedRecordsAndLinks(preview.items);
const saved = await worker.transferAndSave(slot, pack, request, review);
const old = await worker.loadDocument(slot, {backup:true});
~~~

The review runs outside the transaction. The write checks the current
catalog signature, clock, cancellation and exact previous bytes. Only one
concurrent writer can replace those bytes. Rejection, stale state or a
transaction abort leaves both generations alone. On success the former
current bytes become the backup. The returned bytes and all later reads are
copies. No external events are sent by the store. If the app stops before
receiving the result, read the slot again and check the digest before retrying.

A slot is a host-supplied string of 1 to 256 UTF-16 code units without NUL,
scoped to the registry and original authority in the chosen database.
Choose a separate database per application and account. Reads retrieve
stored bytes even after revocation. Validate them under current host policy
before use. Treat the backup as recovery input. Recovery must never lower
the catalog checkpoint. Account for local quotas, origin storage eviction
and backups independently. Local storage cannot enforce ownership between
machines or protect against an untrusted host.

The existing three checkpoint operations suffice for ordinary transfers.
To implement the optional transaction on a custom store, also supply
`loadDocument(scope, slot, backup)` and `commitDocument(scope, slot, change)`.
Read returns a byte array or `null` if missing. In one atomic write compare
`change.signature` and `change.previous` against the current head and slot,
check the stored clock high-water mark and call `change.guard()` synchronously
just before replacing the slot with `change.document`. Retain the prior
generation. Resolve to exactly `true` only after the write commits. Abort
on any exception and return false on a conflict. Keep host callbacks and
external effects outside this transaction.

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
