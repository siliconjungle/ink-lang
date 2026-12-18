# Running untrusted Ink packages

Use an Ink build with the trusted compiler guest bundled. The package contains
source only. The native host never invokes a system compiler on a downloaded
archive. Parsing, dependency checks, linking, type and effect checking,
initialization, restore and execution all run inside one metered WebAssembly
instance. Only the prebuilt guest is a Wasm module. Ordinary development
commands, the filesystem loader and generated native code remain trusted paths.

For browsers and Node, use the [worker SDK](web-sandbox.md). It runs the
same compiler guest, policy checks and signed catalog verifier.
Desktop hosts can use a [restricted pool](desktop-sandbox.md#restricted-worker-pool)
to require OS restrictions, cap workers, memory reservations, elapsed time,
exchanges and traffic per user and across users, and recover after child failure.
Use [package composition](composition.md) for a typed plan involving
multiple independently authorized sandboxes and one host decision.

For [signed releases](package-registry.md), append
`--source SOURCE --trust TRUST.json --cache CACHE` to inspect, compose, run,
replay or bench. The host verifies the same immutable input bytes before starting the
guest. Explicit `--offline` can replace the source while the cached catalog
is fresh. A valid signature cannot increase the permissions in a host policy.

## Build and try it

~~~sh
rustup target add wasm32-unknown-unknown
cargo build --locked --release --features bundled-sandbox
export PATH="$PWD/target/release:$PATH"
ink sandbox status
mkdir -p build
ink package pack examples/packages/counter -o build/counter.inkpkg
ink sandbox inspect build/counter.inkpkg
ink sandbox run build/counter.inkpkg examples/packages/counter/host-policy.json \
  examples/packages/counter/calls.json --state build/counter.save --record build/run.json
ink sandbox replay build/counter.inkpkg examples/packages/counter/host-policy.json build/run.json
ink sandbox bench build/counter.inkpkg examples/packages/counter/host-policy.json \
  examples/packages/counter/calls.json --repeat 25
~~~

A normal build auto-detects the installed Wasm standard library. The explicit
feature makes absence a build failure. INK_SKIP_SANDBOX_BUILD=1 is for building
a development compiler without the guest. Such a compiler rejects sandbox
execution. Builders should use a trusted recursive checkout, Cargo config and
toolchain. The build script invokes locked offline Cargo in the separate
sandbox/guest workspace only on trusted distribution sources.

## Host contract

* Supply a host-owned policy and an expected canonical archive SHA-256. Inspect
  can display requirements but never grants them. The example policy allows
  only two named entries. Checked transitive reads, writes and event emissions
  must be subsets of the requested entry's grant. A missing grant fails.
* Keep policy, state, record and output paths outside the package's control.
  The guest has no imports. No direct host callbacks, arbitrary host memory,
  filesystem, network, processes, clocks, native plugin loading or WASI are
  supplied. No path, shell command or asset reference in returned data is
  implicitly executed. Use trusted host code to interpret allowed events.
* Validate the domain of every event. The built-in policy checks exact channels,
  payload bytes and inclusive integer ranges at JSON pointers. Use
  Session::invoke_validated for additional ownership, rate, resource and
  authorization checks. Predicates must be side-effect-free. The VM checks
  action arguments and result types. A host must validate any returned value
  again before using it for a privileged operation.
* A change proposes detached events and a checked portable checkpoint. Only
  after all checks succeed does the host commit them together. If evaluation
  traps or a predicate rejects, discard that VM. Rebuild from the previous
  checkpoint if needed. Normal Ink Err exits keep their source rollback
  behavior. Consecutive execution faults disable a session. Explicit recovery
  checks the same archive identity and restores the last accepted checkpoint.
  A host validator should return an error for a rejected proposal. With Rust
  panic unwinding enabled, a validator panic also discards the candidate,
  counts toward disabling and continues unwinding in the host. Hosts built
  with panic abort cannot recover from a trusted host panic.
* For asynchronous host review, use `let (ticket, preview) =
  session.propose(entry, args)?`. Review the whole result and ordered events
  without delivering anything. Finish with `session.accept(ticket)?` or
  `session.reject(ticket)?`. Each ticket is private to one session and works
  once. While waiting, `save()` remains at the last accepted state. A second
  call, restore, recovery or acknowledgement fails. Rejections count as
  faults. Disabling the session discards the proposal. Use a host deadline.
* Persist the host save before delivering effects. The pending event list
  survives recovery. Use the instance identity, commit and event position as
  an idempotency key and acknowledge only after successful delivery. Retain
  acknowledgements durably. External side effects already performed cannot
  be rolled back. The CLI publishes its state file at the end of a successful
  batch. A recording and a save are two separate files.
* Recordings bind the guest, canonical archive, policy, initial state, input,
  results, events and post-call save hashes. Replay fails at the first differing
  observation. Meter readings are diagnostics. They do not determine equality.

## Resource limits and threat model

The host uses Wasmi with eager translation, an empty linker and separate
compilation and invocation fuel. Engine value-stack and recursion limits
supplement the memory, table and instance limiter. The guest charges each
allocation request, including reallocation, with no refund. Output, pending
event count, payload sizes, source bytes and state have independent caps.
See ink sandbox status for the build defaults. Calls require explicit host
scheduling. Also bound the number of concurrent sessions, work per user and
aggregate wall time at the embedding boundary. Fuel units are specific to the
bundled runtime. Linear memory is only one part of process memory.

This isolates guest source from platform capabilities. It does not authenticate
authors, verify an application-level rule, prevent disclosure of data the host
hands to a package, or protect against a vulnerability in the trusted engine,
compiler or platform. Do not share secrets through input, grants or logs.
Authenticate the outer save and the package catalog when tampering matters.
Evaluate high-risk deployments with process isolation, fuzzing, dependency
review and independent security testing. Do not use plain browser Wasm
instantiation as a replacement for the metered host.

The guest and the host interface live in this distribution. See the
[WebAssembly security model](https://webassembly.org/docs/security/),
[Wasmi configuration](https://docs.rs/wasmi/latest/wasmi/struct.Config.html)
and [resource limiter](https://docs.rs/wasmi/latest/wasmi/struct.StoreLimitsBuilder.html).
The locked implementation is authoritative for the selected version.

## Reproduce the measurements

Run python3 tools/bench_sandbox.py OLD_INK NEW_INK to alternate processes.
The script reports startup, pure calls, changes, allocation requests, fuel and
linear memory separately. It rejects differing final save hashes. The included
counter is intentionally small. Performance does not generalize to other programs.

For lexical work, run `python3 tools/bench_bindings.py OLD_INK NEW_INK`.
Each compiler receives the same package bytes, input and limits. The script
checks pure results and save hashes before measuring five alternating
sessions of 21 calls. Use `--bindings 32 40 48` with a current build to
check the longer outer sequences. A rejected program stops the comparison.
`tools/bench_generation.py OLD_INK NEW_INK` measures the weighted generator
with list operations, captured callbacks and independent streams.

The interpreter computes which variables a sequence of bindings needs in one
backwards pass. It still evaluates initializers in order and charges for each
captured value. Ink evaluation fuel and the sandbox's Wasm fuel are different
quantities. Replaying an old recording requires its pinned guest digest.
An upgrade of the guest can change Wasm fuel and allocation counts even
when the source, pure results and saves are identical.
