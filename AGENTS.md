# Ink architecture

These rules apply to every change. Rules for one feature area live in
`docs/agents/`; read the file for an area before you change it.

| Area guide | Read it when |
| --- | --- |
| [JavaScript lowering](docs/agents/javascript-lowering.md) | You change JavaScript emission, prepared calls, record carriers, typed transport or browser hosts |
| [Numerics](docs/agents/numerics.md) | You change F32 or binary64 arithmetic, conversion, rounding or text primitives |
| [Differentiation](docs/agents/differentiation.md) | You change forward or reverse differentiation, tapes or gradients |
| [Learned parts, effects and the IR](docs/agents/learning-effects-and-ir.md) | You change learn holes, training, effects, tasks, circuits or the mid-level IR |
| [State and representations](docs/agents/state-and-representations.md) | You change source correspondence, physical capabilities, maintained folds, frozen state or whole-action specialization |
| [Ownership and buffers](docs/agents/ownership-and-buffers.md) | You change Buffer or Map ownership, ranges, final-use facts or callback loans |
| [Language surface](docs/agents/language-surface.md) | You change surface elaboration, generics, contracts or source laws |
| [Proofs and planning](docs/agents/proofs-and-planning.md) | You change action projection, structural conversion, plan transport, Step witnesses or proof units |
| [GPU](docs/agents/gpu.md) | You change GPU-local values, graphs or device training |

Ink separates program meaning from accumulated implementation knowledge.
Keep fixed primitive semantics and general checking in `core/src`. Core growth
should unlock a disproportionately larger space of reusable implementation
knowledge; absolute core size is not the objective. Prefer composable mechanisms
over one new compiler case per optimisation. Optimisation
laws, work skipping, range specialisations, maintained representations and layout
alternatives belong in the independently pinned `ink-knowledge` database.
No target matcher, theorem whitelist or hash may grant rewrite authority.

The distribution pins Rust, JavaScript, Wasm and GPU lowering packages.
Each backend emits checked programs literally and reports unsupported capabilities.
General visitors, lexical binding and expression limits belong in core analysis.
A new primitive needs general semantics, explicit trust documentation and meaningful
adversarial and cross-target validation. `foldr` and `fold_until` have distinct fixed
iteration semantics; proofs selecting early termination stay in the database.

Every backend uses `ink-abi`. It owns value descriptors, packed layouts,
and the shared host decision contract. Browser hosts run the same Rust decision
and workload-feature code through Wasm; do not duplicate those algorithms.
`ink-native-support` owns emitted value/ownership primitives and state exports.
Keep dynamic and typed representations separate where their contracts differ.
The independently implemented reference evaluator stays in core.

Planner search and model fitting belong in `ink-planner`. Structural prices,
immutable measurements and fitted models live in knowledge. Runtime executes
already eligible implementations, applies the common decision contract, enforces
resource limits and falls back on device failure. Runtime does not run profitability
probes. Missing comparable evidence retains the compiled CPU baseline, including
plans made only of checked maintained folds. At James's request the former
asymptotic-dominance exception is removed: equal asymptotic write cost does not
establish profitable setup, constants, memory or migration. Use comparable
lifecycle evidence or an admitted validated work model for every automatic choice.
Correctness, applicability and profitability are separate gates.

Legacy aggregate certificates, bounded cache/narrowing, typed storage policies,
source maintenance evaluators and historical scalar loaders are removed.
Do not restore compatibility flags, experiment admission paths or obsolete APIs.
Archived evidence may remain as data; current tooling uses current contracts.

Core must build without the knowledge checkout or any backend. Integration uses
exact independent repository revisions; never silently select the latest catalogue.
Canonical entries and snapshots are the storage contract. SQLite is a disposable
index. Check proof bytes locally: pins, observations and profiles are not proof.

Source image checks bind complete modules and typed values, not interpreter meaning.
Selection binds exact source and checks applicable equality proofs. Physical
representations additionally require universal source/action preservation and
checked encode/decode or migration. Keep each admitted proof domain and its
remaining limitations explicit; tests do not prove backend correctness.

Validate reference/native/JavaScript/Wasm values, errors, events and exact snapshots
when changing semantics or generated support. Exercise actual eligible GPU work.
Ordered parallel map has sequential value semantics. Grain and worker counts are
scheduling hints; owned captures, recursion and scratch bounds remain checked.
GPU feedback preserves simultaneous assignment and bounded capacity. Resource
failure retains CPU execution. Do not make performance claims from conformance.

Editor support and schema evolution remain outside James's requested scope.
Installation, diagnostics, durable snapshots, transaction rollback, recovery and
portable logical state remain in scope. Keep broader proof ambitions distinct from
what is currently admitted; see PLAN.md and the domain-specific docs.

The generic stateful representation executor, research bundle adapters and per-call
logical snapshot validation are removed. Do not restore them under a new name.
Compilation checks representation/bridge proofs; ordinary compiled state retains
transaction semantics and portable checkpoint/restore migration.

Measure generalisation, not entry count. Evaluate knowledge changes on the frozen
`bench/planning-corpus` (programs enter before laws aimed at them) with
`ink_planner.corpus`, and report the funnel, near misses and cross-program reuse.
Compiled planning publishes candidates into the knowledge root it is given, so
evaluations run against a private copy. Near-miss receipts, corpus and knowledge
health reports, and `tools/action_algebra.py` relations are untrusted
observations: never proof premises, applicability hints for admission, or
selection authority. Structure laws (general laws with assumptions about a whole
fold step) reach programs only through plan-time instances admitted by
`knowledge-check`; keep that library free of carrier-, operator- or
program-specific statements. A commutation claim needs a checked whole-action
equality of the swapped pair, not the access analysis.

Finish completed, validated work by merging and publishing it on `main` in the
distribution and every changed independent package repository. Report the verified
main revision. When a pin bump changes a crate another pinned crate depends on
(for example, runtime pins the Rust lowering), refresh `runtime/Cargo.lock` in the same
change (`cargo metadata` without `--locked`); CI's locked fetch fails otherwise. Also refresh
other tracked package locks, including JavaScript, and check them with `cargo fetch
--locked` before publication.
When core changes, publish its matching standalone package and update the current
root `core-package.json` receipt. CI compares its tree with `HEAD:core` and tests
that exact private package. Historical report receipts and their test logs retain
their original source/package identities.
A run is verified only when every job finishes green; failing steps report their
error lines as annotations (`tools/ci_step.sh`). Feature branches and worktrees are staging areas during active work;
keep work isolated when James explicitly requests a draft or separate branch.
