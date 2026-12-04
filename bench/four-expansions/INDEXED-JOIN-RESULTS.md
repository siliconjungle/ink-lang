# Private row index results

The indexed candidate beats ordinary native execution in the measured larger,
querying keep workloads. A generic scan-based delta implementation lost badly and
is rejected for performance. The candidate remains explicit; these development
fixtures do not establish a general default or cross-application improvement.

Both strategies execute the same arbitrary pair expression over two mutable row
tables, with dynamic keys including `2^63` and `2^64-1`, duplicate join keys,
zero-valued present rows, changing filters/groups, asymmetric identity terms,
both-input changes and cancellations. Complete results, committed events and
final portable checkpoint hashes match the independently evaluated source.

`indexed_join_probe.py` acquires fresh native binaries and complete process times,
then uses the existing planner's full-schedule importer/ranker. Each cell has five
training processes and five fresh held-out processes over the same five
predeclared source-oracle traces. These are held-out timing trials on development
workloads. Old interpreter fixtures are reused by exact source, input, trace and
oracle hashes; old performance samples never enter training or held-out results.
Sixteen cells cover two source variants, 64/256 rows per table, zero/one requested
query per edit and restore enabled/disabled, with 32 mixed edits per lifetime.
The no-query cases still contain source-authored intermediate queries in `both`.

The scope is prepared/resumed execution: process startup, owned input loading,
restore/index construction, all calls and output hashing, rollback,
acknowledgement, optional further restores, final checkpoint and state drop.
Remaining process wall is charged as overhead. Actual process RSS high-water is
reported; private allocation lifetimes remain unknown. Checking/compilation are
outside this explicitly prepared interval and separately recorded. There are no
runtime probes or asymptotic-selection exceptions.

| Existing keep, 256 rows/table, one query/edit | Round 1 held-out ordinary → indexed | Round 2 ratio |
| --- | ---: | ---: |
| Without periodic restore | 9.80 → 7.77 ms | 0.782 |
| With periodic restore | 11.52 → 9.46 ms | 0.829 |

Round 1 ratios are 0.793 and 0.821. Both cells pass the training-only 5% extrema
guard in both rounds. The second round reuses the exact first-round binaries and
acquires all new training/held-out timings. Small and zero-query cells retain the
ordinary strategy. The inline source variant is less stable: round 1 selected
one cell whose held-out gain was only 2.7%; round 2 selected both larger querying
cells with 15.5–20.6% held-out gains. Keep that uncertainty visible.

The indexed executable is 746,832 bytes versus 723,408 for ordinary keep execution
(about 3.2% larger). First-round RSS medians in the two keep cells are approximately
2.51/2.67 MB indexed versus 2.52/2.74 MB ordinary. This process-level measurement
cannot establish an allocation-lifetime improvement or extrapolate to larger
indexes. Candidate discovery/checking took 6.4–8.1 seconds; emission with proof
replay took 5.7–7.0 seconds; native builds took 6.6–7.6 seconds. Build timings are
single, ordered acquisitions with compiler-cache effects, so they do not support
cold-build selection. All raw samples, allocation disclosures, costs, model scopes,
artifact hashes and decisions are in the lossless `indexed-join-results-v*.json.gz`
archives; `indexed-join-acquisitions.json` binds compressed and original bytes.

The older generic join acquisition used five fresh processes per strategy in
sixteen cells, with ordinary native execution and a full-refresh representation
as controls. It lost all cells. For the inline 256-row, one-query, no-periodic-
restore case, ordinary execution took about 7 ms versus 179 ms for the generic
join graph. `two-root-join-results-v1.json.gz` retains that negative evidence.
The indexed mechanism is separate and its timings are not pooled with that run.

The fixture's two source variants are development programs used while authoring
this mechanism. Frozen planning-corpus evaluation reports a separate applicability/
selection funnel; it must not be presented as independent evidence for these
join speedups. JavaScript correctness is checked but no JavaScript speedup is
claimed here. Mathematical correspondence does not prove emitted Rust, JavaScript,
Wasm, codecs or machine code correct.


A further run fixes the round-2 selected policies and checks three **different**
edit traces per cell (seeds 105729–105731). All 48 new source-interpreter histories
and 96 fresh native lifetimes agree on complete outputs, events and checkpoint
hashes. The selected keep cells retain 16.5–20.8% total-process gains; the selected
inline cells retain 16.9–22.4% gains. No held-out result chooses an alternative.
`indexed_join_holdout_probe.py` and
`indexed-join-independent-heldout-v1.json.gz` preserve that separate check.
These remain development workload cells, distinct from the frozen corpus.

Emission from the coherent packages produces byte-identical keep-candidate Rust
application code, ABI/wire contracts, Cargo manifest and build script to the
measured candidate. This is a reproducibility check; it does not establish
backend or target-code correctness.
