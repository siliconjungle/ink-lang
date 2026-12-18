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
For desktop CLI use, [request OS isolation](desktop-sandbox.md#require-a-worker-from-the-cli)
with `--isolated` on inspect, run, replay, bench, plan, compose and generate.
No switch grants a package any extra rights.
Use [package composition](composition.md) for a typed plan involving
multiple independently authorized sandboxes and one host decision.

For [signed releases](package-registry.md), append
`--source SOURCE --trust TRUST.json --cache CACHE` to inspect, compose, run,
replay or bench. The host verifies the same immutable input bytes before starting the
guest and again before returning results. A change of catalog requires a
fresh invocation. Explicit `--offline` can replace the source while the
cached catalog is fresh. A valid signature cannot increase the permissions in a host policy.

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

## Share a trusted compiler across release targets

Mod authors publish source. A release builder can supply one compiler
image to every trusted host, including the [browser SDK](web-sandbox.md).
This matters for fuel, allocation accounting and replay. Independent hosts
can produce different Wasm even with the same Rust version.

On a trusted source builder, first build the CLI from the locked checkout
as above. Export to a fresh file. The command checks the embedded Wasm and
its import list, and refuses an existing destination.

~~~sh
ink sandbox export-guest -o build/guest.wasm > build/guest.json
ink sandbox status
~~~

Keep the `release_pin` in authenticated release configuration. Transfer
`guest.wasm` by any appropriate mechanism. On the receiving build machine
use the same source bytes and supply the pin independently of the download.
In this example `APPROVED_PIN` is the trusted release value.

~~~sh
INK_BUILD_GUEST_FILE="$PWD/build/guest.wasm" INK_BUILD_GUEST_PIN="$APPROVED_PIN" \
  cargo build --locked --release --features bundled-sandbox --bin ink
INK_BUILD_GUEST_FILE="$PWD/build/guest.wasm" INK_BUILD_GUEST_PIN="$APPROVED_PIN" \
  python3 tools/build_web_sandbox.py build/pinned-sdk
node tools/verify_web_sandbox.mjs target/release/ink build/pinned-sdk
~~~

The same two variables work with an installer build from source. Leave
them unset for `--binary` copies and `--data-only` builds. Native release
builds with a pin can omit the Wasm Rust target. The SDK still needs it
to compile its outer worker. The image is compiled into the host. Setting
these variables when running the CLI cannot replace it.

The raw `guest_sha256` identifies the executable recorded in traces.
The separate `release_pin` binds the exact Wasm bytes to a versioned
fingerprint of guest inputs. Those include the core, package and module
loaders, protocol, guest manifests and lockfile, and each embedded standard
module. See [the build-time encoding](../sandbox/release_guest.rs).
Use identical source line endings. A one-sided configuration, relative
file path, oversized image, malformed pin, source mismatch or byte mismatch
stops the build. There is no fallback to a fresh guest on mismatch.

The builder and toolchain remain trusted. A digest from the same untrusted
source as the bytes provides no publisher authentication. Approve the
pin through your own release process and never read it from an extension.
The pin cannot verify how a builder obtained those bytes. Authenticate
the complete host separately, keep the interpreter version and policy
aligned, and compare the actual execution receipts before rollout.

With a single approved image, the macOS and Linux ARM64 CLIs produced
byte-identical packages, inspection reports, recordings, usage and saves
for the counter, fill and linked examples where applicable. Linux replayed
the Mac traces. The fill call used 11,180,402 fuel units and returned
the same 222-byte save. The other saves were 864 and 1,112 bytes. A
cross-linked Windows x64 CLI contained the same image. Windows execution
still needs validation on a suitable host.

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
  batch. Give the CLI exclusive use of a directory under host control.
  Saves and recordings need separate regular files. A missing save starts
  a new session. An empty or malformed save is an error. Both files are
  staged before publication. A failed call, failed replay or revocation
  leaves both previous files intact. Each replacement is atomic on its
  own. A crash or disk error between renames can leave just the newer
  recording. Use the embedding API with a storage transaction for atomic
  publication across multiple records.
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

## What to keep across a compiler upgrade

| Item | Upgrade check |
| --- | --- |
| Package archive | Recheck the exact archive, public API, trust, requested effects and grants. An unchanged API does not authorize new bytes. |
| Save | Restore a copy against its package and program identities. Test a continuation, including pending events, with external delivery disabled before promoting it. Use [portable records](portable-data.md) and explicit migrations for changed schemas. |
| Execution recording | Keep the original package, policy and compiler guest together. A changed guest cannot replay that trace. Record a fresh run after validating the upgrade. |
| Generated field | Keep the seed and authored inputs separately. [Rebuild the field](generation.md#upgrading-the-compiler-or-a-generation-algorithm) if the graph identity changes. |

Do not edit identity fields to force an old checkpoint to load. Check
`ink sandbox status` for the compiler guest digest and release pin. Keep
the previous save and toolchain available until the new copy passes review.
