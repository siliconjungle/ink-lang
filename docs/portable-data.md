# Portable application data

[Runtime checkpoints](portable-snapshot.md) retain exact executable identities.
The portable module stores independent values that can survive a compiler
change or move between hosts. Public IDs come from the [package interface](packages.md).
An application chooses which types and versions to admit. A data file cannot
install a package, choose a migration path or grant a capability.

## Flow

1. Build a portable::Catalog from the checked interfaces for each supported
   release. The catalog maps a public type ID and a positive schema version to
   a structural descriptor. A role or shape change under the same identity and
   version fails. Include older definitions while an upgrade is supported.
2. A Definition encodes one value with the existing checked snapshot codec.
   The identity binds the public ID, schema version, shape and role. A
   Document contains entries keyed by stable object ID, explicit links and
   independent payload bytes. Its sorted encoding covers the complete document
   with SHA-256. A checksum detects damage. Authenticate saves separately.
3. Use Document::select to copy named roots and their transitive links. Cycles
   are allowed. Document::combine rejects ID collisions. Only data travels.
   Decide whether a transferred object is permissible before combining it.
4. Use Catalog::preflight with an Admission naming the destination versions,
   required types, preservation policy and total migration budget. Each entry
   is ready, preserved opaque, upgraded by a known path or blocked. Unknown
   optional bytes can round-trip untouched. Required missing types, inconsistent
   known data and downgrades fail. A destination can reject all unknown data.
5. Register edges from version N to N+1. Migration::AddFields preserves existing
   field types and fills missing Option fields with None. Supply typed defaults
   through Definition::with_default for other additions. Renames and conversions
   require an explicit function. Migration::Ink uses an approved pure package
   entry under sandbox budgets. Every output is checked against its target
   schema. The original document stays untouched on any failure.
6. Store::upgrade publishes the complete validated document with a checked
   previous revision, advisory writer lock, revision conflict check and
   same-directory replacement. Store::open reports recovery from a damaged
   current file. A manual rollback writes a new revision. A missing or invalid
   pair of existing saves does not silently create a blank document. Use a
   dedicated trusted directory and retain external backups. Directory sync is
   performed on Unix. Filesystem atomicity and power-loss behavior depend on the
   platform and volume.

The Rust API is exercised end to end in [tests/portable.rs](../tests/portable.rs).
The [migration example](../examples/packages/migrate/migration.ink) maps an
old record to a renamed field and an explicit default in ordinary Ink.
Use immutable application payloads. Export a value record for a table or
a mutable collection. This layer does not copy process handles, pending
external operations or authorization state. Its wire limits are 8 MiB per
value, 64 MiB per document, 65,536 entries and 256 explicit links per entry.

## Transfer signed records

