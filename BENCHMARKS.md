# Benchmark evidence

## Current graphics and numerical validation

The [graphics/application development summary](docs/current-development.md)
separates shader diagnostics from complete-game acceptance. The strict game
performance gate remains open. The latest retained integer-grid shader candidate
matches 165 frozen native images, but three alternating paired shader-only rounds
include higher medians: entrance p50 +0.66% and p95 +4.05%. The candidate is not
adopted as the normal release. These are one-host shader-isolation observations,
not complete game FPS or cross-platform performance results.

The [numerical libraries](docs/numerical-libraries.md) have 38,788 exact finite
algorithm comparisons across four CPU implementations. These are correctness
observations, not performance benchmarks, universal error proofs or evidence that
native game maths can be replaced. Earlier benchmark reports below remain tied
to their recorded sources, toolchains and workloads.

Ink's performance ambition is competitive complete execution on specified
workloads and hardware. Current evidence shows reusable improvements over earlier
Ink, sometimes approaching strong handwritten controls. It does not establish
broad superiority over Rust, C/C++ or JavaScript.

Every report belongs to its recorded compiler, knowledge snapshot, target,
machine and workload. Archived inputs/results remain immutable. A ratio from one
call boundary cannot rank another. Read [the methodology](docs/benchmark-methodology.md)
and each report's limits before interpreting a headline.

## Compiler command allocation, 24 December 2026

[The CLI heap comparison](reports/cli-fast-heap-2026-12-24/README.md) times
compiler commands, not generated programs. Ordinary commands now allocate
through mimalloc while isolated sandbox workers keep the system allocator.
Across 621 sources with identical results, total `check` time falls from 19.4
to 15.5 seconds and JavaScript builds from 114.0 to 80.8 seconds; `ink targets`
on the largest example is 1.52× faster. Peak resident memory rises by 6 to 35 MB
per command and millisecond commands do not improve. glibc tuning alone was
measured and rejected. This is one two-core Linux host with a preloaded
allocation shim that favours the new path by about three points; macOS, Windows
and the bundled sandbox guest were not measured there.

## Build results across commands, 24 December 2026

[The opt-in build cache](reports/build-cache-2026-12-24/README.md) stores whole
`check --json` and JavaScript `build` results under the exact compiler and
source bytes that produced them. On a private application's 657 separately
built programs, an unchanged rebuild takes 6.3 seconds against 117.1, and a
rebuild after editing one imported module 7.5 seconds; its 119-module main
program restores in 0.14 seconds against 8.0. Every output equals an uncached
build. Filling the cache costs 3.5 to 6%, one generation occupies 248 MB, and
an edit to a module that nearly every program imports is no faster. This is
whole-program reuse on one project and one host; it does not make checking or
lowering incremental inside a program.

## Frontier state and JSON boundaries

[The matched state/JSON comparison](reports/frontier-json-2026-10-13/README.md)
retains complete replies, rollback, versions, events and exact Ink checkpoints.
In the integrated three-process JavaScript cohort, mixed state is 3.18× faster
than the frozen Frontier main control, and a supplied checked indexed alternative
is 67.1× faster on the 4096-row read-heavy fixture. Ordinary row replacement is
3.77× slower. The indexed plan is not the automatic default and makes updates
more expensive. A plain source query, rather than a scalar keep, is measured.

Retained 512-field JSON editing is 11.5× faster in that cohort; text → edit → text
is 9.68× slower. Full binary conversion is measured separately and remains slower.
Subsequent codec experiments reduce redundant schema/encoding work. Optional
agreed-schema transport reduces the update from 84 to 15 bytes, versus Frontier's
20-byte patch, with distinct protocol contracts. Startup and peak memory are not
yet ranked; this does not establish all-metrics superiority. Raw samples,
fingerprints, rejected candidates and shared-host variation remain in the report.

## Reusable law growth and complete execution

[The latest proof-growth study](docs/proof-growth-epoch3.md) grows reusable pipeline
families from 11 to 18 and checks 144 concrete typed instances. With the compiler
held fixed, the 16-family checkpoint has geometric-mean ratios of 2.17× for designed
JavaScript inputs and 2.39× for the actual AST/mesh input cohorts, versus the
zero-family baseline. Native Rust and Rust-Wasm ratios are 1.10× and 1.08× at that
checkpoint. The fused GPU numeric cohort is 0.79× and therefore slower on average.
Those selected source kernels are not a population estimate for arbitrary software.
The report retains acquisition boundaries, complete-call costs, compiler effects,
forced alternatives and adverse cells. [The preceding broad study](docs/broad-performance-research.md)
separately diagnoses conversion, proof loading and discovery costs.

## Real upstream kernels and compilation cost

