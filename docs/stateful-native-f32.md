# Native F32 helpers in stateful JavaScript modules

Eligible stateful modules now execute pure helpers with rounded JavaScript
Numbers, NaN included and without its payload. Actions, keeps, stored rows, events and
portable snapshots retain their existing integer bit carriers. Typed private
bridges convert arguments before entering a helper and encode its result before
returning to the action. Calls between pure helpers stay in the native lane.

This is literal lowering support. Every source operation retains its binary32
rounding, operand order and grouping. The change supplies no arithmetic equality,
range assumption, derivative rewrite or profitability authority.

The bridge handles scalar F32, immutable records, lists, vectors, options and
results, including checked record elisions and result spines. Unchanged types,
including binary64, keep their existing carriers. It constructs fresh private
float-containing containers; public results remain detached. It never mutates
or transfers ownership of a caller's or state's container.

The emitter skips private wrappers when neither the arguments nor the
result contain F32. Within one module it reuses the result of a complete
search that found no F32 in a named type. Finding an F32 can end a search
early, so that search never establishes that other records in a cycle
are free of F32.

Unsupported float-containing owned handles and recursive float shapes keep the
existing module bit lane. Modules with a refined record that contains F32,
including through nested containers, use that same exact lane even for pure
functions. Distinct stored NaNs can be keys under a checked uniqueness
invariant. Converting them to Numbers after validation could merge those keys.
Compiled value materialization, wire encoding and reduction preserve those
words. Ordinary JavaScript Number results retain their canonical NaN behavior.

In modules with actions or keeps, helpers that expose an F32 word as an
integer also keep the bit lane. Otherwise a changed word can become a different state key or
integer result. A direct `f32_bits(f32_from_f64(x))` can still use a native
helper because narrowing already canonicalizes NaNs on both lanes.

Checked selections and plans also retain exact F32 words when either the
source or the replacement exposes a word. A checked equivalence may move
a sign change across a reinterpretation. Canonicalizing the NaN in the
middle would then change an observable integer. The same rule applies
when a replacement removes the original observation entirely.

Bridge generation is bounded by 4,096 schema helpers
and 262,144 source bytes; exhaustion also retains that lane. No source admission
or semantic limit is increased. These capability checks do not select an
algorithm or certify a speedup.

Stateful-module pure entries keep their previous eager typed input capture,
including accessor order. Their float descendants are normalized on ingress,
as are compiled-value captures and private state bridges. Helper emission may
therefore reuse those normalized carriers without repeating normalization at
every field read, and a loop over captured lists needs one copy with no carrier
guard. This is not a finite-Number fact: a value may still be NaN.
Pure-only modules retain their separate borrowed-input, lazy typed-read ABI.

State result conversion and typed bound F32 input conversion explicitly use the
state bit representation, independently of the helper representation. Portable
program/schema identities and checkpoint bytes do not change. The manifest's
`f32_storage` still describes stored state; `f32_computation` describes pure helper
execution. Snapshot compatibility is checked against the independent reference,
including negative zero, events and failed transactions. State that only copies a
NaN keeps its bits; a value that passes through a pure helper reads back canonical.

The JavaScript `state_float` suite compares three complete 204-step histories
using ordinary, prepared and bound calls. It also covers host rollback, worker
execution, detached outputs, normalization of host doubles, NaN capture,
and the recursive-shape fallback. Distribution `javascript_package` includes
these tests. The existing bit-island suite explicitly retains an owned-float
fallback fixture so both representations continue to be exercised.

The [public lifecycle proof](../bench/functionality/state-native-f32/README.md)
retains generic reference/native/Wasm histories, exact snapshots, actual browser
workers and an eligible hardware GPU dispatch. It establishes conformance;
application-specific performance evidence has its own workload and source-access
boundary. Complete-call measurements must include capture, validation, arithmetic,
result ownership and any transaction/event work the application actually uses.