[Browser and Node hosts](web-sandbox.md#review-a-signed-transfer) support
the same link selection and typed conversions with host-managed storage.

The destination chooses the records, schemas, conversion code, quotas and
application rules. A [data pack](data-packs.md) can come from one signed
catalog and a converter from another. Neither author can nominate the other.
Pin the profiles, trust settings, public definitions and expected digests in
the host. Give each registry a persistent, private checkpoint directory shared
by its cooperating clients. An offline decision sees the last verified head.
Refresh it according to the host's freshness and revocation policy.

`SignedSelection::open` verifies the **complete** data release against its
pinned SHA-256, version range, type rules and limits. It then copies the
requested roots and everything they link to. The receipt names the whole
release. `items()` and `document()` expose the selected subset. Review that
closure, including indirect links, before sending any value to a converter.

For an application that already understands these schemas, use
`selected.install(&store, |candidate| ...)`. This path needs no execution
guest. Validate the exact candidate, including existing records, in the
closure. An error vetoes the transaction.

For a schema conversion, use the desktop Rust API below. The host supplies
`data_client`, `code_client`, a trusted absolute CLI path, an authenticated
principal, a shared [worker pool](desktop-sandbox.md#restricted-worker-pool)
and the rest of the inputs. The two clients may also be the same one.

```rust
use std::collections::BTreeMap;
use verified_language::portable::{SignedSelection, isolated::{Member, Workers}};

let selected = SignedSelection::open(
    &data_client, &profile, &pack_bytes, &pinned_pack_sha256, ["item-0"],
)?;
check_incoming(selected.items())?;

let workers = Workers::new(&pool, principal, &ink_executable);
let edge = ("ink:sample.counter/v1/Count".to_owned(), 1);
let bindings = BTreeMap::from([(
    edge, Member { archive: &converter_bytes, policy: host_grant },
)]);
let mut session = workers.verified(&code_client, &schemas, bindings)?;
let (saved, plan) = session.import_signed(
    &store, &selected, &admission, &cancel, |proposal| {
        check_destination(proposal.document, proposal.plan, proposal.bindings)
    },
)?;
```

* `host_grant` pins the canonical package and grants one pure `fn`. The
  signed catalog separately authenticates the exact bytes of the archive,
  including any formatting added by `ink package pack`. All
  reads, writes, event grants and channels must be empty. Admission checks
  all releases before starting a child. Each edge runs in its own restricted
  worker with a matching compiler guest. The host rechecks the output
  against the exact next schema before proceeding to another step.
* A session permits up to 32 signed edges, 32 MiB of source archives and
  512 MiB of aggregate guest linear memory limits. The pool can be stricter.
  The default admission allows 1,024 steps total, with at most 64 per record.
  A registered `AddFields` edge may be mixed with signed converters. An
  embedded `Migration::Ink` never substitutes for a supervised edge.
* `import_signed` sends only the decoded old value of each incoming record
  that needs conversion. The host keeps links, IDs, authorization state and
  existing destination records private. A collision rejects the entire
  import. Use `session.upgrade` to convert the destination's own records.
  For an independently authenticated `Document`, `session.import` checks
  the converter only. A portable checksum cannot authenticate the sender.
* The review callback sees the proposed revision, the per-record decisions,
  all admitted converter receipts and the original signed selection, if any.
  Comparing values to the source, checking ranges, resolving allowed assets
  and limiting graph expansion are application responsibilities. Perform
  external effects only after a successful return. Keep any required
  provenance separately. The save does not carry execution authority.
* The store checks the save token and recovery state, then takes nonblocking
  locks on the relevant local registry checkpoints. It checks both signed
  heads, clocks and cancellation again before publishing under those locks.
  A stale writer, busy checkpoint, changed head, failed conversion or veto
  cannot publish partial results. Reopen the session and selection after
  refreshing a catalog. Cancellation is cooperative between steps and at
  the commit boundary. Filesystem errors after replacement require reopening
  the store. Revocation affects future admissions and leaves earlier saves
  intact until the host chooses a recovery policy.

This is a copy operation. A host enforcing single ownership or preventing
replay across destinations also needs its own durable transfer ledger.

### Run the signed transfer example

From a native checkout with the [compiler guest prerequisites](sandbox.md),
run the following commands. Choose the corresponding executable on Windows.

```sh
cargo build --locked --release --features bundled-sandbox --bin ink --example portable_worker
target/release/ink sandbox doctor
target/release/examples/portable_worker target/release/ink 9 32
```

The [example](../examples/portable_worker.rs) creates a disposable local
catalog with distinct data and converter keys, caches both releases and
reopens them offline. A linked cycle includes one tag preserved verbatim.
The host checks every converted value and link, the existing local record,
the exclusion of an unselected item and the exact published bytes. A final
attempt revokes the converter during review and verifies that the original
save survives. The [integration tests](../tests/support/portable_workers.rs)
also exercise independent registries, data revocation and rollback.

The last two arguments are measured pairs and converter calls per transfer.
The first pair is a warm-up. Subsequent pairs alternate order. Each sample
includes signed data verification, selection, host review and publication.
The cold case also admits and starts a fresh restricted converter. Registry
setup, initial store creation, teardown and independent read-back are outside
the timer. On one macOS ARM64 release build the 32-record medians were
166.17 ms fresh and 26.99 ms retained across nine pairs. At 1,024 records,
five pairs measured 343.60 ms and 207.43 ms. These include filesystem sync
and describe this fixture only. Run transfers off the presentation thread.
