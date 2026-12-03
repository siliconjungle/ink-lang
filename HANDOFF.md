# Resume Ink functionality work on another computer

## Current graphics/application handoff, 3 December 2026

For the active Rigamaroll/Studio goal, start with
[current development](docs/current-development.md), the local
`coverage/TASKS.md`, and `ink-dungeon/ink/APPLICATION-PORT.md` in the sibling
graphics workspace. Complete both applications in Ink and the shared libraries,
all required targets, proof/learning/boundary work, strict game performance and
independent-package/CI publication. This goal is broader than the October
functionality milestone described in the rest of this historical handoff.

The 11 new numerical functions have 38,788 four-CPU-target comparisons,
with original native differences explicitly retained. The game still uses its
original host. Next is complete animated camera/frame assembly and numerical
compatibility, then full game-loop integration. Do not infer game performance
from those comparisons or raise reference/source limits to hide integration
failures. The local task ledger is 31/46 with no stale receipts; major gates stay
open. Local proof source overlays are not published package-main receipts.

Read this file first, then `AGENTS.md`, `PLAN.md` and the linked domain docs.
This is a continuation of existing work, not a new optimization research task.

Continuation policy update, 2026-10-17: James explicitly authorized changing or
raising limits when justified by the system. The historical prohibitions on
budget increases below are superseded by that instruction. Keep each allowance's
purpose explicit, preserve finite checking and storage bounds, and require actual
proof replay and applicable execution validation. A larger limit is not evidence
that a proposal is correct, admitted or profitable.

## User's current priority and intended result

> Focus on functionality first. Don't worry about hyper optimisation yet.
> Let's get this all working.

Bring the relevant mechanisms from Cheng Lou's Handwired, Pretext and Freerange
into Ink as general language/compiler/runtime capabilities. Continue the adaptive
and trainable computation layer. The user has become frustrated with the duration
and with many small performance experiments displacing major capabilities.
Prioritize working end-to-end features and explicit completion milestones. Do
not start another buffer-layout or throughput study as the next task.

The intended system combines ordinary authored computation, learned behavior,
representation/algorithm alternatives, queries/database work and CPU/JS/Wasm/GPU
execution. Learning should operate through authored computation and explicit full
context, not merely tune one field or collect listener events. The programmer
defines objectives, invariants and permitted degrees of freedom. There is **no
built-in engagement objective**. Source constraints must remain enforced; a loss
penalty does not establish an invariant.

Support offline/pre-compilation training, explicitly staged build-time training,
feedback-triggered runtime updates, and continuous learning during execution.
Ordinary application logic must be able to configure, trigger or coordinate other
learners. The adaptive planner can use programmer-authored/learned goals instead
of only latency, without discarding correctness/applicability/evidence gates.
Authored algorithms can stay fixed while gradients pass through their inputs.
Discrete choices may use search or policy gradients; do not claim every program
is differentiable or silently soften hard execution.

Relevant upstream repositories:

- https://github.com/chenglou/handwired
- https://github.com/chenglou/pretext
- https://github.com/chenglou/freerange

Their website packages are also older pinned dependencies of the documentation
site. That integration is separate from transferring their ideas into Ink. Do not
present website dependency integration as compiler capability delivery.

## Checkout and build

The handoff branch is `codex/ink-functionality-handoff-2026-10-17` in
https://github.com/siliconjungle/ink-lang . All implementation changes below are
already published on main in their respective repositories. The branch adds this
context and portable reproductions.

```sh
git clone --recurse-submodules --branch codex/ink-functionality-handoff-2026-10-17 \
  https://github.com/siliconjungle/ink-lang.git
cd ink-lang
git submodule update --init --recursive
cargo build --locked --bin ink
```

Use a current Rust toolchain, Python 3 and Node. Recent local checks used Rust
1.99.0 / Node 25.3.0 for compiler validation and Node 22.22.1 for older performance
studies; those observations do not imply a strict Node version requirement.
Install `wasm32-unknown-unknown` when running Wasm integration suites. Do not copy
the previous computer's Cargo caches, binaries, credentials or absolute paths.

