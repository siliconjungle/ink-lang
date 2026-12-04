# Source-bound private row indexes

Ink can now propose a maintained join without changing the authored source's
meaning or public state. The optional `ink-maintained-relations-v1` package binds
actual checked keep/query effects, immutable scalar projections, filter and group
callbacks, an arbitrary pair contribution, and a word result. Different consumers
can reference the same projection/index nodes. Dynamic 64-bit group keys and
many-to-many multiplicity are supported; this is more general than keeping a
small fixed set of scalar group sums.

The knowledge producer supplies candidates and ordinary proofs. Core independently
re-derives source endpoints, requires literal canonical fold meanings, checks the
actual source-to-fold correspondence and all six insert/remove/replace equations
for the two input roots. Proofs quantify over arbitrary row lists, including
duplicate keys. Callback names, source field names, IDs and measurements grant no
facts. No executable source type, primitive, arithmetic rule or proof axiom changes.

```sh
PYTHONPATH=knowledge python3 -m producers.maintained_relations \
  examples/two-root-word-join.ink \
  --compiler target/debug/ink -o build/indexed-join

target/debug/ink emit-plan examples/two-root-word-join.ink \
  build/indexed-join/plan.json --target javascript -o build/indexed-join.mjs

target/debug/ink emit-plan examples/two-root-word-join.ink \
  build/indexed-join/plan.json --target rust-wasm -o build/indexed-join-native
```

Without a specification, a bounded knowledge scan proposes scalar field policies
and derives a pair expression from the actual symbolic source. The scan visits at
most eight endpoints and 32 policy combinations, with at most two complete proof
attempts. Singleton filtering only avoids wasted authoring work: it supplies no
semantic fact. The registered `private-row-index` recipe offers the resulting
package to ordinary planning, which still checks source correspondence, target
capability and complete compatible cost evidence. Missing evidence retains the
baseline. A nonlinear outer fold with identical singleton behavior must reject.

An optional JSON specification, such as
`examples/two-root-word-join.relations.json`, proposes active/group field positions
and a literal pair expression. It does not authenticate their correspondence: changing
one to describe a different source query must fail the ordinary proof checks.
The producer currently captures flat scalar source records with an identity
projection. The checked interface also permits computed flat word/Boolean record
projections, subject to the literal emitter's bounds and capabilities.

The literal Rust and JavaScript controllers capture private immutable projections,
index included rows by group and source cell identity, and retain every included
row even when its value or bucket sum is zero. Each concrete source write removes
the old row's pairs and adds the new row's pairs from the opposite matching
bucket. Right writes preserve left/right argument order. Sequential writes to
both roots include the cross term once. All ordinary primal action work, guards,
intermediate queries and committed events continue to execute.

Indexes are built on the first read, then updated while present. No query demand
means no index construction or updates. Construction publishes only after success;
failed construction retries. Action failure and host rollback restore exact cached
before-images without recomputing contributions. Explicit restore clears private
indexes; the next read builds from validated logical rows. Portable snapshots
contain the original source state and event history. Public composites still
cross the ordinary owned/detached boundaries; private projected values do not grant
unique ownership to pure parameters.

Initial support is deliberately bounded: two distinct U64-keyed source roots per
join, flat scalar source rows, flat immutable U64/Bool projection records, U64
aggregate results, at most sixteen projection nodes and eight observations. Source analysis also
limits the module to sixteen state roots and 128 keep/action endpoints, charging
keep expressions against the same 8,192-node source work budget as helpers.
These checks run before synthetic endpoint expansion.
Owned/recursive/floating row shapes, source contracts/learning/tasks/protocols,
self joins, ordered materialized join outputs, and composition with other physical
plan choices are unsupported. JavaScript currently supports keep observations;
Rust/Rust-Wasm also support parameterless query observations. GPU selections reject
explicitly. Ordinary execution remains the unselected baseline. Existing proof,
source, traversal and packet limits remain in force.

`relational_graphs` compares complete reference, ordinary native, indexed native,
JavaScript and Wasm histories. It independently checks Cartesian multiplicity and
wrapping arithmetic, shared projections, zero rows, high keys, changing filters,
asymmetric pair terms, both-input edits, first construction inside failed actions,
host rollback, acknowledgement, restore, bound/prepared calls and detached outputs.
Forged correspondences, update proofs, helper meanings and unsupported carriers
reject. These tests and mathematical proofs do not prove emitted code or machine
code correct; literal controllers, codecs and target toolchains remain trusted.

Profitability stays separate. The existing offline schedule selector consumes
compatible full-process measurements with a conservative guard; there are no live
profitability probes. See `bench/four-expansions/INDEXED-JOIN-RESULTS.md` for ordinary
keep controls, no-query churn, restore, memory, binary size, construction/build
costs and held-out results. The generic scan-based join lost and remains rejected
for performance; the indexed candidate is opt-in and earns no blanket default.
