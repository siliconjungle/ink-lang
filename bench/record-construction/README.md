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