[The frozen real-kernel follow-up](reports/real-software-delivery-2026-10-13/README.md)
uses separate development and held-out sources from D3, Earcut, Three.js,
gl-matrix and CodeMirror. Twenty-eight newly checked objects produce no new
selected implementation across five executable held-out kernels; every emitted
artifact remains the literal baseline. A sixth string-length port is unsupported
in that measured pre-JSON compiler. All 228 upstream/reference comparisons pass.
The upstream control cohort is mixed: D3 max and Earcut are faster in Ink, while
float-heavy calls are much slower; internal float conversion costs are diagnosed
separately. This is a bounded kernel study, not a library or population ranking.

Development profiling also exposes compact Merkle-tree publication cost. Repacking
the same canonical IDs with the existing 64-entry leaf format reduces publication
node calls from 41,297 to 1,085. Matching-source cold acquisitions improve, with
shared-host/single-acquisition limitations retained. Complete repacked cold-build
medians remain 35–52 seconds for quick and about 100 seconds for balanced; fifteen
cached builds take a median 0.448 seconds with fresh proof replay. The report keeps
partial compact results, every loss and setup/environment failures distinct.

## Frozen knowledge growth, 13 October 2026

[The independent automatic-delivery replication](reports/automatic-delivery-2026-10-13/README.md)
measures ordinary balanced compilation on eight fresh typed kernels. Complete
JavaScript calls improve by 1.718× across 96 nonempty cases versus the previous
planner. With the new machinery frozen, six template objects covering two reusable
schemes add 1.196× over the base catalogue, chiefly through one Unicode query.
Automatic selection rises from 0/8 to 6/8. Cold compilation remains about 70 seconds;
24 repeat builds take a median 0.473 seconds with fresh proof replay. The report
retains adverse cases, complete output checks, memory observations and exact code
archives. These synthetic kernel results do not estimate arbitrary applications.

[The fixed-corpus study](reports/knowledge-growth-2026-10-13/README.md) adds two
reusable proof families while retaining the same compiler and independently pinned
packages. Forced alternatives improve the ten-operation nonempty cohort by
1.483× (95% timing interval 1.470–1.498×), with 35 robust gain cells and 15
regression cells. All 30 builds using the installed ordinary defaults retain the
baseline; the study demonstrates no automatic execution gain.

The report retains 33,528 raw timing samples, 127 separate memory processes,
3,671 freshly replayed candidate plans, family removals, upstream provenance and
complete cost/uncertainty records. Most programs are partial typed kernels and
source authoring can favour the laws; this is not whole-software generalisation.
Historical epochs and the newer integration machinery remain distinct.

## What the recent work demonstrates

[The separate automatic-machinery epoch](reports/automatic-planning-2026-10-13/README.md)
changes proof production, composed discovery and measured selection. Ordinary
balanced compilation chooses alternatives in 10/16 fixed typed operations or
partial kernels, versus 0/16 before, without supplied selections. Its JavaScript
cohort reports 1.697× execution gain (timing-only 95% interval 1.679–1.716×);
the six reserved sources report 1.953×. Fourteen nonempty and five empty robust
regressions remain visible. Synthetic probes are not actual user distributions.
Warm compilation has a 0.410-second median with fresh complete proof replay;
cold discovery and acquisition still cost tens of seconds. E1's fixed compiler
and database-growth evidence remain immutable and separate from this epoch.

Database-only laws can remove entire traversals and intermediate results with the
production compiler unchanged. Composed maps, indexed maps, zips, folds and unused
scan/projection work provide more reach than isolated arithmetic identities.
Matched fused controls show whether that recovers an expert implementation or
improves upon it.

Correctness and profitability remain separate. Batch38 records gains and twenty
classified CPU regressions, all in composed-helper contexts. Its GPU dispatches
drop from four to one, but complete GPU requests still lose to both CPU controls
in every measured cell. Resident Wasm/native boundaries can perform very
differently from calls that also pack/copy inputs and return owned outputs.

## Indexed state calls and lifecycle choice

[The matched indexed-call report](reports/indexed-source-choice-2026-10-12/README.md)
records whole-table copy removal through generic inverse journals. At 4000 rows,
native C point queries/writes improve roughly 15×/14.5×, C-Wasm 9.6×/14.1×, and JS
writes 381×, with approximately unchanged JS queries. These are matched within-lane
steady-state boundaries, without peak-memory or GPU-device speed claims.

The report also compares existing ordinary Rust with checked cached list layouts:
ordinary indexed writes win most write-heavy mixes, while retained aggregates win
read-only work. Supplied database candidates and complete lifecycle observations
feed an external planner; these measurements do not establish a universal profitable
cache policy or implement a new indexed maintained representation.