Read the Cargo path patches and independent submodule pins; do not replace them
with whichever upstream revision happens to be newest. Root core is tracked
source, not a submodule. The current committed core is unchanged by this milestone.

## Published implementation and immediate state

| Repository | Published revision |
| --- | --- |
| Distribution `ink-lang` | `9bb7627584f64641c62f9cc885e6f55518ef061a` |
| `ink-knowledge` | `2395c677e49c7551e857cd65a0acea1097923715` |
| `ink-spec-site` | `5637c25d2ab22e2b66e410b3336587d80373e10d` |

The remaining package pins are recorded authoritatively by this branch's gitlinks.
No submodule was left dirty. Root had one pre-existing uncommitted file:
`core/src/syntax/query.rs`. It was **not** used in the validated compiler build,
changed by this work, staged, committed or published as implementation.

Its exact diff is preserved at
[`local-query-parser.patch`](handoff/functionality-2026-10-17/local-query-parser.patch).
SHA-256: `750cc8098faaad5bd8278f93760af008129ce3c136a79471334c7f604aa564ab`.
It adds semi/anti join parsing and revised clause accounting. Carry it as separate
unvalidated work; do not silently apply it or include it in the following checks.
It remains dirty on the original computer. A fresh checkout is intentionally
clean and includes the patch as data.

## What works already

These are implemented foundations with documented domain limits, not universal
claims about all application graphs or backends:

- Trainable/adaptive source declarations, authored objectives, constraints and
  explicit state; offline/build/runtime learning and coordination between learners.
- Cooperative continuous sessions with observation queues, cadence/work budgets,
  serving/candidate versions, publication checks, cancellation and durable recovery.
- F32/F64 forward differentiation/JVP and bounded source reverse differentiation,
  authored reverse graphs, optimizer continuation, Adam/backtracking and categorical
  score-function policy gradients.
- Complete state/optimizer snapshots, events, rollback and frozen trained builds.
- Frozen operation-sequence specialization, source extensions, balanced helpers,
  whole-function and whole-action proof paths; guarded mutable-structure examples.
- Authored planner objectives, captured learned context, retargeting and learned
  source-frontier advice. This is not general learned physical implementation search.
- Query/maintained-state, owned collection, prepared text/numeric and eligible GPU
  execution foundations. Learning currently runs primarily on CPU hosts.

Start with these current descriptions and working examples:

- [Learning phases](docs/learning-lifecycle.md), [adaptive interfaces](docs/adaptive-learning.md),
  [continuous sessions](docs/continuous-learning.md), [trained builds](docs/trained-builds.md).
- [Source reverse differentiation](docs/source-reverse-differentiation.md),
  [reverse learning](docs/reverse-learning.md), [policy learning](docs/policy-learning.md).
- [Programmable objectives](docs/programmable-objectives.md),
  [learned search](docs/learned-search.md), [adaptive execution](docs/adaptive-state.md).
- [Frozen composition](docs/frozen-composition.md),
  [learned programs](docs/learned-programs.md), [frozen state](docs/frozen-state.md).
- `examples/neural-adaptive.ink`, `examples/staged-neural.ink`,
  `examples/prepared-neural.ink`, `examples/source-reverse-learning.ink`,
  `examples/learning-orchestration.ink`, `examples/continuous-learning.ink`,
  `examples/programmable-objective.ink`, `examples/learned-program.ink`.

## The last completed functional change

Knowledge commit `2395c677e4` adds:

1. Following fully closed immutable `keep` values during specialization, with
   lexical shadowing/cycle handling and no cached dynamic state reads.
2. Selected `Option`/`Result` `map`, `map_err` and `fold` callbacks, retaining
   dynamic captures and selected-arm laziness; known successful `?` unwrapping.
3. Bounded calls to the independent reference evaluator to propose closed
   pure-function literals. These are untrusted proposals, never proof authority.
