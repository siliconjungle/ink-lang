# Record construction frontend benchmark

This measures parsing, bounded surface elaboration, core checking and core
serialization. Reading source, dependency preparation, Cargo and the final
canonical-core roundtrip are outside the timer. It measures compiler execution;
it makes no game or application performance claim.

The retained macOS ARM64 observation uses Rust 1.100.0, default release
optimization, no LTO override, disabled debug/incremental output, one warmup and
five samples per implementation, alternating their order. The 700-function median
fell from 94.93 ms to 76.84 ms (19.1%); the 1,400-function median fell from 192.92 ms
to 159.09 ms (17.5%). Complete emitted core bytes match before/after for these
workloads and the 2,000-function control. The 2,100-function workload previously
exhausted the 200,000-step elaboration budget and now checks within that same
budget. Source, depth, instance and executable-image limits are unchanged.

The observations and their exact scope are in [macos-arm64.json](macos-arm64.json).
The before core is the committed distribution
`a82313dd1a40f0c2edad2111f2906dc7fca369df`; applying
[record-projections.patch](record-projections.patch) to that tree reconstructs the
measured after compiler. The added regression test is not in the timed program.
The unchanged Rust driver is [main.rs](main.rs). Keep both toolchains, dependency
locks and build flags identical when comparing checkouts.

```sh
python3 bench/record-construction/source.py --functions 700 -o /tmp/ink-records.ink
# Prepare/build before collecting samples; Cargo is not a measured interval.
CARGO_INCREMENTAL=0 cargo build --release --locked --manifest-path bench/record-construction/Cargo.toml
bench/record-construction/target/release/ink-record-construction-bench /tmp/ink-records.ink
```

The repository's local Cargo wrapper may be selected in place of `cargo`.
Compare complete result hashes as well as timings. A resource rejection is
recorded as a rejection, never as a completed compilation or a performance win.

## Prepared field summaries

A second measurement compares core `b49e8b9a3690811540c187af5af4dcaa446fa140`
to `ae423b7745a9cc683e1cee85e200130acfc08254`. Prepared record construction
reuses the concrete projection summary and advances unused historical private
names without allocating them. The 200,000-step elaboration, nesting and final
core bounds remain unchanged. All four checked workloads retain identical core
bytes; the 2,300-function control rejects at the same final structure bound.

| Functions | Before median | After median | Change |
| --- | --- | --- | --- |
| 700 | 166.71 ms | 89.93 ms | -46.1% |
| 1,400 | 331.05 ms | 180.49 ms | -45.5% |

The unchanged driver and `source.py` reconstruct these inputs. Build the driver
against each exact standalone core package, with one warmup and five alternating
paired samples per case. Both builds used standard Cargo release settings, Rust
1.100.0, disabled debug/incremental output and two build jobs. Other goal work
continued during collection; no worker was paused or killed. These are local
compiler observations, not an isolated-system guarantee or game/FPS measurement.

[Complete paired observations and input identities](prepared-summaries-macos-arm64.json)
include the original 2,000/2,100 controls and the rejecting 2,300 control. The
64-call record preparation comparison separately checks raw F32 words, reserved
name collisions, action order, affine fields, rollback and portable restores on
reference, native, JavaScript and actual Rust Wasm.