## Composed lowering and profitability study

[Engine39](reports/web-stack-engine-39-2026-10-11/REPORT.md) diagnoses all
20 batch38 regression cells, carries inferred collection facts through helpers,
and extends destination reuse. Eight tasks cover seven families with independent
size, shape and distribution changes, strong JS/Rust-Wasm/native Rust controls,
and separate complete/resident GPU boundaries. The broad runs contain 26,730
samples. Native destination compaction improves 1.315× over prior Ink, while the
matched Rust control remains faster. This study applied zero DB rewrites and
imported 3,762 separate timing observations.

The thirteen-component fitted target models failed the disjoint holdout and remain
opt-in. A separately frozen size/residency adaptive trial and selector overhead
experiment are reported in the same study. The twenty-regression diagnosis rules
out several simple allocation/inlining explanations but does not isolate the
exact machine-code cause. Source integration has separate untimed replay evidence;
old host timings are not automatically transferred to merged sources.

## Recent checked web/native proof batches

The ratios below compare prior Ink time with checked Ink time within each
report's own cohort; above one favours checked Ink. They are descriptive
geometric means, not universal speedup predictions. Full matrices, controls,
uncertainty and adverse cells remain in the linked reports.

| Report | Checked change | Evidence and limits |
| --- | --- | --- |
| [Batch38](reports/web-stack-proofs-38-2026-10-11/REPORT.md) | Same-origin padded indexed-map/zip fusion; both mapped values remain observed | 1.19× Node JS, 1.26× browser JS, 1.05× browser resident Wasm, 1.67× resident native C, 3.35× complete WebGPU requests versus prior Ink. Four contexts, 7,560 samples; 20 prior regressions. Native/browser controls generally remain faster |
| [Batch37](reports/web-stack-proofs-37-2026-10-11/REPORT.md) | Remove an unobserved independent indexed traversal while preserving zip order/extent | 1.45× Node JS, 1.39× browser JS, 1.19× resident Wasm, 3.32× resident native C; five prior cells regress. Full Wasm/GPU calls are near unchanged |
| [Batch36](reports/web-stack-proofs-36-2026-10-11/REPORT.md) | Ordered-fold source certificates using existing general laws | 1.18× Node JS, 1.30× browser JS, 1.26× resident Wasm, 1.62× resident native; GPU gains are small and mixed. Rust controls remain faster overall |
| [Batch35](reports/web-stack-proofs-35-2026-10-11/REPORT.md) | Observed map/zip fusion | 1.19× Node JS, 1.08× browser JS, 1.37× resident Wasm, 1.74× resident native; 25 prior comparisons regress |
| [Batch34](reports/web-stack-proofs-34-2026-10-11/REPORT.md) | Remove unused mapped projections | 4.15× Node JS, 1.73× browser JS, 2.60× resident Wasm, 3.86× resident native; complete WebGPU near unchanged. One projection family, not general language superiority |
| [Batch33](reports/web-stack-proofs-33-2026-10-11/REPORT.md) | Unused independent scan projection | Selected workloads improve over prior Ink; handwritten controls usually remain faster |
| [Batch32 and integration](reports/web-stack-proofs-32-2026-10-11/main-integration/REPORT.md) | Earlier checked web laws and direct-main publication | Preserved revision pins, correctness replay and publication evidence |

## Stateful execution and knowledge discovery

| Report | What is timed | Interpretation |
| --- | --- | --- |
| [Representations](reports/representation-performance/README.md) | Source-bound physical-definition execution and lifecycle phases | Establishes costs for explicit checked candidates; not all-source/backend competitiveness |
| [Cache maintenance](reports/cache-maintenance-performance/README.md) | Complete small-fixture calls with retained caches | Retention alone gives no consistent complete-call gain; surrounding work matters |
| [Compact queries](reports/compact-query-performance/README.md) | Matched cached-query candidates on different executors | Three-call execution improves roughly 22–24%; fused execution is roughly 2–6% slower |
| [Knowledge lookup](reports/knowledge-lookup-performance/README.md) | Comparable cost-evidence discovery in synthetic catalogues | 50–57× faster selective lookup at 512–1,024 observations; this is optimiser discovery, not Ink action latency |
| [Knowledge export](reports/knowledge-export-performance/README.md) | Complete proof-bundle assembly | Real 85-entry bundle: 97.8 → 45.0 ms, about 2.17×; excludes mathematical admission and source action execution |
| [Incremental maintenance and lifecycle selection](reports/incremental-maintenance-selection/README.md) | Check/setup/call/migration/teardown phases for direct, refresh and delta candidates, with separately measured compilation | Prebuilt lifecycle profile selects direct; the delta candidate loses on the small fixture. A build-inclusive profile changes selection using noisy compilation medians, which do not establish a reliable compilation advantage |

