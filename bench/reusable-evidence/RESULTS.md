# Reusable evidence and query discovery

Exact-cohort reuse reduced median complete evidence-refresh time from **113.84 s
to 4.78 s** in this development module (95.8%, about 23.8×). Source reference
evaluation, complete proof admission, emission, full output/input-mutation
validation and guarded selection still ran. This is planning latency, not an
application runtime speedup.

| Fresh acquisition processes | Reused-cohort processes |
| ---: | ---: |
| 113.84 s | 4.74 s |
| 113.10 s | 4.78 s |
| 115.33 s | 5.96 s |

Each entry is a fresh Python process. Fresh acquisition measures eight admitted
JavaScript artifacts in three fresh Node processes, over 48 phases and eleven
paired rounds (1,152 rows). Reuse retains that entire original timing cohort and
runs fresh complete validation in another Node process. The reused decisions and
raw timing rows exactly match the first acquisition. Baseline/candidate samples
are never pooled from different acquisitions.

The order was fresh acquisition, reuse, cache off, reuse, cache off, reuse. The
compiler and source assets were prepared before the measured boundary. Results
include interpreter oracles, all plan checking, emission, acquisition/revalidation
and selection, plus Python process startup. They exclude initial search, compiler
build and source-asset preparation. This was a shared macOS host with warm
filesystem state; three observations do not establish a general latency bound.

Every fresh acquisition retained ordinary application execution: alternatives
had measured phase regressions. Reuse preserved that rejection. A separate,
cache-disabled workload with disjoint normalized typed inputs also retained the
fixed baseline; it did not rank new alternatives. This is not held-out evidence
of an alternative's runtime gain.

## Query discovery

The four-query module combines integer filter/map/reduction, early termination,
and two ordered F32 map stages. Existing unmodified generic producers and the
existing `semantic_laws.examples()` catalogue supply all laws.

| Discovery mode | Candidates | Outer proof attempts | Wall time | Stop |
| --- | ---: | ---: | ---: | --- |
| Ordinary modular prefixes | 11 | 14 / 16 | 30.52 s | time |
| Independent query alternatives | 15 | 16 / 16 | 30.47 s | proof attempts |

Both used the same 30-second outer search and sixteen-attempt limit. Standalone
query alternatives replay against original source; a reserved replay check comes
from the existing shared semantic budget. These are development-source search
observations, not a runtime improvement or exhaustive applicability result.
The frozen full-catalogue corpus remains a separate CI evaluation.

## Reproduction and trust

Run from the distribution with its exact pinned package sources and required
source-authoring assets available:

```sh
PYTHONPATH=planner:knowledge python3 bench/reusable-evidence/discover.py \
  --compiler target/debug/ink --output build/reusable-evidence-discovery
PYTHONPATH=planner:knowledge python3 bench/reusable-evidence/run.py \
  --compiler target/debug/ink \
  --discovery build/reusable-evidence-discovery/independent \
  --output build/reusable-evidence-acquisition
```

`results.json.gz` preserves every raw acquisition, context, decision and exact
measured proof package. `provenance.json` binds source, compiler/package scopes
and compressed bytes. Search ordering and performance can vary; the archived
packages permit replay of this exact candidate set. Do not pool these timings
with another artifact, engine, host or input scope. Mathematical checks and these
tests do not prove emitted target code correct.