4. Original element-type retention for residual literal collection receivers,
   fixing graph output indices accidentally inferred as U64 instead of U32.
5. Counting actual distinct helpers at the existing cap, permitting reuse, and
   transactional action-level rollback on exhausted optional expansion. A large
   training action need not discard already constructed serving helpers.
6. Preserving prepared keeps in changing strict defaults, avoiding expansion of
   a large default optimizer into every action while preserving its execution.

No new syntax, checker allowance, primitive semantics, automatic selection,
trained profitable representation model or performance claim was added.

Files to study:

- `knowledge/producers/frozen_specialization.py` — `Partial`, `closed_keep`,
  `sum_callback`, receiver typing and `ReferenceCalls` integration.
- `knowledge/producers/closed_reference_calls.py` — typed argument transport,
  exact F32 bits, original pure functions only, 16 distinct calls, 30s timeout,
  default reference evaluation budget and bounded output.
- `knowledge/producers/frozen_composition.py` — `ChunkPartial`, helper interning,
  per-action transactional proposal and complete plan admission.
- `knowledge/producers/frozen_build.py` — the same mechanism during build discovery.
- `knowledge/tests/test_prepared_frozen_computation.py` — complete checked plan,
  changing weights, JavaScript outputs/exact snapshots, false evaluated defaults,
  forged selected returns, shadowing, laziness, failures and budget tests.

## Current milestone: real full-network admission and execution

The real application has **232 nodes, 244 trainable parameters, 10 inputs,
hidden widths [6,6], and 4 outputs**. Its complete plan is now admitted through
ordinary `check-plan`: two source-extension batches, **464 helpers**, a complete
whole-action rewrite and **10,120 authenticated proof objects**. See the retained
[admission proof and standalone-core receipt](bench/functionality/full-network-admission/README.md).
The separate [closed validation proof](bench/functionality/closed-network-validation/README.md)
checks its complete 5,651-object view.

Generic immediate-step equations replace oversized monolithic conversions.
Knowledge authors reusable equations; core checks existing definition reductions,
with no model-specific rule or oracle authority. The aggregate plan allowance is
512,000,000 bytes: this real complete packet is 259,869,282 bytes. Individual
entry, proof work/depth, type and termination checks remain bounded. The exact
standalone core passes 519 tests; the final focused producer run passes 91 tests.
The producer/corpus revision is `509b190cda149f658abdad4abf6d1a47535bd986`.
CI integration revision `41a81caf8621443d6aa9980d4ea2710b4b3e876a` only moves
unchanged regressions into the existing mandatory equation test suite. The
execution capsule retains their exact byte equivalence, the final corpus and
the passing 91-test rerun.

Native, JavaScript and Wasm execution now match all 24 complete learning/serving
outcomes against the unchanged source, including events, rejected updates,
cancellation, restoration and exact portable snapshots. The JavaScript manifest
now uses source-plan identity rather than integer-only knowledge canonicalization.
All 63 standalone JavaScript tests pass. Both guarded and mutable-code source
specialization histories also pass 335 complete outcomes each across CPU targets;
their reader uses the ordinary bounded plan decoder.

The ordinary production author reproduces the admitted packet byte for byte.
The final corpus compiles 10/10 programs, exposes alternatives in two, admits
four laws and observes zero cross-program law reuse; defaults select none and
all searches stop at their time budget. Complete evidence and reproduction
inputs are retained in the [execution capsule](bench/functionality/prepared-network/README.md).
These local checks do not imply all CI jobs are green. No runtime speedup or
automatic profitability follows from this milestone.

Portable files are in [`handoff/functionality-2026-10-17`](handoff/functionality-2026-10-17):

- `network/source.core.json`: original authored application, not frozen.
- `network/model.snapshot` and `reference-history.json`: original trained
  application baseline; these do not belong to the separately authored frozen source.
- `network/authored-frozen.core.json`: explicit frozen Architecture initialization.
- `network/constructor-args.json`, `reference-receipt.json`: bounded default
  constructor evaluation and historical provenance.
