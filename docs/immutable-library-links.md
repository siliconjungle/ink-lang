# Checked immutable value links between separate JavaScript libraries

This development path keeps modules independently emitted while carrying exact
source value invariants across their compiled boundaries. Whole-source linking
already reuses many such facts; it remains an important execution control.
No automatic packaging or performance choice is introduced.

`core::value_interfaces::check` compares actual endpoint types, predicates,
reachable helper bodies/preconditions and nominal declarations. It preserves
lexical binders, including a value binder shadowing a global enum. Unrelated
definitions stay outside the predicate closure. The checked witness binds the
complete actual source/target modules and carries their separate lexical demand
summaries. Different predicates, changed helpers, unsupported ownership or
exhausted bounds decline; hashes, schema names and exported metadata cannot
construct a witness. The initial correspondence is exact; it does not silently
identify differently authored but mathematically equivalent predicates.

Each emitted codec owns a private policy key for its actual source type. Reader
variants of that type share the key; a wire schema hash is not that key. Its
`isGuaranteed(handle)` discloses only whether a genuine private captured value
has established the source invariant. Successful source outputs establish their
declared type. Input guarantees require the actual checked predicates as required
guard conjuncts; raw validator/guard labels alone establish nothing. Extra dynamic
requires clauses keep ordinary execution. Failed checks retry.

The checked adapter statically imports the actual emitted source module. A sealed
library emission keeps source and generated body together; assembly checks actual
contents when deduplicating filenames. It never accepts caller modules or
validators. Initial transfer uses ordinary detached source materialization and
ordinary target capture under fixed default ABI limits. Only a checked matching
policy plus a genuine established source handle carries the guarantee. Raw
captures retain target validation. Functions continue executing on every call;
results and thrown errors are not memoized.

A dataless private-capture key allows aliases of one immutable private value to
reuse conversion across fresh result handles. The key supplies no validity fact.
Each syntactic link retains its own WeakMap of converted inputs, capped at 256
cumulative admissions and 4 MiB of ABI charged bytes per lifetime. These are
logical capture charges, not process heap/RSS bounds. Exhaustion uses fresh
capture. `clear()` drops auxiliary references and resets that lifetime's budget;
client-owned handles remain valid. `stats()` returns detached counters. Source
values stay private, outputs materialize as detached owned values, and pure
parameters acquire no extra uniqueness.

Links currently require stateless, non-learning modules and immutable public
endpoint shapes. Buffer/Map descendants and state/model-dependent fact lifetimes
remain unsupported. A changed module/model needs fresh admitted modules and
captures; opacity never authenticates a prepared graph or its context. Native,
Wasm and device links are separate future consumers of the general check.

## Explicit bundle

```json
{"schema":1,"libraries":[
  {"name":"a","source":"a.ink"},
  {"name":"b","source":"b.ink"}
],"links":[
  {"name":"from_a","source":"a",
   "source_endpoint":{"function":"produce","parameter":null},
   "target":"b","target_function":"consume","target_parameter":0}
]}
```

```sh
ink build-libraries libraries.json -o build/libraries
```

Source paths resolve relative to the packet. `entry.mjs` exports the named module
namespaces through `libraries`. The target adds `linkedValues.from_a`:

```js
const result = libraries.b.linkedValues.from_a.call(sourceHandle, otherHandles);
const owned = libraries.b.compiledValues.consume.result.materialize(result);
```

Remaining arguments are ordinary target-module compiled handles, read once in
target parameter order. `import(sourceHandle)` returns a target handle for its
existing compiled/prepared APIs. Original ordinary calls remain available.

Packets bound 32 named libraries, 64 links and 16 MiB of checked source. Assembly
bounds 32 unique artifacts, 64 immutable instances, dependency depth 16 and 8 MB
of module JavaScript. Every module and metadata sidecar, the entry and manifest
belong in deployment costs. Cycles and unsupported targets reject explicitly.

Current conformance counts actual guard invocation bodies across three modules,
tests private alias reuse, failure retry, dynamic requires, getter order, budget
fallback, clearing, forged/foreign handles and shared source imports. Float
transport compares exact reference bits, NaN payload copies, signed zero, F32
rounding order and u32 overflow. This is implementation testing, not a proof of
generated JavaScript or machine code. Complete library sessions and complete
cold/prepared CPU lifecycles now have retained acquisitions, including whole-source
and held-out controls. See [the sessions](../bench/four-expansions/VALUE-LINK-RESULTS.md)
and [offline choices](../bench/four-expansions/EXECUTION-RESULTS.md). Coherent
independent package publication and complete CI remain pending; the four-expansion
goal stays open.
