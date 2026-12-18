# Checking and running a set of Ink packages

An author writes ordinary Ink. The **host** chooses the installed archives,
allowed entry points, connections, and limits. Ink checks the complete plan
before a step. Each stage runs in its own import-free interpreter instance.
Only explicitly connected values and the final host decision cross boundaries.

There are two levels of linking. An [Ink package](packages.md) links the
source of its locked dependencies into a single program under that package's
grants. The outer plan links separately admitted programs through checked
value signatures. Two stages using the same dependency each have their own
copy of its state. Cross-package inlining and native binary plugins would
require different trust assumptions and are outside this path.

## Try it

To publish two packages, admit them through a signed mirror and withdraw
one author, run the [two-author example](../examples/composition/README.md).
For a restricted process add `--isolated` to both `sandbox plan` and
`sandbox compose`. The [worker limits](desktop-sandbox.md#require-a-worker-from-the-cli)
apply to interface previews, link-only requests and complete steps.

Build the [restricted host](sandbox.md) and put the built CLI on PATH. Run
from a distribution checkout. Use a fresh directory for this local example.

~~~sh
mkdir -p build/linked
ink package pack examples/packages/draw -o build/linked/draw.inkpkg
ink package pack examples/packages/counter -o build/linked/counter.inkpkg
ink sandbox compose examples/composition/plan.json \
  --bind sample build/linked/draw.inkpkg examples/packages/draw/host-policy.json \
  --bind total build/linked/counter.inkpkg examples/packages/counter/host-policy.json
~~~

The first command after packaging prints a description. It includes the exact
input types, execution order, per-stage public API and program hashes, required
effects, separate policy digests, resource reservation and selected outputs.
It invokes no entry points. The description has no execution authority.

~~~json
{
  "format": 1,
  "stages": [
    {"id": "total", "entry": "add", "arguments": [{"from": "sample"}]},
    {"id": "sample", "entry": "draw", "arguments": [{"input": "seed"}, {"input": "slot"}]}
  ],
  "outputs": ["total"]
}
~~~

The two inputs are `u32`. The first package uses a named random stream to
draw a value in 1 through 4 from weights 50, 30, 15 and 5. The second adds
that value to a private counter, caps it at 100, and proposes one event.
Only the second stage needs state or event permissions. The receipt includes
the updated Count and the events, with a separate delivery record per stage.

~~~sh
ink sandbox compose examples/composition/plan.json \
  --bind sample build/linked/draw.inkpkg examples/packages/draw/host-policy.json \
  --bind total build/linked/counter.inkpkg examples/packages/counter/host-policy.json \
  --input examples/composition/inputs.json --state build/linked/state.json
~~~

Repeat the same command to advance the total by the same amount. The CLI
fixture produces 3 on the first call and 6 on the second. Each invocation
rechecks grants and the previous save and publishes by a single file rename
after successful validation. It performs no external deliveries. Pending
events accumulate until acknowledged by an embedding. Use a single writer.
The CLI accepts at most 1 MiB for a plan, 8 MiB for inputs and 96 MiB for a save.

For [signed distribution](package-registry.md), append
`--trust TRUST --cache DIR --source DIRECTORY_OR_URL`. A fresh cached
catalog also works with `--offline` instead of a source. Every archive must
pass against one catalog. The CLI checks again before acceptance and stops
if the signed revision changed. Unsigned local execution still requires a
host-provided archive pin, entry grants, event rules and limits.

## Review a plan without source

Once per release, each publisher can produce a public interface independently.
For trusted source in this checkout the commands are

~~~sh
ink package api examples/packages/draw -o build/linked/draw.inki
ink package api examples/packages/counter -o build/linked/counter.inki
~~~

An author with only the two public files and the proposed connections can
now check them in a CLI build without a bundled guest or any source archives.

~~~sh
ink sandbox plan examples/composition/plan.json \
  --api sample build/linked/draw.inki \
  --api total build/linked/counter.inki \
  --pin build/linked/reviewed.json
~~~

Provide an additional `--dependency FILE.inki` for each imported interface
that is not already bound to a stage. All stages resolve their own closures
by package name and public digest. Preflight rejects unknown exports,
unavailable or incompatible dependency APIs, untransferable arguments,
mistyped edges and cycles. It shows declared effects, including the
`@internal` marker when an effect cannot be named publicly. Runtime review
will show the actual checked grants needed. The CLI bounds API metadata
at 16 MiB per file and 32 MiB total. The optional output must be a new file.

Use `build/linked/reviewed.json` as the plan supplied to `ink sandbox compose`.
The host compares the reviewed `interface_sha256` with one freshly derived
from all metered source compilations. Reordering the file is harmless.
Changing a connection, entry point, output or public API invalidates the
pin. A private body change can leave this contract unchanged. The new code
still requires a new archive pin, policy review and a compatible save.

In Rust, `plan.preflight(&interfaces_by_stage, &dependencies)` returns the
same report. Set `plan.interface_sha256 = Some(report.interface_sha256)`
after review. There is no executable artifact in that report. Anyone can
generate a self-consistent digest for made-up metadata. Authenticate plans
and public files if origin matters. Never treat an interface or a preview
as a publisher signature, runtime permission or proof of program behavior.
Ink source imports within a package still require the full dependency source
for executable linking.

## Plan format 1

* Bind one archive and one policy to each stage ID. A stage invokes exactly
  one public function, query or change once per step. Disconnected stages
  also execute. Stage and input names start with an ASCII letter or underscore.
  Subsequent bytes may also be digits or hyphens. Maximum length is 128 bytes.
* Arguments are positional. Each comes from one named input or the entire
  result of another stage. Fan-out is allowed. Use a normal typed Ink function
  for projections or transformations. Cycles, missing stages, duplicates,
  invalid arity and inconsistent uses of a named input fail at link time.
  Ties among ready stages use ascending stage IDs. There is no implicit loop,
  event listener, direct state aliasing or assumed commutation of effects.
* Signatures are derived inside the metered compiler. Nominal types must
  match both the public type ID and the defining package's public API digest,
  including imported API hashes. Two compatible implementations can share
  a type. An unrelated public change can conservatively require both
  packages to relink against a common interface. No implicit conversions.
  Tables and owned local collections, including nested fields, cannot be ports.
* Only the listed final results appear in `receipt.outputs`. The trusted
  reviewer can inspect every proposed result, effect and event. The effect
  summary groups names for inspection. Matching names do not confer access
  to another stage. A package cannot select its own peers, filesystem paths,
  network access, permissions, callback handles or scheduling frequency.
* Treat edges as data disclosures. A host choosing to forward a sensitive
  result authorizes its recipient to inspect it. Type compatibility alone
  says nothing about that decision, or whether the value is fair or useful.
  Inspect plans and limits before installing them. Give a stage only the
  inputs it needs. Validate recipient-specific semantics before publication.

## Atomic review and recovery

Use `verified_language::sandbox::composition` in Rust, the
[desktop worker](desktop-sandbox.md) or the
[browser and Node SDK](web-sandbox.md#linked-packages). A complete runnable
Rust example is in [composition_bench.rs](../examples/composition_bench.rs).
The host supplies trusted bindings and validates all application rules.

~~~rust
let mut graph = Composition::link(plan, bindings, Budget::default())?;
let candidate = graph.propose(&inputs)?;
let ticket = candidate.ticket;
if !allows(&candidate.calls) || !authorization_is_current() {
    graph.reject(ticket)?;
    return Err("host declined the step".into());
}
let receipt = graph.accept(ticket)?;
persist_atomically(&graph.checkpoint())?;
~~~

1. Authenticate downloaded bytes and load host policy before linking.
   `Composition::link` alone checks package pins and grants. Use the
   registry client or equivalent application trust checks for provenance.
   Recheck revocation, expiry and user permissions after asynchronous review.
2. A trap, bad event, outbox overflow, rejected change returning `Err`,
   invalid input, host veto or disabled member prevents publication. A
   pure function or query returning a Result is ordinary data. Each failing
   sandbox accounts for its own execution faults. A typed change rejection
   or a graph veto has no fault penalty. Discarded speculative machines
   are recreated from their last accepted state when needed.
3. Use `invoke_validated` for synchronous review. For asynchronous review
   bind the ticket to its originating live graph. Resolve it exactly once.
   An unanswered proposal blocks another step. Disabling a member cancels
   the proposal for everyone. Recovery rechecks the member and its save.
4. Persist the complete checkpoint atomically before delivery. On storage
   failure, discard the in-memory advance and resume from the last durable
   checkpoint. Once a consumer receives an event, deduplicate on the host
   instance ID, plan digest, stage ID, commit and position. Acknowledge
   in order and persist again. External side effects cannot be rolled back.
5. Authenticate saves where tampering matters. A checksum does not prove
   origin. `Composition::resume` independently links the plan and validates
   every member before returning a replacement graph. The digest includes
   package and program identities, input routing, entry choices and outputs.
   Policy and guest changes require fresh authorization. Changes to the plan
   or source require an explicit [data migration](portable-data.md).

## Limits

Each stage keeps the [single sandbox caps](sandbox.md#resource-limits-and-threat-model).
The host can further restrict aggregate work through `--budget FILE` or
`Budget`. Missing budget fields take their defaults. A partial example is
`{"stages":2,"memory_bytes":67108864,"events":64}`. Validation reserves the
sum of the configured ceilings before opening any package. Arithmetic overflow
fails closed. The report shows reservations, not measured usage.

| Budget field | Default | Accounting |
| --- | ---: | --- |
| stages | 8 | At most 32 in the native host |
| archive_bytes | 32 MiB | Actual archives including repeated bindings |
| memory_bytes | 256 MiB | Guest linear memory ceilings |
| compile_fuel | 4,000,000,000 | One possible compilation per member |
| call_fuel | 480,000,000 | One possible reload and one call per member |
| compile_allocation | 768 MiB | Cumulative guest allocation requests for compilation |
| call_allocation | 256 MiB | Cumulative requests for reload and execution |
| transfer_bytes | 32 MiB | Logical arguments, result, pending data and two state buffers per member |
| events | 256 | Maximum new events per step |

Repeated edges count each time in the receiving argument list. JSON encoding,
temporary copies, host collections and compiler data add overhead beyond the
logical transfer and guest memory totals. Bound process memory, concurrent
sessions, wall time, retry frequency and storage in the embedding. Keep a
fresh checkpoint and review the [sandbox threat model](sandbox.md#resource-limits-and-threat-model).

## Reproduce the comparison

~~~sh
cargo test --locked --release --features bundled-sandbox --test composition --test package_registry
cargo run --locked --release --features bundled-sandbox --example composition_bench
~~~

The baseline executes two independent sessions. Only the linked path offers
the joint review and commit. Both run the same successful draws, updates and
acknowledgements. The example warms each path once and alternates order across
eight sets of 21 steps. It checks every intermediate value, output, event,
final per-member save and repeatability of each mode's call fuel. Startup
excludes process launch, file reads and transport. Timed steps exclude
acknowledgement, storage and delivery. Use the workload to assess overhead,
never to authorize a rewrite or to infer a frame budget.

With Rust 1.90, release opt-level 2, 16 codegen units and LTO off on an Apple
M4 Pro, five fresh processes gave the following medians of per-run statistics
for the initial unpinned comparison at revision `474a3e0d`.
All 840 measured steps per mode matched on values, events and final saves.
The largest cost difference was at admission. Keep a verified graph alive
across steps where policy permits.

| Path | Admission median | Step median | Step p95 | Call fuel per 21 steps |
| --- | ---: | ---: | ---: | ---: |
| Independent sessions | 64.98 ms | 4.619 ms | 5.073 ms | 263,699,715 |
| Checked plan | 77.45 ms | 4.613 ms | 5.017 ms | 263,602,800 |

The small warm timing difference is within run-to-run variation. These figures
measure this fixture and this guest build only. The two admission paths request
different guest metadata. Semantically equal results can have different fuel
costs. Size each policy for its actual path and include recovery tests.

The same comparison with the public interface pin checked at admission
measured 65.76 ms and 78.51 ms for independent and linked startup, respectively.
Warm medians were 4.655 ms and 4.677 ms. The author-time public check alone
took 7.08 microseconds with decoded interfaces already in memory (median of
five runs of 501 checks). That operation cannot replace admission or predict
execution costs.
