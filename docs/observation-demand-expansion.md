# Ink expansion audit and measured adoption

This work follows the seven directions discussed on 4 December 2026. Existing
capabilities must be inspected before adding alternatives, and only demonstrated
improvements should be adopted. This is an active investigation, not completion
of the broader implementation programmes.

## Scope and baseline

Published distribution baseline: `f31ddfef783e89e132033f99ade0972cb35ae027`.
JavaScript lowering baseline: `660be2b93f88b12b2d62b11e4b8ed3e62c904093`.
The graphics checkout contains unrelated unpublished changes and is not the
implementation workspace. Existing workers and protected inputs remain intact.

| Direction | Existing mechanism established by inspection | Expansion to investigate |
| --- | --- | --- |
| Requested information | Flat lexical field demand, source observers, traversal elimination, prepared helpers | Nested field demand through helpers and list composition, with conversion-boundary semantics preserved |
| Reusable mathematics | General/structure laws, source invariants, contract proofs and facts | Additional reusable consumers and cross-module fact transport, rather than duplicating existing algebra |
| Incremental execution | Maintained folds, source-bound representations and both-input join delta mathematics | Executable composed maintenance and full-history lifecycle evidence |
| Joint physical planning | Recursive compiled plans, checked layouts, routes, resource release and offline lifecycle selection | Broader physical capabilities and complete boundary/lifetime costing |
| Acceptable results | Loose specifications and explicit absolute/relative/ULP contracts | Additional relations and proven guarded decisions; never relax existing exact source implicitly |
| Compact explanations | Adaptive codecs, packed layouts, frozen specialisation and bounded u32 synthesis | Procedural immutable-data candidates and complete-artifact objectives |
| Reusable compilation experience | Near misses, learned frontier advice and newly published checked bridge discovery/reuse | Inspect the new bridge work before adding any new learning mechanism |

The knowledge pin `334ad8c7f579d2f62e2f6b13126ab618cb78e406` already includes
checked induction-bridge discovery and reuse. The planner's current main also
contains a separate reproducible learning benchmark. Those mechanisms are not
missing and must not be reimplemented under new names.

## Nested input demand experiment

The existing `input_demand::fields` API remains unchanged. A separate bounded
`paths` analysis tracks selected record subtrees through lexical aliases, pure
helpers and list transformations. Unknown consumers and escaping values retain
complete subtrees; recursion, unsupported paths and analysis exhaustion fall
back to complete conversion. It grants no source rewrite or proof authority.

The JavaScript consumer must preserve original eager-capture lanes, complete
public metadata, precondition validation, exact numerical carriers, source reads,
result ownership and invocation-local alias behaviour. Removing conversion work
does not permit changing the multiplicity of reads of observed getters.

Required evidence before adoption:

- Core positive and adversarial tests, existing flat-demand compatibility and
  bounded-analysis fallback.
- Baseline/candidate exact output, raw float, accessor, alias, failure,
  precondition, state and detached-result controls.
- Paired fresh-process measurements of complete public calls, with flat and
  whole-value controls and separately reported setup/artifact costs.
- Broader affected regression suites and current package integration checks.
- Published source and reproduction material, updated exact pins, coherent
  standalone core receipt and fully completed green integration CI.

## Measured implementation

The first adopted candidate adds bounded, source-bound nested demand in core and
consumes it at borrowed JavaScript ingress. It follows record paths through pure
helpers and list composition, preserving complete subtrees for escapes, unknown
consumers and bounded-analysis failure. Existing flat demand remains compatible.
Native-F32 structures that need no conversion bypass the added analysis.

The final acquisition used five independent alternating process pairs and seven
rounds per variant, across 99 cells. All 6,930 raw rounds and paired medians are
verified. At width 32, complete trusted calls improved by 2.619× for direct
observations, 2.828× for 2,048-row scans, 2.747× for projected scans, and 5.268×
for an inner list. These are designed shared-machine fixtures, not application or
universal performance claims. Binary codec costs mostly remain near baseline;
small controls vary and retain adverse individual observations. Plain emitted
JavaScript is smaller in the wide case, but gzip/Brotli sizes slightly increase.
See the [complete benchmark and reproduction sources](https://github.com/siliconjungle/ink-lowering-js/tree/ad36a12d88f2930611d1cc24b0136bbaafc974fa/bench/nested-input-demand).

Core and JavaScript regression suites, exact getters/alias snapshots, raw IEEE
bits, preconditions, fresh inputs, logical metadata and output detachment are
covered. A distribution fixture compares complete nested histories against the
reference evaluator on native Rust, JavaScript and Rust-Wasm. Its separate F32
kernel requires device dispatch in GPU CI; binary64 host fallback is not GPU
execution coverage. Final integration status is recorded separately from the
microbenchmark.

## Most useful expansions next

1. **Compose incremental computations.** Existing maintained folds and delta
   mathematics are substantial. The next milestone is an executable chain of
   maintained filters, projections, groups and joins, with updates propagated
   through shared intermediate results. Measure setup, mixed edits/queries,
   migration, rollback, memory and final state against full recomputation. Small
   or high-churn workloads must retain recomputation when lifecycle evidence
   does not justify maintenance.
2. **Carry facts to their consumers.** Transport checked source invariants,
   ordering, uniqueness and demanded output paths across module boundaries, so
   separate libraries can benefit without exposing their internals. Each fact
   must keep its source, scope and invalidation conditions. Start with one
   library-to-library pipeline and demonstrate a removed traversal or conversion
   with exact complete outputs; do not add a parallel algebra authority.
3. **Plan complete execution boundaries.** Extend existing recursive physical
   planning to compare packing, transfer, representation residency, lifetime,
   dispatch, setup and output materialization together. A faster kernel can lose
   after those costs. Use repeatable workload histories and measured compatible
   evidence; runtime should execute an admitted decision rather than probe live
   calls for profitability.
4. **Search for compact generators.** Reuse checked synthesis and codecs to
   propose procedural immutable-data generators or shared constants. Score the
   complete deployable artifact, including generator, decoder, metadata and
   runtime support. Require exact regeneration unless an authored approximation
   contract explicitly admits error, and report decode/startup cost beside size.
5. **Grow contract consumers and learned reuse.** Richer acceptable-result
   relations can unlock approximate implementations; reusable checked bridge
   discovery is already present. Add a relation only with a concrete consumer
   and admitted checking rules, and assess learning on held-out program families
   with verification/search cost included. A remembered candidate or learned
   ranking never becomes a correctness proof.

These are development priorities, not claims that these broad programmes are
finished or absent today. The implemented change adds no executable primitive,
new algebraic authority, approximation or automatic runtime selection rule.

 Only required validation
builds run while free disk space is below the user's 100 GB reserve. Generated
outputs are retained while active and retired after reproduction material is
published; complete proof stores and historical reports are not copied.