Point-delta maintenance and explicit lifecycle-based selection are integrated;
further mixed-workload and overhead attribution work is described in [status](STATUS.md).
A proved cache can lose when setup and full-state transport outweigh reads saved.
Separate compilation, admission, session setup, calls, migration and teardown
before extrapolating.

## Earlier evidence and historical paths

The [matched Handwired investigation](reports/handwired-packed-circuits-2026-10-15/README.md)
retains complete literal counts, warm and paused GPU calls, input-size controls,
held-out documents, JavaScript before/after and borrowed native Rust controls.
It establishes narrow search gains with explicit ownership and lifecycle gaps;
it does not establish general neural or cross-domain superiority. The
[contracts and preparation programme](docs/chenglou-optimisation-programme.md)
adds Freerange and Pretext mechanisms to the broader acceptance work.

| Report | Scope |
| --- | --- |
| [Collection proofs](reports/collection-proof-phase1/REPORT.md), [filtered pipelines](reports/filter-proof-phase1/REPORT.md) | Induction-checked collection fusion against matched native controls |
| [Native state ABI](reports/native-state-phase3-native-abi/REPORT.md), [Linux method](reports/bench-method-linux/REPORT.md) | Stateful comparisons and benchmark-method validation; baseline and toolchain differences are disclosed |
| [Lifecycle](reports/lifecycle-phase1/REPORT.md) | Construction, growth, operations, clearing, teardown and retained allocations |
| [Source routing](reports/source-routing-phase1/REPORT.md), [resident GPU](reports/gpu-phase2/REPORT.md) | Checked pure routing and resident pipelines; measured choice can retain CPU |
| [Wasm literal](reports/wasm-phase3-literal/metadata.json), [compact state Wasm](reports/compact-state-wasm-phase1/REPORT.md) | Explicit WebAssembly experiments |
| [Previous benchmark index](docs/history/benchmark-index-through-2026-10-11.md) | Full older index, early tables, reproduction details and the retired modular-polynomial path |

Historical aggregate/cache/storage-policy experiments do not establish default
production admission. They require the disclosed historical path, where relevant.

## What remains to establish

Diagnose regressions before changing profitability policy. Carry useful shape,
purity, ownership and capacity facts into lowering. Evaluate general families
with independently varied size, shape and distribution; separate statistical
holdouts from helper-composition probes. Compare full-result computation against
strong JS, Rust-Wasm and native Rust controls. Resident GPU pipelines and full GPU
requests need separate results, with actual transfer/dispatch counters.

Include selection overhead, proof/check/search costs, construction, allocation,
copying, retained memory, migration and teardown at the boundary being claimed.
Unknown memory is not zero. Few-percent differences on a shared desktop can be
noise. A low structural cost, a correct proof or a larger catalogue is not a
performance result.


## Prepared reverse models

[The matched reverse-learning report](bench/reverse-learning/README.md) compares
complete four-output losses and 244-parameter gradients with Handwired's own
executor, including its nonnegative-range specialization, and an independent
array interpreter. Exact forward/backward results and full model state have
separate conformance receipts. This delivery adds explicit graph/optimizer
capabilities; the Handwired matched-speed requirement remains open.

## Prepared defaults and continued learning

The [prepared-default study](reports/prepared-initializers-2026-10-16/README.md)
compares three JavaScript sources/emitters with the same complete trained logical
state. Explicit keeps in value-state defaults reduce held-out prediction latency
from 11.12 to 9.38 µs, a further 1.19× beyond structured keeps; the scalar-only
control takes 38.08 µs. Training-turn gains over structured keeps range from
1.03× to 1.10× in this study. Cold prediction and observed heap use increase.
The separate dense kernel remains about 28× faster with a narrower boundary.
Source identities differ; independent training, exact payloads, complete results,
private-core validation, fresh emission and compiled frozen startup are retained.
These are authored staging results, without automatic selection or upstream parity.


## Pure helper preparation

[The complete-result study](reports/prepared-helpers-2026-10-16/README.md) compares
prior/current emission of the same checked neural source using one artifact per
fresh process. Capturing the graph across pure helpers reduces heldout prediction
from 10.23 to 9.20 µs and full gradients from 24.08 to 23.51 µs. Ordinary calls are
4.8% / 5.9% slower; import, cold call, setup and module bytes also increase.
Handwired's own range-specialized executor remains faster (4.12 / 22.29 µs), as do
independent graph and dense-forward controls. Complete detached F32 results,
capture, raw samples, hashes and explicit trust limits are retained. These numbers
have a different boundary from earlier trusted-number or stateful studies.
