# Composed word-graph lifetimes

The optional producer shares four checked word-fold nodes across two source roots and four query consumers. The example implements filter/map, two fixed groups and a weighted equijoin summary with wrapping u64 arithmetic. This is a bounded eager word-fold graph, not a general relational engine. Every alias and action equation still goes through the existing core representation checker.

The source interpreter, native, JavaScript and Wasm agree on 210 complete observations/checkpoints, including both-input edits, duplicates, changed groups, errors, intermediate action queries, host rollback and portable restore. A rehashed false preservation proof is rejected.

The native matrix compares unchanged source against ordinary native execution (including existing keep support) and the existing whole-query refresh representation. Two authored source families express the same workload: explicit keeps, and inline folds. Training uses five rotated fresh processes per cell; three independent trace seeds per cell are held out. Across 32 cells this is 480 training processes and 192 held-out processes, with complete replies/events/checkpoint digests checked against the independent interpreter.

The complete resumed-state boundary starts from the same validated owned portable bytes and includes process startup/input I/O, restore, every requested edit/query and output hash, rollback/restore/acknowledgement, final checkpoint and state destruction. Precompilation/proof discovery are excluded explicitly. Their single observations are recorded separately and do not support cold-selection claims. Build order and shared dependency caches make those compilation samples unsuitable for comparative confidence.

The existing offline selector consumes all measured phases plus every process-wall gap. It requires at least three observations and the candidate's sum of phase maxima to beat the baseline's sum of minima by 5%. Unknown private host allocation sizes remain null; actual child-process RSS is reported separately. It selects ordinary execution in 27 of 32 cells, including all explicit-keep and zero-query cells. It never selects the old whole-query refresh control.

| Inline rows per input | Queries per edit | Portable restores | Held-out ordinary ms | Held-out graph ms | Graph / ordinary |
|---:|---:|:---:|---:|---:|---:|
| 1024 | 64 | no | 29.71 | 25.99 | 0.875 |
| 64 | 256 | no | 24.22 | 19.58 | 0.808 |
| 64 | 256 | yes | 22.24 | 18.29 | 0.822 |
| 1024 | 256 | no | 97.82 | 36.30 | 0.371 |
| 1024 | 256 | yes | 102.58 | 44.10 | 0.430 |

The broader losses matter: with explicit keeps at 1,024 rows and one query per edit, ordinary process medians are about 7 ms and the optional graph about 23 ms. With inline folds but zero queries, rebuilding private graph state and maintaining it adds work without a useful read. At high reuse, the optional graph can help; explicit keeps already provide better sharing on this example. No production default changes.

The graph still rescans each changed root to update its product of scalar nodes. General dynamic groups, materialized joins, selective per-key delta indexes and reuse across branches are open extensions. A universal singleton-shape match alone is not authority.

Artifacts: `graph-results-v1.json.gz`, `graph-reuse-results-v1.json.gz`, and `graph-selection-results-v1.json.gz`. Reproduce training with `graph_probe_v1.py` / `graph_probe.py --queries 0,256`, then `graph_selection_probe.py --training ...`. JSON binds source/compiler/worker/binary identities, schedule contexts and raw samples. These are local observed gains, not statistical confidence or extrapolation to other machines.
