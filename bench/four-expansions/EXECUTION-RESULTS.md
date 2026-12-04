# Complete CPU execution recording and held-out choices

This acquisition connects the runtime's explicit region recorder to the existing
offline selector. It does not introduce runtime profitability probes. All
requested pure sessions run once; every result is checked against independent
membership. Train and held-out processes use distinct random-key seeds from the
same declared distribution. Selection sees five training processes per strategy;
three held-out processes are retained separately. Four strategies and eight
workload/boundary cells yield 256 fresh processes.

Prepared lifetimes explicitly exclude source checking/compilation. Cold lifetimes
measure actual source checks and actual complete bundle builds, including their
subprocess startup. Both include module setup, ordinary capture, complete calls
with intermediate conversions, owned output materialization, cleanup and all
time between measured regions. The recorder exports those gaps as a separately
priced recording/dispatch overhead rather than zero. Region sums equal each
complete elapsed observation exactly. Collection overhead is visible, so these
are instrumented acquisition costs, not interchangeable with uninstrumented
session timings.

The existing selector applies its empirical sample-extrema guard and a 5% minimum
gain. Complete schedules, allocation lifetimes, preparation boundary, actual
artifact/driver/compiler identities, target and workload bind observations.
Costs from different horizons are not extrapolated. In the separate-library
constraint, held-out selected/baseline ratios are:

| Words / calls | Prepared selection / ratio | Cold selection / ratio |
|---|---|---|
| 64 / 32 | object / 1.000 | object / 1.000 |
| 16,384 / 1 | object / 1.000 | object / 1.000 |
| 16,384 / 32 | checked links / 0.472 | checked links / 0.823 |
| 16,384 / 1,024 | checked links / 0.048 | checked links / 0.169 |

The existing whole-source strategy wins the unconstrained comparison in every
cell. Keeping it as a control prevents mistaking separate-library reuse for a
replacement of Ink's existing source linking. A deliberately removed output-phase
price forces baseline retention in each otherwise selected pair. Policy tests
also cover changed lifetimes/scopes, incomplete elapsed boundaries, unknown
memory, missing prices and insufficient sample counts.

Private JavaScript carrier sizes remain null in schedules; they cannot satisfy a
declared host-buffer limit. Prepared RSS measures the Node process including the
oracle, module cache and profiler. Cold memory stays null because Node's own RSS
does not include compiler-child memory. There is no new device/resident pipeline
measurement here. Existing GPU dispatch/transfer/residency integration remains
separate work; these CPU observations cannot price it.

Raw phase observations, complete regions, target provenance, source/artifact
fingerprints, training receipts and held-out sessions are in
`execution-results.json`. No production default or semantic authority is granted
by the recorded choices. Reproduce after the value-link acquisition:

```sh
python3 bench/four-expansions/execution_probe.py \
  --compiler target/release/ink --base .runtime/value-links-reproduction \
  --output .runtime/execution-reproduction
```

## Recheck with coherent independently pinned packages

The same 256-process acquisition was repeated after coherent package pinning and
fresh standalone core validation. Cold/prepared choices remain identical. The
16K / 32-call held-out ratios are 0.488 prepared and 0.818 cold; the
1,024-call ratios are 0.045 and 0.17. Raw recheck observations and exact updated
compiler/driver/artifact fingerprints are in `execution-results-v2.json.gz`. These
remain CPU-only observations under the same explicit boundary limitations.
