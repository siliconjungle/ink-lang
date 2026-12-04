# Four Ink expansion implementation and adoption gates

Goal: implement all four proposed expansions and retain those with meaningful
measured gains. The prior nested-demand improvement is a baseline, not completion
of this new goal. No executable-core type or semantic change is planned.

| Expansion | Required implementation | Required acceptance evidence |
| --- | --- | --- |
| Composed incremental execution | Shared maintained filter/map/group/join graphs, both-input edits, transactional rollback and portable restore/migration | Complete reference histories and outputs; setup, mixed queries/edits, migration, memory and teardown measured; high-churn and short-lifetime controls |
| Cross-module facts | Source-bound ordering/uniqueness/demand summaries with scope, dependencies and invalidation preserved, consumed across library boundaries | Independent library/importer examples with removed repeated work; forged/stale summaries reject or fall back; exact complete results and measured compilation/runtime costs |
| Complete execution costing | Joint accounting of computation, conversion, transfer, residency, resource lifetime, dispatch, setup and output materialization | Compatible offline measurements over complete histories; no missing-cost-as-zero, no live probes; held-out workload decisions and baseline retention on incomplete evidence |
| Checked procedural generators | Bounded reusable generators/constant sharing candidates admitted against complete exact immutable data | Complete deployable artifact bytes, decoder/runtime overhead, startup and memory; incompressible/short/warm controls; exact regeneration and explicit unsupported forms |

Every expansion must be implemented and benchmarked before the goal can close.
Publication/adoption requires relevant regression suites, coherent package pins,
matching standalone core receipt if analysis changes, and completed green CI.
Performance observations do not establish compiler correctness or prove rewrites.
Broad ambitions are not closed by a single designed microbenchmark. Adverse
measurements and declined candidates must remain visible in the reproducibility
material. Retained defaults require compatible measured benefit; missing evidence
keeps the existing baseline.

## Authoritative starting points

- Distribution main: 48a752ceb6eedd9c2bf8235aab29ed83c28ac056.
- JavaScript main: ad36a12d88f2930611d1cc24b0136bbaafc974fa.
- Knowledge main/pin: 334ad8c7f579d2f62e2f6b13126ab618cb78e406.
- Planner current main: e6f9584d09a414b612547b81c93a8a09ca890f26;
  distribution's older pin: abd2809ff7248f8beecdcb234309278b0470d9dc.
- Maintained admission currently allows independent closed scalar folds over one
  source table per view. Existing delta laws do not implement a shared graph.
- Existing lifecycle selection already prices named setup/teardown/check/compile/
  action/migration phases. Extension must use its authority and evidence rules.

## Progress

Implementation and measurement are in progress. No new expansion is adopted yet.

- Complete costing: added opt-in execution schedules to the existing selector,
  per-candidate frequencies, source-independent exact buffer-lifetime accounting,
  whole-schedule-bound phase/migration measurements, and mandatory empirical guards.
  Runtime region export and its planner observation importer now connect actual
  complete CPU sessions to the existing selector. Five recorder tests and twelve
  schedule/import policy tests pass. A 256-process cold/prepared acquisition
  retains training, held-out and missing-price controls. Device/residency export
  and measurements, publication and final adoption remain pending.
- Procedural data: added bounded exact affine/linear/shift/periodic proposals in
  planner and an ordinary Ink word decoder in knowledge. Five proposal tests pass;
  a reference/native/JavaScript/Rust-Wasm fixture is being brought up. Full-artifact
  integration, startup/memory measurements and adoption remain pending.
- Incremental composition: inspected existing source delta laws, factorisation
  producers and scalar maintained views. The shared graph/controller and its
  source-bound proof/representation bridge remain unimplemented.
- Cross-module facts: added source-bound immutable endpoint/predicate checking,
  private typed codec policies, bounded per-link capture reuse, separate-module
  JS assembly and CLI replay. Three-library, source-change and exact-float tests
  pass; the full JS suite passes. A 320-session acquisition includes object/wire
  and existing whole-source controls. Demand summaries travel in the sealed
  witness; the initial bridge still captures complete immutable values. Stateful,
  owned and other-target consumers, package publication and final adoption remain
  pending.

Planner source input is a minimal materialization at its exact current main. The
original planner/knowledge working trees are preserved. The broad knowledge
export was cancelled after fetching unrelated producer inputs; active tests use
37 exact package files verified against the pinned Git tree, without copied proof
stores. Required compiler validation is running with debug/incremental output off.

## Staging source receipts

- Planner: `82a623f05ea79189c1184ba8cd640bd9f343cffa`.
- Knowledge: `a66a1235e496d94a4e72cb45946339ba28f3a0e4`.

