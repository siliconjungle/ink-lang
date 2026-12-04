# Four-expansion integration design and open work

This file preserves implementation decisions for the active goal. It is not an
acceptance receipt. All four requirements in four-expansions.md remain in scope.

## Exact immutable data images (next integration milestone)

The current procedural constructor experiment is not a replacement proof for an
unchanged program. Add a backend-independent, sealed checked data-image object:

- Bind an actual immutable source literal/frozen value and its exact type/site
  to the original checked module. Hashes locate inputs; inspect the actual value.
- Check an ordinary pure generator module and closed entry. Reject state, effects,
  borrowed host inputs, unknown output forms and exhausted checking budgets.
- Evaluate the entire generated value with the reference evaluator and compare
  exact typed values/bits with the original. Prefixes and fingerprints reject
  proposals only. Keep core Type/Expr/Program meanings and versions unchanged.
- Let the JavaScript emitter consume only this checked image. A private generated
  provider must return fresh owned data at each original literal construction
  site, so existing freshness/ownership assumptions remain true. Do not substitute
  shared mutable arrays. Preserve source work/charges and validation positions;
  private bounded codec work is implementation support, not extra authored work.
- Runtime assembles all provider/module/metadata files. Preserve the complete
  original public interface and logical metadata except artifact digests. Use
  structured emission, not text replacement of schemas, quoted names or bodies.
- Planner compares complete artifacts, cold and warm lifecycles and memory with
  existing literal/codec strategies. Small/opaque data already show losses. Keep
  the ordinary path without compatible evidence. Re-run acquisition after the
  real consumer exists; the constructor prototype is supporting evidence only.

Frozen mathematical sharing already exists (docs/frozen-literal-sharing.md).
It does not provide this runtime storage/generator consumer. Reuse existing source
image/frozen validation where possible instead of introducing another authority.

## Cross-module facts and captured immutable values

Existing linking carries many invariants after whole-source assembly. The useful
extension is reuse across independently emitted libraries, without repeated deep
capture/validation and without trusting opaque tags or exported metadata.

Build a checked interface bridge from actual source type/predicate closures,
parameter demand, dependencies, target carriers and representation choices.
Exact matching source closures can be reused; differently implemented predicates
need ordinary equality evidence. Names, hashes and observations never establish
ordering/uniqueness or compatible storage. Refined/abstract collection interfaces
provide concrete consumers and ordinary source predicates.

A generated runtime bundle can own a private fact domain: immutable snapshots
are captured and validated once, then borrowed only by its statically registered
checked consumers. Handles require private domain membership and the correct
captured policy/source scope; opacity alone grants nothing. No public lookup may
expose mutable backing objects or accept caller-provided validators. Foreign,
forged, stale or incompatible handles reject/fall back. Exclude owned Buffer/Map
descendants. Outputs remain detached. Preserve original ordinary public calls.

A source/model/context change needs fresh capture/primal execution. Pure immutable
interfaces can be the initial supported domain; dependent state facts require
explicit checked dependency/epoch invalidation, otherwise retain ordinary checks.
Test separate library/importer modules, forged metadata/handles, throwing getter
retry, fresh host mutation, changed predicates, aliases and exact IEEE values.
Measure complete two-/three-library pipelines, not isolated predicate calls.

The next concrete bridge can preserve independently emitted ES modules rather
than combining their source. Bind both actual endpoint types and complete
reachable predicate/validator/helper/type closures. Exact matching closures are
the first supported domain; different predicates require ordinary evidence or
decline. The witness contains actual checked source bindings, not a producer hash.

Each source codec needs a private captured policy object in addition to its
existing schema identity. A read-only `isGuaranteed(handle)` may disclose only
whether that exact codec's private handle has established its source invariants;
it must never expose the backing value or construct a guarantee from opacity.
The checked target adapter statically imports the actual emitted source module.
It obtains a detached value through the ordinary source codec, captures it under
the ordinary target codec, and carries an established guarantee only when the
checked closure witness admits it. No caller supplies modules or validators.

A per-link WeakMap may reuse that target capture for the same immutable source
handle under one fixed private capture policy. It retains values, not thrown
errors, and grants no unique storage to target parameters. Unguaranteed captures
retain ordinary target preconditions; extra dynamic requires clauses always run.
Static imports and private codec-policy membership reject foreign/forged handles.
Different models/modules need new handles. Stateful/owned interfaces remain an
explicit unsupported boundary. Existing ordinary calls and detached materializers
remain available. A third linked module must import the same actual second module
instance used by the pipeline, avoiding an accidental fresh private handle domain.

This approach deliberately pays initial owned materialization plus recapture,
then can remove repeated conversion and predicate scans over repeated library
calls. Price both initial copies, retained memory, warm reuse and one-shot losses.
Instrument actual predicate invocation bodies to check removed validation work;
module/factory construction is not validation execution.

## Maintained shared graphs

Independent closed scalar folds do not implement the required graph. Reuse the
existing source view decomposition, general delta laws, representation admission
and compiled cell hooks. Do not restore the removed generic representation
interpreter or grant correctness from a graph/operator label.

Implement typed shared filter/map/group/join nodes with source-bound definitions
and ordinary replayed factorisation/update proofs. A source mutation computes a
shared projection once, then propagates old/new deltas in topological order.
Join indexes must retain row identity and duplicate join keys. Both-input edits
must include the cross term exactly once: update one side against the current
other side, then the other against the already updated first side.

Group identity/absence semantics must be explicit. For zero-suppressed group
outputs, downstream transformations need the appropriate identity/annihilation
proofs. Do not silently equate an absent group with a present zero-valued group
where key membership or counts are observed. Ordered list results and
noncommutative aggregates need their own valid representation or baseline.

Per-action journaling must restore indexes and all downstream views on failure
and host rollback; retain source returns/errors/versions/events and intermediate
query observations. Portable restore/migration rebuilds auxiliary nodes from
validated logical source rows. Unsupported totality, keys, codecs or proof
obligations decline. Keep mathematical admission separate from emitted controller
conformance and measured lifecycle profitability.

Required histories include shared consumers, map/filter predicate transitions,
group-key changes, both-input join changes, duplicates, deletion/empty outputs,
rollback, restore, migration, high churn and short lifetimes. Compare complete
outputs and exact logical snapshots against recomputation on generated backends.

## Execution costing integration

The new profile reuses representation_selection.rank; it is currently an opt-in
policy/data layer. Runtime must export schedules bound to checked emitted plans
and acquire complete phases with actual conversions, packing, transfers,
residency, dispatch, materialisation and release. Shared physical allocations are
counted once. Unknown costs or buffer sizes are not zero. Migration binds both
lifetimes and the checked bridge. RSS and typed transport-buffer budgets differ.

Parallel execution needs complete measured regions containing actual overlap;
summing isolated kernels is not a critical-path model. Acquire setup, checking,
compilation, migration, teardown and held-out histories separately as appropriate
to the declared workload. Freeze measurement inputs and replay the final selected
plan through the existing checker. No runtime profitability probes.
