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

## Current implementation and evidence

All work remains on development staging branches. Main adoption and completed
green integrated CI are still required. Existing core types/semantics and ordinary
public interfaces are unchanged; unsupported optional capabilities decline.

- **Composition:** a bounded eager word-fold graph now shares four universally
  checked nodes across two roots and four consumers. It covers filtered/mapped
  fixed-group totals and a weighted join summary, both-input changes, errors,
  rollback and restore/migration. Native/JS/Wasm match 210 complete reference
  observations/checkpoints; false rehashed updates and singleton-similar nonlinear
  folds are rejected. Complete native histories include zero-query churn,
  explicit-keep controls and held-out selection. Five of 32 cells select the graph;
  all explicit-keep cells retain ordinary execution. This scalar graph still
  rescans changed roots. **Typed per-row shared relational nodes, dynamic group/join
  indexes and their delta/journal execution remain required by the wider design.**
  See [domain](composed-word-graphs.md) and [measurements](../bench/four-expansions/GRAPH-RESULTS.md).
- **Cross-module facts:** actual checked endpoint/type/predicate closures bind
  independent immutable libraries. Private codec policies and bounded per-link
  caches remove repeated validated capture work. Exact IEEE values, aliases,
  failures, changed source predicates and independent three-library graphs pass.
  Pure immutable endpoints are the supported domain; owned/stateful interfaces
  decline. Demand summaries travel in the checked witness, while first conversion
  still captures complete values. Whole-source compilation remains a faster
  control. See [interface](immutable-library-links.md) and
  [complete sessions](../bench/four-expansions/VALUE-LINK-RESULTS.md).
- **Execution costing:** explicit runtime recording imports into the existing
  guarded offline selector. CPU cold/prepared trials include training/held-out
  sessions and missing-output fallback. Real Chrome WebGPU acquisition prices
  setup, compute/fences, full output/validation and teardown plus all gaps, with
  actual logical buffer overlap/aliases and bounded trace failure. Final prices
  retain CPU in all six device cells; earlier artifact-scoped gains are preserved
  separately. Host heap/driver memory remains unknown rather than zero. No live
  probes or backend default changes. See [CPU](../bench/four-expansions/EXECUTION-RESULTS.md)
  and [device](../bench/four-expansions/DEVICE-LIFECYCLE-RESULTS.md) results.
- **Procedural data:** the compiler checks complete finite generator values at
  actual immutable literal sites in unchanged modules. Providers share artifact
  code while producing fresh values. Reference/native/JS/Wasm, exact public
  metadata, destination/borrowed-getter behavior and unsupported forms pass.
  Full-artifact size/startup/warm/build/RSS matrices preserve small/warm losses.
  The planner now offers an explicit strict complete-bundle raw/gzip-9 size
  objective; tiny assets retain ordinary literals and large regular assets can
  select smaller output. This selector does not price runtime latency. See
  [exact images](exact-data-images.md) and
  [measurements](../bench/four-expansions/DATA-IMAGE-RESULTS.md).

## Coherent staging and validation

The distribution branch is `codex/ink-four-expansions-20261204`; package branches
are `codex/four-expansions-20261204`. The core package branch remains
`core-package-four-expansions-20261204`. Exact current revisions and touched-file
hashes are recorded in `bench/four-expansions/package-revisions.json`. The core
package is `5e886de4ebd8f8b42c80d7db2c1e4d9c10e756d1`, with its matching fresh private
receipt in `bench/four-expansions/private-value-core-receipt.json`; core source has
not changed during the latest graph/device/size work.

The complete core and JS suites passed earlier in this integration. Current
runtime host tests pass all 139 tests, the independently resolved pinned runtime
Rust suite passes, and graph/data-image/library-link conformance passes including
native/Wasm. Existing ordinary representation proposals are canonically
byte-identical to the pinned knowledge baseline. CI now includes graph conformance
and the size selector tests. These results do not prove any generated target code.

Original user worktrees and unrelated retention-file edits remain preserved. The
current source is a minimal exact package materialization, not a copied proof
object store. See [remaining architecture requirements](four-expansions-design.md).

Integrated CI on staging `7111cf36` exposed one catalog omission in two jobs:
`composed_query` needed an implementation-recipe entry. Knowledge revision
`53b65da89502184af7cf6b544ed02d68063def74` registers the bounded proposal at priority
100, after existing strategies. Both focused registry/priority checks pass.
Candidates still require ordinary source proofs and compatible cost evidence;
this adds discovery, not an execution default. Fresh integrated CI remains required.