- `network/source-checked-proposal.core.json`, `prepared-summary.json`: historical
  proposal and source-check result.
- `network/proof-frontier.json`: first `ComputationEquality.prove` frontier
  (left/right/environment/hypotheses); helper objects can be regenerated.
- `validation/full-network-proof-failure.log`: historical complete failure trace.
- `manifest.json`: byte hashes for transfer integrity, **not** proof authority.

The authored frozen source changes initial logical rows and source identity.
**Never rehash the original checkpoint into that namespace or claim an original
snapshot migration.** This is an explicit authored restriction/initialization.

Reproduce authoring from the branch root with the matching committed packages:

```sh
python3 tools/reproduce_prepared_network_handoff.py --ink target/debug/ink
```

The retained original handoff files describe the earlier 117-helper source-only
frontier and proof-authoring failure. They remain historical reproduction inputs,
not the current admission result. The actual admitted network now passes the
complete reference/native/JavaScript/Wasm history. The next functional work is
broader graph/tape execution and learned implementation/goal choices, keeping
the broader functional backlog below intact.

## Validation and external jobs at transfer

Local checks completed successfully with a genuine compiler built from committed
distribution `802dac62e9bc58698d5a6363e42ac6e62c4125d8`
(see the historical compiler SHA in the reproduction provenance). Root executable
source has not changed in the current functionality milestone. Use this branch's
clean committed source and rebuild on the new computer.

The retained logs show **51 passing tests**:

```sh
INK_COMPILER="$PWD/target/debug/ink" PYTHONPATH=knowledge:planner \
  python3 -m unittest discover -s knowledge/tests -p 'test_prepared_frozen_computation.py' -v
INK_COMPILER="$PWD/target/debug/ink" PYTHONPATH=knowledge:planner \
  python3 -m unittest discover -s knowledge/tests -p 'test_frozen*.py' -v
INK_COMPILER="$PWD/target/debug/ink" PYTHONPATH=knowledge:planner \
  python3 -m unittest knowledge.tests.test_owned_frozen_graph \
  knowledge.tests.test_function_specialization knowledge.tests.test_closed_data_bridges \
  knowledge.tests.test_guarded_specialization -v
```

The new prepared test is mandatory in `.github/workflows/conformance.yml`.
Docs `npm run build:pages` passed type checks, Freerange checks and Vite build.
The browser editor package was deliberately not resynchronized.

External job IDs, last observed queued/pending (recheck authoritatively):

- Root conformance: https://github.com/siliconjungle/ink-lang/actions/runs/38992773334
  at `9bb7627584f64641c62f9cc885e6f55518ef061a`.
- Docs Pages: https://github.com/siliconjungle/ink-spec-site/actions/runs/38992808637
  at `5637c25d2ab22e2b66e410b3336587d80373e10d`.
- Earlier docs run `38992792139` may precede the current one in the Pages group.

Do not call full CI green until **every job** is terminal success. Do not restart
or cancel confirmed live jobs merely because observation times out or queues are
slow. After Pages succeeds, fetch the public guide and verify the section
`specialize-prepared-computation-structure` and its pinned root docs link.

## Broader functional backlog: keep the whole goal intact

The detailed, versioned inventory and delivery checklist are in
[the Cheng Lou programme](docs/chenglou-optimisation-programme.md). Some older
table statuses predate subsequent deliveries; read the later sections too.

Outstanding groups include:

1. **Whole-computation/model graph and tape compilation:** extend the admitted
   real-network milestone to wider function shapes and reusable graph execution
   with dynamic data.
2. **Learned implementation and goal choices:** complete the path from authored
   learned context to actual eligible representation/algorithm/placement variants,
   checked migration/fallback and programmable objective changes. Existing source
   advice and frozen examples are foundations, not general autonomous selection.
3. **Learning execution:** broader AD source/control-flow/contract domains, device
   reverse tapes and wider trainable shapes, and explicit concurrency semantics.
   The bounded F32 coordinate-forward/Adam example now performs actual batched
   resident device training; existing prepared-graph/reverse-tape learners retain
   CPU execution. A separate dispatch beside CPU learning is still not device training.