Both use `codex/four-expansions-20261204`; these are unadopted prototypes.
Distribution main remains unchanged. Knowledge was published by an exact remote
Git tree update, avoiding unrelated object-store hydration.

## Current measured milestone

The decoder's 31-case complete reference/native/JavaScript/Rust-Wasm history
passes. A separate 65,537-word wrapping reference check also passes, without
changing source limits. The expanded 33-case reference/native/JavaScript/Rust-Wasm history now passes, including the 65,537-word result and hard output-cap rejection.

The full prototype constructor matrix covers 3 families, 4 sizes, 5 alternating
fresh-process pairs, 120 cold observations and 840 warm rounds. At 16,384 words,
affine/shift gzip artifacts shrink by about 84–87%, observed cold construction
improves by about 4.0–4.5×, and warm calls improve by about 17%. Small/opaque cells
lose. Complete artifacts include decoder/runtime and plan sidecars. See
[all results and limitations](../bench/four-expansions/PROCEDURAL-RESULTS.md).

These are separately authored entry constructors, not yet a checked transform of
one unchanged complete module. No new default is adopted. Next implementation
must add the exact immutable-literal binding, preserve the complete existing
public interfaces/metadata and include every provider/bundle byte in remeasurement.
Cross-module fact transport and the maintained shared graph remain required;
the costing profile still needs runtime schedule export and acquisition.

## Exact data-image integration in progress

Added a sealed, backend-independent complete finite-data checker, a bounded
typed literal-site exporter, explicit JS provider emission, runtime assembly and
CLI packet replay for unchanged stateless source modules. Four isolated core
checks and two compiled CLI/Node integration tests pass. Identical generator
modules share their artifact while every source construction stays fresh. Public
exports/logical metadata, borrowed getter behavior and destination tails are
checked. See [the exact domain and remaining gates](exact-data-images.md).

The integrated acquisition now compares the same unchanged source across 12
cells, retaining 100 process observations and 700 raw warm rounds. Large regular
assets improve compressed size and cold construction; small, warm and build-cost
controls preserve losses. See [all integrated results](../bench/four-expansions/DATA-IMAGE-RESULTS.md).
The complete isolated core suite and actual planner/compiler proposal integration
pass. The four-expansion goal remains active: automatic selection, publication/CI
and the other three integrations remain open.

Updated staged validated source receipts:
- planner: `d974cfd01108ba2878612754a989f74f9a7a43e1`.
- knowledge: `1dbdc42113c5d6f41e9389fa842454c4218d0f52`.

Staged exact data-image package sources (not adopted defaults):
- ink-lang: `8abb26f7439b3f5de671e2f95b202dfa36c2c5fe`.
- ink-lowering-rust: `d7495b62f19d67c91708e5e5b5f44b000ccbcf8b`.
- ink-lowering-js: `bf0c8a5c031fc147d3a869dbd51de3674effb43b`.
- ink-lowering-wasm: `ef424bdccf0daae4891201f8dbead0ffb3beaeb0`.
- ink-lowering-gpu: `7e380cc2bd102e46ebb538eb2aa9ca896be6ce24`.
- ink-runtime: `0fdde27d055ba7359f165ba607894053762bff28`.
- ink-knowledge: `d2c8cdf3487019cae5d8fc7fa2cb9ee392925957`.
- ink-planner: `ad790384321779682b3bbfea3030faf0cdae8013`.

## Separately emitted immutable library and CPU recording milestone

The complete core and JS suites pass. Root library links, exact float transport,
strict packet options and the 41-case reference/native/JS/Wasm sorted-query
history pass. Runtime recording and planner import policy tests pass. See
[complete library sessions](../bench/four-expansions/VALUE-LINK-RESULTS.md) and
[cold/prepared training and held-out choices](../bench/four-expansions/EXECUTION-RESULTS.md).
No new production default or completed four-expansion goal is claimed. Shared
maintained graphs, device lifecycle export, automatic data-image selection,
independent package validation and final main/CI adoption remain required.

Staged coherent package revisions:
- ink-lang: `5e886de4ebd8f8b42c80d7db2c1e4d9c10e756d1`.
- ink-lowering-rust: `a17955dce4459f622cceea6c50911a4e2685b144`.
- ink-lowering-js: `7cde9116c1f79ec0438c57e8a92bb503075ed6c7`.
- ink-lowering-wasm: `586b3aad981317e339f114d6ec3ae1baebb92e06`.
- ink-lowering-gpu: `5385b67b4b9b4e47f4882dadfa9e554015935d2a`.
- ink-runtime: `28aae2e587d5c437f3c2125384807958dd3d6018`.
- ink-knowledge: `7083f5c3c60f8b4ae594b10dfa9dfe694a82c8db`.
- ink-planner: `695fa87f696a1d6098760d3d386f75844cf10e6e`.
