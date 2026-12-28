# Ink

**A programming language whose optimisation knowledge can grow independently of its compiler.**

Write typed programs that describe computation, state and permitted changes. An
external knowledge store supplies alternative implementations and mathematical
proofs. A planner discovers and combines them; a semantic core checks that
each accepted change preserves the actual program's meaning.

The ambition is to make better algorithms, storage layouts and execution plans
reusable across programs. Adding a proved law can improve existing code when rebuilt, without
editing its source or adding a dedicated compiler pass. This already works for
supported transformations; broader coverage and consistently competitive
execution remain active engineering work.

Ink is a working prototype with native, JavaScript, WebAssembly and eligible GPU
execution. The [implementation status](STATUS.md) separates available features,
proof coverage and work being integrated. The [full language design](docs/language-specification-draft.md)
also contains proposed features.

[Practical guide](https://siliconjungle.github.io/ink-spec-site/) ·
[Language reference](https://siliconjungle.github.io/ink-spec-site/reference.html) ·
[Design and ambitions](docs/vision.md) · [Benchmark evidence](BENCHMARKS.md)

[Write and test Ink](docs/writing-ink.md) ·
[Standard library](docs/standard-library.md) ·
[Documentation index](docs/README.md) ·
[Current development and remaining work](docs/current-development.md)

Build a [typed application](docs/applications.md) with checked graphics and a
generic desktop or browser host. The [platform checks](docs/application-targets.md)
describe the exercised hardware and the remaining deployment work. For downloaded
code, use the [restricted package host](docs/sandbox.md).

## Try a local package

With [Ink installed](docs/installation.md), create an example in a new
directory. No account, registry or optimisation database is required.

~~~sh
ink new demo.palette
cd demo.palette
ink test .
ink run lib.ink shade arguments.json
ink guide match
ink reference weighted_v1
~~~

The three tests cover a seeded draw, a single positive weight and an empty
palette. The first call returns `0`. The generated README walks through
packaging, host review and isolated replay.

The `ink` command runs on its own large stack, so tests, checks and builds can
nest and recurse far deeper than an ordinary thread allows. `--deep-tests` is
still accepted and changes nothing. A program that embeds the compiler gets the
smaller bounds that fit an ordinary thread; `ink_core::nesting::with_compiler_stack`
gives it the large ones.

## Philosophy

**Keep program meaning stable; let implementation knowledge accumulate.**

Describe the required computation and permitted changes. Make better ways to
execute them reusable. Proofs establish which alternatives preserve meaning;
measurements guide which are worthwhile. Keep the semantic core focused on
meaning and checking, while the store grows its repertoire of implementations.
Judge progress by less work and better complete execution on real workloads.

The core can grow when a general mechanism unlocks many independently authored
implementation families and their combinations. The objective is for reusable
knowledge and useful possibilities to grow much faster than the core machinery.

## How it works

```mermaid
flowchart LR
    S[Typed program] --> C[Semantic core]
    K[Knowledge: definitions, alternatives, proofs] --> P[Planner: discover and compose]
    C --> P
    P --> V[Core: check equivalence and conditions]
    V --> L[Target lowering]
    L --> R[Runtime: execute]
    O[Separate performance observations] --> P
```

Three questions stay separate:

1. **Is the alternative equivalent?** The core checks its evidence against fixed
   semantics and the exact program.
2. **Does it apply here?** Required conditions must be established at the actual
   application site. A typical input or a past observation cannot prove them.
3. **Is it worth choosing?** Cost estimates and comparable measurements guide
   selection. A correct transformation can still run more slowly.

[Checked approximation contracts](docs/approximation-contracts.md) explicitly
permit integer absolute/rational-relative error or finite-f32 ULP error. Ordinary
equality remains exact. The database supplies reusable error-budget proofs and
finite-probability laws, independently checked in the supported Lean model.

For example, a collection law can replace successive maps with one composed
map. Other laws remove an unobserved traversal, preserve ordered reductions or
eliminate sorting before an order-insensitive observation. The database supplies
the law; the compiler checks its application. Supported stateful candidates can
also define physical layouts, cached queries and migrations, with preservation
obligations for every source action.

[Source-derived point dependencies](docs/key-sensitive-access.md) follow aliases,
helpers and input guards without new syntax. The planner uses them to discover
proved point-cache maintenance candidates, retaining conservative refresh paths
for unsupported accesses and the existing measured profitability gate.

The knowledge store contains immutable, content-addressed JSON files and pinned
snapshots, with a rebuildable SQLite discovery index. Its role goes beyond storing
proof files: it makes typed laws, conditions, dependencies and implementations
discoverable by the optimiser. Storage grants no mathematical authority.
Selections carry the needed evidence and can be rechecked offline without a live
database. See [semantic selection](docs/semantic-optimisation.md),
[stateful representations](docs/database-representations.md) and
[the data contract](docs/repository-architecture.md).

## What runs today

| Area | Implemented scope |
| --- | --- |
| Pure computation | Wrapping words, signed arithmetic, binary32, vectors, records, collections, bounded loops, owned local buffers/maps and [checked recursion/ordered parallel work](docs/parallel-execution.md) |
| Application state | Typed tables, queries, atomic changes, rollback, ordered events, maintained results and portable snapshots |
| Targets | Native Rust, JavaScript ES modules, Rust WebAssembly and eligible WGSL through WebGPU/wgpu |
| Rendering | [Ink-authored render frames](docs/render-frames.md) on wgpu and WebGPU, with checked WGSL bindings and GPU-resident indirect draws |
| Checked optimisation | Composable expression rewrites, eligible pure action regions and complete action replacements in a documented subset |
| Physical representations | Database-defined layouts, cached-query implementations and checked transaction-boundary migrations; source/action preservation proofs and standalone CPU/Wasm execution, with target-specific physical capabilities |
| Incremental work and selection | Fixed-key query delta maintenance with refresh fallback; external selection that charges checking, setup, calls, memory and migration |
| Deployment | Explicit modules, a small standard library, relocatable installation, diagnostics and durable host adapters |

Native Rust hosts can call generated `State` methods directly. Rust projects
built from Ink source expose nominal types under `compiled_state::ink_types`.
For example, the Ink type `game.physics.Body` is available as
`ink_types::m_game::m_physics::l_Body` when declared in module `game.physics`.
The same path is available in planned Rust builds from source. Build from source
when these names are needed, since a linked core image only stores linked names.

Execution support is broader than proof-based replacement support. Source/action
correspondence and physical capabilities each have explicit admitted domains;
unsupported operators and layouts fail closed. GPU execution
covers eligible pure work; transactions run on the host. [Parallel work, owned partitions, GPU scratch storage and checked recursion](docs/parallel-execution.md)
now run under explicit target limits. The optional independent Lean verdict checks
a limited Boolean equality calculus; it does not verify the complete compiler.

The [target parity contract](docs/lowering-parity.md) records exact coverage and
limits. Native and Wasm builds use typed Rust, including CPU fallbacks in GPU bundles. JavaScript scalar
keeps retain results until a checked source dependency changes; composite keeps
retain their existing ownership path. F32 arithmetic uses canonical NaNs and source-order binary32
operations; the packed GPU emitter implements these through integer lanes.

Recent integration adds [215 owned Buffer/Map laws](docs/owned-optimisation.md),
List state/action correspondence and [point-query delta candidates](docs/point-query-delta.md).
The [measured lifecycle profile](reports/incremental-maintenance-selection/README.md)
selects the simpler direct layout on its small fixture; the proved delta candidate
remains available without becoming the default.

## Get started

[Development tools](docs/development-tools.md) include editor integration,
searchable examples, incremental reload, tests, source maps and a
[reference debugger](docs/development-tools.md#reference-debugger) for stepping
through a private preview of an expression or transaction.

[Offline packages](docs/packages.md) provide versioned dependencies, explicit exports,
checked public interfaces and portable source archives.
[Signed catalogs](docs/package-registry.md) support publisher verification,
mirroring and revocation on storage you choose. [Signed data packs](docs/data-packs.md)
let the host accept typed records and links with no guest execution.
Use `ink module-limits`
for the source and executable limits of this build. See [sandboxing](docs/sandbox.md)
for metered execution, the [worker SDK](docs/web-sandbox.md) for browsers
and Node, the [supervised worker](docs/desktop-sandbox.md) for desktop
processes and [portable data](docs/portable-data.md) for schema upgrades.
[Signed transfers](docs/portable-data.md#transfer-signed-records) let the
destination install selected records directly or use separately authorized
Ink functions to migrate them before accepting the save. In the
[offline transfer example](examples/transfers/README.md), select linked
records, compare schema versions and revoke a publisher during review.
[Package composition](docs/composition.md) checks the types and grants for
an entire plan, keeps each package in its own sandbox and commits the
proposed state and events together. Try [two authors, one save](examples/composition/README.md)
to publish two signed extensions, run them with `--isolated`, then revoke
one author and check the saved result.
[Generation](docs/generation.md#generate-a-region-from-the-command-line)
runs signed algorithms over bounded regions. Use `ink sandbox generate`
to combine authored inputs, named streams and constraint search, then
resume a checkpoint in a browser worker or on another machine.
[Rust hosts](docs/generation.md#reuse-a-region-from-rust) can keep restricted
workers alive between edits and review the proposed changes before saving.
The [offline Mosaic example](examples/regions/mosaic/README.md) lets you
edit two Ink generators, switch the scoring algorithm, inspect the affected
cells and export a project that the CLI can rebuild. The [upgrade
example](docs/generation.md#upgrade-a-generator) keeps the authored inputs
and compares both releases against the same 625 cases.

For the compiler and sandbox alone, the [small source checkout](docs/installation.md#build-without-the-proof-store)
skips the proof store, proof archives and historical benchmarks.
Use the full checkout below for authoring and repository-wide tests.

```sh
git clone --recurse-submodules https://github.com/siliconjungle/ink-lang.git
cd ink-lang
cargo build --release --locked
printf '[[1, 2, 3], 2]\n' > arguments.json
target/release/ink run examples/hello.ink total arguments.json
# 12
```

The example is ordinary Ink source:

```ink
fn total(xs: List<u64>, scale: u64) -> u64 {
    return sum(xs.map(fn(x) => x * scale));
}
```

[Typed ordered queries](docs/query-expressions.md) compose `from`, `where`,
duplicate-preserving `join`, correlated generators and short-circuit `exists`.
They elaborate to existing checked operations and run in pure functions or
transactional actions. Bag/set queries and database pushdown remain part of the
[larger implementation programme](docs/optimisation-language-programme.md).

Compile it, or enable search over the pinned knowledge snapshot:

```sh
target/release/ink build examples/hello.ink --target javascript -o build/hello.mjs
(cd knowledge && python3 -m ink_knowledge --root . rebuild)
target/release/ink build examples/hello.ink \
  --optimise knowledge/store/snapshot.json -o build/hello
```

Search needs Python; native/Wasm builds use existing target toolchains.
`--selection selection.json` replays supplied evidence without discovery.
Core-only builds need no knowledge, planner, runtime or lowering checkout.

For installation, optional toolchains and inspection, see
[installation and diagnostics](docs/installation.md). `ink doctor` reports tool
availability; `ink explain SOURCE` describes checked types, effects and selections.
[Particles](examples/particles.ink), [local collections](docs/local-collections.md)
and [state/host interfaces](docs/wasm-abi.md) show larger programs.

## Performance and direction

The strongest demonstrated gains come from removing work: fewer traversals,
intermediate collections, redundant observations and GPU dispatches. Recent
database-only batches changed selected code with the production compiler
unchanged. They improved many measured workloads and also produced regressions.
Strong handwritten Rust and JavaScript controls often remain faster.

Current priorities are to carry useful facts through composition into lowering,
reduce allocation and state-transport costs, broaden proof coverage for existing
operations, and choose among checked alternatives using target and workload
evidence. Incremental maintenance should respond to exact changes; profiles can
decide whether maintaining a cache pays for its setup and writes.

The goal is competitive complete execution on specified workloads and hardware.
Construction, copying, proof/search costs, teardown, migration and GPU transfers
all matter. [Benchmarks](BENCHMARKS.md) distinguish those boundaries and retain
adverse results. [The plan](PLAN.md) defines acceptance gates; no example establishes
that Ink is universally fastest.

## Repositories and trust

| Repository | Responsibility |
| --- | --- |
| [ink-lang](https://github.com/siliconjungle/ink-lang), `core/` | Fixed semantics, typed executable representation, reference execution and general evidence checking |
| [ink-lang](https://github.com/siliconjungle/ink-lang), distribution | CLI, exact dependency assembly and integration tests |
| [ink-knowledge](https://github.com/siliconjungle/ink-knowledge) | Canonical definitions, candidates, laws, proofs, snapshots, discovery and separate performance observations |
| [ink-planner](https://github.com/siliconjungle/ink-planner) | Untrusted bounded search, composition, applicability evidence and cost selection |
| [ink-runtime](https://github.com/siliconjungle/ink-runtime) | Execution, scheduling, common decision application, fallback, persistence and delivery |
| [ink-abi](https://github.com/siliconjungle/ink-abi) | Shared value descriptors, transport, layouts and Rust/Wasm execution decisions |
| [ink-native-support](https://github.com/siliconjungle/ink-native-support) | Generated typed/dynamic value primitives, owned collections and state exports |
| [Rust](https://github.com/siliconjungle/ink-lowering-rust), [Wasm](https://github.com/siliconjungle/ink-lowering-wasm), [JavaScript](https://github.com/siliconjungle/ink-lowering-js), [GPU](https://github.com/siliconjungle/ink-lowering-gpu) | Literal target emission and device operations |

Proof authors and search need not be trusted to choose correct transformations:
the core rechecks supplied evidence. The Rust checker, source correspondence,
codecs, lowering, hosts and toolchains remain trusted implementations. A checked
high-level transformation is not an end-to-end proof of machine code. Lean
research supports specific mathematical claims and does not verify the complete
compiler. The [independent Boolean verdict](docs/parallel-execution.md#independent-boolean-verdict)
proves its separate calculus sound; its translator and source correspondence remain
unverified. Old aggregate certificates, bounded caches, typed storage policies and historical
scalar loaders have been removed. There is no legacy admission feature.

See [current status](STATUS.md), [architecture](docs/repository-architecture.md),
[benchmark methodology](docs/benchmark-methodology.md) and [acceptance gates](PLAN.md).

[Universal optimisation boundaries](docs/universal-optimisation.md) describe the
explicit control/owned-buffer primitives, database laws and shared host policy.

[Scalable typed state](docs/scalable-state.md): batch writes, direct table reductions, shared keys, touched-row rollback and locally checked maintenance candidates.

[Bulk buffer workload foundations](docs/bulk-buffer-workloads.md) add general
range fill/copy machinery and external voxel, codec and ECS libraries, with checked
database laws and complete-call native measurements.

Database-authored recursive compilation and frozen replay: [database planning](docs/database-planning.md).

[Competitive workloads](docs/competitive-workloads.md): real block-mesh/Flecs/LZ4/Zstd comparisons, generic final-use ownership, and knowledge-owned voxel/adaptive codec algorithms.

[Maintained folds](docs/maintained-folds.md): proof-admitted constant-work source
aggregates, bounded array prefixes with exact fallback, lean action entrypoints,
compiled state subscriptions and independent offline lifecycle selection.

[Source specifications and invariants](docs/source-contracts.md) describe the checked syntax, database proof authoring and implementation refinement workflow.
[Scoped facts, valid invariant domains and loose-contract search](docs/contract-generality.md)
connect that syntax to 71 reusable checked laws and the planner's implementation producers.

[Discovery reuse and traversal elimination](docs/discovery-reuse.md): frozen-core proof additions, structural matching, bounded file allocations and complete-call ablation curves.

## License

Ink code and documentation are [MIT licensed](LICENSE). Third-party dependencies,
vendored projects, fonts and research datasets retain their own licenses and notices.


### JSON and portable compiled values

`import "std:json" as json;` supplies a recursive JSON datatype and ordinary
knowledge-library operations. JSON adapters preserve exact numeric tokens and
unknown fields; generic typed codecs validate records, collections and numeric
ranges. Schema-bound binary values can stay compiled across an external network,
with borrowed validation and raw pure-call entrypoints on CPU/Wasm hosts.
See [the contract](docs/json-and-portable-values.md) and [the example](examples/json/main.ink).
Six checked database laws cover object-list lookup, projection and fusion; core
adds stable payload identities and shared recursive-type facts. Codec/lowering
correctness remains operationally trusted; no speedup or zero-copy execution is
claimed by these conformance results.

### Learnable holes

`learn NAME(args): choice<T>` or `Mlp<I, H, O>` puts an unknown function inside
ordinary code; `objective` declarations and `ink train --objective` fit it, and
`build-model --freeze-roots __learned` ships the result as exact code. A hole is
admitted only on an error path, so inputs the authored program handled keep
their results, or behind an `ensures` guard with an authored fallback. See
[learnable holes](docs/learnable-holes.md) and the
[example](examples/learn-holes.ink). Learned parameters are also addressable
rows (`recover(State.Quoted, Class.Quote) = Step.End`), and `ink gate-edit`
admits an edit from anyone, including a model, only when the exact objective
improves on held-out data; see [rows and gated edits](docs/learn-rows.md).
`ink train --method relaxed` trains choice holes under their
[relaxed meaning](docs/relaxed-meanings.md), as distributions over exact tables,
which escapes plateaus that one-entry-at-a-time search cannot.
`ink emit-circuit` lowers functions over finite types into exact
affine/ReLU/ReGLU networks, checked on every input; a choice hole becomes a
lookup layer whose weights are its rows, and `ink train-circuit` fits those
rows by gradient through the authored code around them. See
[the circuit target](docs/circuit-target.md).

### Mid-level IR

`ink emit-mir` lowers every function, query, change and task into a typed
dataflow graph with explicit effect order (per state, with `?` as a barrier),
lazy branch regions, placement (client, worker, replica, server, host) and a
parallel schedule, built on the checker's types and core's derived effects.
The JavaScript lowering prints from it: tasks compile to async functions whose
independent effects overlap. See [the mid-level IR](docs/mid-level-ir.md).

### Effects and tasks

`effect NAME(params) -> T;` types a request Ink does not evaluate (HTTP, a
database, a language model). `task` declarations orchestrate effects, queries,
changes and pure values; each effect reply re-enters Ink through its declared
type and an optional `ensures ... else FALLBACK` contract. The compiler fixes
which steps wait for which, so hosts run independent requests concurrently
while results match sequential execution. `runtime/hosts/tasks.mjs` runs tasks,
`model-effect.mjs` turns a completion function into a typed handler, and
recorded traces replay on the reference evaluator with `ink replay-task`. See
[effect tasks](docs/effect-tasks.md) and the
[example](examples/effect-tasks.ink).

### Programmable portfolio objectives

An ordinary compiled Ink function can rank the complete eligible portfolio using
explicit typed application/model context. Offline planning and native/JavaScript
adaptive hosts share the Rust/Wasm decision contract. Applications can publish
new goal revisions without repeating actions or waiving correctness, evidence,
migration and resource gates. See [authored and learned objectives](docs/programmable-objectives.md)
and the [complete source example](examples/programmable-objective.ink). General
compiler search does not yet learn its objective automatically.

An optional [compiled source search policy](docs/learned-search.md) can also order
the planner's frontier using the complete checked program structure and captured
typed model context. Its example trains a source model with Adam. All proposed
edges still need proof replay; measured selection remains separate. This is
programmable exploration, with further search and performance work remaining.

Large record updates can use bounded shared construction when ordinary JavaScript emission exceeds its work budget. See [JavaScript record construction](docs/javascript-record-construction.md) for the preserved semantics, limits and validation scope.

GPU execution prices now bind actual shader code and the complete physical manifest, including graph, layout and dispatch metadata. See [physical GPU measurement identities](docs/gpu-price-identity.md) for scope versions, baseline behavior and validation limits.

Explicit GPU compiler-capacity controls propagate through source/checked-plan compilation, complete modules and trained artifacts while preserving default fused output. See [GPU compiler capacity](docs/gpu-compiler-capacity.md) for usage and remaining profitability gates.

Packed pipelines now use [complete pipeline cost contexts](docs/pipeline-cost-contexts.md) for offline measurement and shared native/browser selection. The identity binds wiring, port shapes, feedback and ordinary/prepared lifetime; missing comparable evidence retains CPU. Full lifecycle pricing and game performance acceptance remain separate gates.