4. **Freerange transfer:** reusable forward numeric/branch facts, backward missing
   requirements, source-bound interprocedural summaries/diagnostics, checked
   narrowing and whole-region fallback, and compact/packed consumers.
5. **Pretext transfer:** broader stable/varying-input preparation, environment-bound
   invalidation, requested fields/count/exists/height/windows, incremental edits
   and faithful geometry/text behavior beyond current prepared examples.
6. **Cross-stack composition:** ordinary code/query/device plans, resident
   intermediates, changed-region transfers and database/external-storage execution.
7. **Implementation assurance and contracts:** strengthen translation/runtime/ABI
   checking, preserve explicit approximation/error/probability domains, and expose
   useful staleness/capacity/tie/fallback contracts with actual consumers.

Do not claim the complete programme or broad Handwired parity is delivered.
Performance acceptance remains future work after working capabilities; the user
has explicitly reprioritized functionality over hyper optimization.

## Constraints and communication

- `AGENTS.md` governs architecture and publication. New general semantics/checking
  live in core; algorithms, laws and proposals live in independently pinned knowledge.
- Literal backend implementation, database equality authority and planner
  profitability are separate gates. No matcher, hash, learned score or reference
  evaluator answer grants rewrite authority.
- Automatic choices require comparable lifecycle evidence or an admitted validated
  work model, including maintained folds. The former asymptotic exception was removed.
- Preserve values, exact errors/events, ownership, operand order, strict defaults,
  callback laziness, raw float NaNs/signed zeros, rollback and portable snapshots.
- No budget increases, fake Cargo fingerprints or reused binaries claimed as fresh
  builds. No unvalidated parser change in published implementation.
- Editor/schema work stays excluded. Use actual device work for device claims.
- The user authorized publishing validated implementation on main and redeploying
  docs. This context branch was explicitly requested for transfer. No PR is needed.
- Do not spawn subagents without explicit authorization. Do not send external
  messages. Do not copy credentials or private machine configuration into Git.
- Communicate concrete capability progress and remaining gaps. Avoid lengthy
  performance-report cycles, vague reassurance or implying near completion.
- Full goal completion needs evidence for the whole requested functionality;
  completing a small milestone does not complete the goal.

## Resume prompt to paste into Codex

> Read HANDOFF.md and AGENTS.md on this branch. Continue the Ink functionality-first
> goal, starting with full-network proof admission. Preserve the separate parser
> patch, rebuild from committed sources, inspect current CI/deployment state, and
> get the actual end-to-end capabilities working. Do not resume microbenchmark or
> buffer-layout tuning. Keep the broader adaptive/three-project scope intact.


## F64 source differentiation

The forward/JVP/linearize and bounded reverse source transforms now share an
explicit F32/F64 scalar domain. Objective and trainable shape agree on precision;
carriers, helper constants, division, tape fields and cotangents use that domain.
Mixed-precision context stays untracked; tracked hard conversions still need an
explicit piecewise policy. The same bounded owned tape serves each precision,
with fresh hygienic names, exact primal bits, lazy control flow and explicit
zero-cotangent behavior. Both AD modes reject unsupported helper proof
preconditions rather than dropping them.

`examples/source-reverse-learning-f64.ink` exercises a real 64-parameter source
learner and a multi-coordinate forward trajectory. `core/tests/f64_differentiation.rs`
checks analytic derivatives, binary64 resolution, shapes, raw bits, capacity,
control flow, precision policies and hygiene. The existing required
`source_reverse` suite runs the F64 learner alongside F32 and terminal controls;
its native GPU host uses CPU tape training and a separate actual F32 dispatch.
This does not supply F64 GPU arithmetic, device training, a binary64 proof domain
or F64 neural/Adam library interfaces. The broader programme remains open.

## Resident F32 source-gradient training

