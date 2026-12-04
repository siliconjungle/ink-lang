# Checked composed word graphs

The optional knowledge producer proposes a private graph of eager word folds
shared across multiple source tables and parameterless query consumers. It uses
ordinary core definitions, universal induction, representation relations and
migration proofs. The example in `examples/composed-word-graph.ink` has four
filtered group totals, two source roots and four consumers, including a weighted
equijoin summary. Existing wrapping-u64 algebra and checked proof objects justify
its transformations; no source primitive, type or numeric rule was added.

```sh
PYTHONPATH=knowledge INK_COMPILER=target/debug/ink \
  python3 -m producers.composed_graphs examples/composed-word-graph.ink \
  --compiler target/debug/ink --query stats -o build/composed-graph
```

The wrapper writes compact requests, checks both complete representations and
retains the proposed migration. The generic checker remains the acceptance
boundary. Singleton-contribution similarity only proposes shared nodes; every
alias still needs its own universal fold proof. The conformance test checks
migration and rejects a rehashed false preservation proof. A nonlinear fold with
the same singleton behavior also cannot enter the graph through similarity.

Strict record construction and eager word operators can compose maintained
leaves. Branches, short-circuit operands, dynamic captures and unsupported leaf
carriers retain ordinary execution. The proposal is bounded to eight source
roots, 64 leaves, 4,096 traversal visits, two megabytes of normalized source,
256 KiB singleton signatures and 128 alias proofs. Two-root word-fold updates can also carry dynamic group keys; per-key indexes,
materialized join outputs and arbitrary relational graphs require separate support.
Existing core/emitter bounds are unchanged. The optional generic CLI serializes
this mode compactly; other modes retain their existing output format.

The physical state carries private scalar graph nodes plus the ordinary logical
roots. Each committed action updates nodes from the same before-image; actions
still run their original primal work, including intermediate queries and failures.
Rollback restores the previous graph/state and explicit portable restore rebuilds
it. Original public interfaces, ordered events and portable snapshots remain
logical source values. The graph test checks 210 complete observations and exact
snapshots on native, JavaScript and Wasm, both-input changes, duplicates, group
changes, failure, rollback, acknowledgement and cross-representation restore.
Those checks do not prove emitted JavaScript, Wasm or target machine code.

This producer is opt-in and does not choose itself at runtime. The existing
planner can rank exact compiled candidates from complete compatible lifetimes.
The distribution's `bench/four-expansions/GRAPH-RESULTS.md` reports ordinary
execution winning all explicit-keep cells and the graph helping selected inline
query-heavy cells on fresh held-out traces. Source checking/build costs are
excluded from that explicitly prepared/resumed boundary. This implementation
still rescans changed roots for its product delta; it is not a per-key delta index
or a blanket improvement over Ink's existing keep support.


The same optional producer now also proves two-root arbitrary-pair word-fold
updates for dynamic join keys. `examples/two-root-word-join.ink` and the 720-history
conformance exercise asymmetric pair terms, zero rows, duplicate groups and both
input edits. This generic representation still scans and loses to ordinary native
execution in the measured controls. The separate source-bound private row index
capability is described in [maintained-relational-indexes.md](maintained-relational-indexes.md);
its performance evidence is scoped separately.
