# Ownership and buffers

Read this when you change Buffer or Map ownership, ranges, final-use facts or callback loans. The rules in the root `AGENTS.md` still apply.

Scoped native/JavaScript buffers share disjoint logical ranges. Preserve affine
source admission, range-bounded writes, ordered compaction and detachment before
partial-range growth. Adjacent rejoining may reuse the allocation; a remaining
range may require materialisation. Opaque native handles share invocation-local
storage; typed owners retain direct vectors until partitioned. Runtime must embed
ink-native-support ownership primitives, never the independent reference evaluator.
Keep partition algorithms in knowledge and measure whole-workload profitability
separately from clone/allocation mechanism checks.

Bulk `Buffer.fill_range` and `copy_within` bind executable-core V9. Keep fixed
clipped/snapshot meanings and independent reference execution in core. Preserve
affine admission, left-to-right argument evaluation and scoped partition bounds;
range arithmetic must not wrap. The kernel's recursive list meanings are fixed
semantics, not optimisation recognisers. Zero/empty work elimination and length
invariants remain ordinary database laws. Voxel/codec/ECS algorithms stay in
knowledge libraries. New range operations have CPU execution/GPU-host fallback;
real eligible numeric dispatch does not imply device range support. See
`docs/bulk-buffer-workloads.md` and the mandatory generic_libraries coverage.

General final-use facts live in core/src/last_use.rs and refer only to the borrowed
expression tree. Preserve fresh lexical identities, evaluation order, conservative
branch handling and sharing of repeated callback captures. Rust literal emission
may move final-use values; no domain matcher or equality rule follows from these
facts. Keep real upstream benchmarks and lifecycle/output-size controls in
bench/competitive-workloads; measured voxel/codec algorithms remain knowledge
libraries. Formats and performance observations never grant rewrite authority.

Direct fixed collection/variant callbacks release capture loans when the
synchronous method returns. Preserve receiver/argument aliases and repeated
capture sharing during the call, earlier unknown closure loans, lexical identity
and variant fold's separate at-most-once branch facts. Backend borrow/ownership
checks still govern moves. See docs/synchronous-callback-lifetimes.md.
