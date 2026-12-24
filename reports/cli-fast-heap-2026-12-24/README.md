# CLI allocation: a size-class heap for ordinary commands

24 December 2026. One shared two-core host; see [limits](#limits).

## Question

Blood and Rattle both treat the edit-to-verdict loop as a product feature. Do
their loop-speed techniques have anything to win in Ink's CLI today, and if so
which one survives a paired measurement against the current build?

## What was read

| Project | Revision | Technique | Portable to Ink now? |
| --- | --- | --- | --- |
| Blood (`anomalyco/blood`, MIT) | `cb83fdd` | Per-definition query store with signature/body facets and early cutoff (`compiler/query`, `compiler/store_v2`) | No measured need: see profile |
| Blood | `cb83fdd` | Test selection by reverse reachability and cached verdicts (`compiler/query/reach.blood`) | No measured need: both `.test.ink` suites finish in under 40 ms |
| Blood | `cb83fdd` | Own slab and arena runtime allocator, allocation counts as a regression gate (`std/rt`, `docs/guide/perf.md`) | Yes: the profile below is allocation-bound |
| Rattle (`anthropics/rattle`, Apache-2.0) | `3237c14` | Export files that change only when reachable bodies change (`compiler/cli/rattle/src/build`) | Same cutoff idea; no measured need |
| Rattle | `3237c14` | Baseline, dev and O3 code generators behind one ABI (`compiler/backend`) | Multi-repository change; not attempted |
| Rattle | `3237c14` | Skips teardown before process exit (`build/incremental.rt`) | Subsumed: frees are no longer a leading cost |

No source was copied from either project. The change uses the published
`mimalloc` crate.

## Profile of the baseline

Distribution `dd36b7c1`, release profile, largest example
`examples/crdts/persistent_causal_batches_tail_cursor.ink`.

* `ink check SOURCE --json`: 98 ms. Checking every `.ink` under `examples`,
  `knowledge/libraries` and `stdlib` (621 files) takes 19.4 s in total; no file
  exceeds 100 ms. The front end is not the slow part of the loop.
* `ink build --target javascript`: 470 ms and 8.72 million allocations.
  Callgrind attributes about 38% of 5.65 billion instructions to glibc
  `malloc`/`free` and their helpers.
* After allocation, the next costs are string comparison under
  `BTreeMap<String, String>::get` called from `ink_core::check::infer_inner`
  (about 1.5 million lookups), SHA-256 and `Type::clone`. Those are in core
  and are not changed here.

## Candidates

| Candidate | Result | Decision |
| --- | --- | --- |
| glibc tuning only (`trim_threshold`, `top_pad`, `mmap_threshold`, larger tcache), no new dependency | check 1.05×, JavaScript build 1.09×, `ink targets` 0.96× | Rejected: small, and a regression on the longest command |
| mimalloc for every process | check 1.25×, JavaScript build 1.41×, `ink targets` 1.53× | Rejected as written: `ink sandbox doctor` fails with "native isolation unavailable or incompatible worker". The isolated worker lowers `RLIMIT_AS` to its memory limit and checks its initial image; mimalloc's virtual reservations do not fit that contract |
| mimalloc for ordinary commands only, System for isolated workers | Table below | Adopted |

## Adopted change

`WorkerHeap` learns whether it is an isolated worker only inside `main`, after
the Rust runtime and argument collection have allocated. Those early blocks now
come from a 64 KiB static reserve that is never reused and never handed to an
allocator. `prepare_cli` then chooses once:

* an isolated worker, and any refused start, keeps System, so its metering,
  address-space limit and seccomp profile see the same allocator as before;
* an ordinary command uses mimalloc and skips the accounting calls that an
  unmetered heap would answer without changing anything.

A start that needs more than the reserve before the choice settles on System.
The `fast-heap` feature is on by default. Wasm builds and builds without the
feature compile the previous System-only store.

## Paired result

Fifteen alternating pairs per workload after one warm-up, same host, fresh
process per run. Baseline against itself varies by at most 1%.

| Workload | Baseline median, ms | Fast heap median, ms | Ratio | Baseline peak RSS, MB | Fast heap peak RSS, MB |
| --- | ---: | ---: | ---: | ---: | ---: |
| `check` largest example | 98.3 | 76.7 | 1.28× | 22.2 | 47.5 |
| `check` `examples/json/main.ink` | 3.6 | 3.6 | 0.99× | 12.2 | 18.6 |
| `emit-mir` largest example | 132.9 | 107.2 | 1.24× | 27.2 | 62.6 |
| `build --target javascript` largest example | 469.9 | 335.5 | 1.40× | 61.0 | 91.0 |
| `build --target javascript` JSON example | 34.3 | 25.0 | 1.37× | 24.6 | 38.4 |
| `targets` largest example | 1958.5 | 1286.1 | 1.52× | 67.5 | 82.0 |
| `test .` | 33.0 | 32.3 | 1.02× | 13.1 | 19.4 |

Whole corpus, one pass per binary over the same 621 files:

| Command | Baseline total, s | Fast heap total, s | Ratio | Differing results |
| --- | ---: | ---: | ---: | ---: |
| `check --json` | 19.35 | 15.51 | 1.25× | 0 |
| `build --target javascript` | 114.00 | 80.76 | 1.41× | 0 |
| `emit-mir` | 27.30 | 22.17 | 1.23× | 0 |

"Differing results" compares exit status, standard output, standard error and
the written artifact. The 58 files that fail (libraries that are not standalone
programs) fail identically.

Instruction counts for the JavaScript build of the largest example fall from
5.65 to 4.10 billion (1.38×).

## Adverse results and costs

* Peak resident memory rises by 6 to 35 MB per command.
* Commands that finish in a few milliseconds do not improve.
* A new native dependency: `mimalloc` 0.1.52 and `libmimalloc-sys` 0.1.49,
  compiled with the host C compiler. `cc` was already in the lock file.
* The first, simpler implementation of the adopted design was 3 to 5% slower
  than unconditional mimalloc because the metering wrapper kept a stack frame
  on the unmetered path. The final version tail-calls the allocator and
  measures within 2.5% of the unconditional prototype.

## Validation

* Six new unit tests cover reserve blocks before and after each choice,
  growth out of the reserve, reserve exhaustion, permanence of the first
  choice, which arguments select which allocator, and concurrent reserve
  claims. The three existing metering tests pass unchanged, with and without
  the feature.
* `ink sandbox doctor` reaches the same point as the baseline binary on this
  host (the worker enters isolation and reports its banner).
* `development`, `modules`, `packages`, `package_registry`, `checked_emission`
  and `contract_fixtures` pass. `hardening` passes 53 tests and fails the same
  five as the unmodified baseline here, and `distribution` fails one; all six
  need knowledge files that the small source checkout omits.

## Limits

* One two-core shared virtual machine (Linux 6.18, Intel Xeon 2.3 GHz, glibc
  2.39, rustc 1.97.0). No macOS, Windows or ARM measurement.
* This host preloads an allocation shim that the baseline pays for and
  mimalloc bypasses. Callgrind attributes 2.9% of baseline instructions to it;
  excluding it, the instruction ratio is 1.34×.
* The bundled sandbox guest could not be built here, because the Wasm standard
  library was not installable, so `tests/sandbox.rs` did not run locally. CI is
  the first complete run of the isolated worker with this change.
* Wall-clock improvement of compiler commands only. Generated programs, the
  planner, proofs and selection are unchanged, and no claim is made about them.

## Reproduce

```sh
# Build dd36b7c1 with its pinned submodules in a second checkout, ../ink-baseline,
# and this revision here, both with: cargo build --release --locked
python3 reports/cli-fast-heap-2026-12-24/bench.py 15 \
  base=$PWD/../ink-baseline/target/release/ink fast=$PWD/target/release/ink
python3 reports/cli-fast-heap-2026-12-24/equivalence.py \
  ../ink-baseline/target/release/ink target/release/ink check js mir
```

`paired-final.json` holds every sample of the adopted comparison.
`paired-glibc-tuning.json` and `paired-unconditional-prototype.json` hold the
two rejected candidates.