`examples/resident-source-training.ink` supplies an ordinary authored 244-parameter
10->[6,6]->4 ReGLU learner with coordinate-wise source forward gradients, ordered
batch accumulation and complete Adam state. Shape, gradient, update and loss
functions compose in a resident feedback plan. Generic bounded private list arrays
and lazy list graph stages close its former GPU lowering gaps. No model matcher,
new source primitive, knowledge law or automatic placement exception is involved.

Native wgpu and browser WebGPU each execute 44 actual dispatches through ten
complete reads, matching native CPU and browser Wasm CPU states/gradients/losses.
Every step avoids uploads/readbacks; browser instrumentation checks actual buffer
operations. Empty/shrinking batches, rejected updates, nonfinite values, step
exhaustion, invalid shape and restart retain exact source behavior. JavaScript's
initial gradient matches, and independent reverse differentiation checks all 244
coordinates numerically. The existing required `source_reverse` suite covers the
active shaders and runs the complete native proof under `INK_TEST_WGPU=1`.

This is an independently authored consumer of the same architecture as the
prepared-network milestone, without a checked replacement of that prepared graph.
Reverse tapes, F64 device work, broader graph/contract domains, automatic profitable
placement and the full programme remain open. No speed claim follows. See
[scope and reproduction](docs/resident-source-training.md).

## Function-scoped device types

Core now supplies bounded iterative lexical executable dependency analysis,
shared by per-function GPU declarations and existing mixed-module closure
assembly. Complete reachable fields and strict work stay required; unrelated
owned/binary64 records no longer block supported F32 kernels. The resident
244-parameter learner continues actual device training when the same source
module also declares binary64 forward-AD helpers. Its binary64 companion retains
exact CPU/JavaScript precision and explicitly rejects required GPU execution.
A stateful reverse-AD fixture exercises a local field receiver shadowing an
unrelated global record, with complete snapshots and actual eligible GPU work.
This adds no reverse tapes on device, binary64 GPU arithmetic or prepared-graph
replacement. See [scope and validation](docs/function-dependencies.md).

## Internal helper interfaces and device entry points

Mixed-module device parts now transport only their selected flat entry while
retaining ordinary typed internal helpers, original indices and checked ingress.
Owned scratch-buffer helpers can feed flat list/scalar/record callers on the
actual GPU. A bounded whole-scalar shader retains lazy control when graph
intermediates cannot be transported; direct traversal restrictions remain.
All ordered buffer-carrying folds now check their bound, closing a missing growth
check. The required native/browser source-history gates include a complete
stateful consumer with rollback/events/snapshots and separate CPU reverse-AD
controls. This is literal machinery, without a model matcher or speed claim.
Device reverse tapes and the prepared graph remain open. See
[scope and reproduction](docs/device-private-helpers.md).


## Private record buffers and bounded list results

The GPU literal emitter now carries complete nested owner bounds through records,
helpers, branches and all supported ordered loops. Flat record/vector buffer
elements use exact WGSL private layout, with cumulative 4,096-word array and
64-element buffer bounds unchanged. Private F32/U64 scans use ordered exact
arithmetic. Fixed local list results and lazy mixtures with input-sized lists
have explicit capacity bounds, separate from resident logical lengths; both GPU
hosts consume the same bounded manifest contract. The required complete helper
history includes the fixed four-node tape-storage consumer in
`examples/device-record-tape.ink`, with every node/adjoint observed.

This removes private record storage and fixed-list transport barriers. It does
not put the source reverse transform or original prepared graph on the GPU.
General growing tapes, sums/strings and private list interfaces, wider AD domains,
learned physical choices and the broader functional backlog remain open. See the
[storage contract](docs/device-private-helpers.md#private-record-buffers-and-fixed-list-observations).


The deployed guide was fetched successfully after Pages run `38992808637`.
Its `specialize-prepared-computation-structure` section contains the expected
root documentation link pinned to `9bb7627584f64641c62f9cc885e6f55518ef061a`.
This closes that deployment observation; the pinned section retains its historical
capability scope.
