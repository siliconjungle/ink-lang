# WebAssembly ABIs

Current native and Wasm builds use the same typed Rust state/pure emission.
The former pure C/Zig pointer ABI is retired. Rust/Cargo and the
`wasm32-unknown-unknown` target are required:

```sh
rustup target add wasm32-unknown-unknown
ink build examples/hello.ink --target wasm32 -o build/hello.wasm
```

The build retains generated Rust project/source and plan metadata beside the
module. Use the generated host adapters and shared value/wire ABI, rather than
assuming old `lang_fn_NAME` scalar exports or a borrowed raw-list pointer layout.
Compiled state modules have no WASI/JavaScript imports; standard WebAssembly
hosts instantiate them. The `lang_*` names below are retained ABI symbols and
are independent of the primary CLI name `ink`.

Browser application builds can explicitly select `--web-cpu wasm32` through
[build-app](applications.md). Complete GPU bundles use Rust/Wasm CPU state at
`manifest.cpu`; it is CPU execution, not GPU conformance. Exact integers,
float payloads, events, rollback and portable checkpoints retain the shared ABI.
Historical collection/state validation reports keep their original toolchains,
counts and scope; they are not fresh validation of the current build.

## Stateful modules: ABI version 1

`emit-state --wasm-abi` appends a small host interface to the same generated typed Rust state machine used by native applications. There is no AST interpreter inside the Wasm module. Compile the generated library for `wasm32-unknown-unknown`:

```sh
rustup target add wasm32-unknown-unknown
cargo build --locked --bin ink
target/debug/ink emit-state examples/inventory.ink --wasm-abi -o build/inventory-wasm
cargo build --release --lib --target wasm32-unknown-unknown --manifest-path build/inventory-wasm/Cargo.toml
```

The result is `build/inventory-wasm/target/wasm32-unknown-unknown/release/compiled_state.wasm`. Legacy `--maintenance`, `--bounded-totals` and storage-policy flags are removed.
Current [source-bound representations](database-representations.md) require
separate checked evidence; an ABI does not grant optimisation authority.

The module exports memory and the following functions, with no WASI or JavaScript imports. It is single-threaded. State and buffer handles occupy one monotonic, nonzero u32 identity space and are never reused. Passing the wrong kind of handle is rejected. This is a trusted-host interface: a host can directly overwrite linear memory, so it must access only its allocated buffers.

| Export | Arguments | Result |
| --- | --- | --- |
| `lang_abi_version` | none | u32, currently 1 |
| `lang_buffer_alloc` | byte length u32 | buffer handle, or 0 |
| `lang_buffer_ptr` | buffer handle | memory byte offset, or 0 |
| `lang_buffer_len` | buffer handle | byte length, or 0 |
| `lang_buffer_free` | buffer handle | 1 on success, 0 on failure |
| `lang_error` | none | buffer handle containing the last error as UTF-8, or 0 |
| `lang_init` | none | new state handle, or 0 |
| `lang_state_drop` | state handle | 1 on success, 0 on failure |
| `lang_restore` | buffer handle containing a portable snapshot | new state handle, or 0 |
| `lang_checkpoint` | state handle | buffer handle containing a portable snapshot, or 0 |
| `lang_invoke` | state handle, request buffer handle | response buffer handle, or 0 |
| `lang_events` | state handle | response buffer handle, or 0; reading does not remove events |
| `lang_acknowledge` | state handle, commit u64, event position u64 | 1 on success, 0 on failure |
| `lang_version` | state handle | u64; invalid handles return 0 and set the last error |

Buffer offsets and handles have different meanings. Inputs remain owned by the host until freed; outputs are new buffers that the host must free. A zero-length buffer is valid. Every export can allocate and grow memory, invalidating existing JavaScript views; recreate views after calls and copy outputs before freeing them. Read `lang_error` only after a failed export because successful calls do not clear the stored error.

`lang_invoke` accepts UTF-8 JSON `{"call":"restock","args":[KEY,AMOUNT]}`. JSON integers must remain exact. Fixed integer keys/arguments use numeric tokens; nominal IDs use their existing hexadecimal strings. Exact `Int` outcomes keep the native wire encoding `{"Int":"DECIMAL"}`. The success response is `{"ok":OUTCOME}`; an ABI/argument/execution error is `{"error":{"message":"TEXT","committed":false}}`. A source-level `Err` is an ordinary outcome with `committed:false`, not a host exception. Successful changes return their new version and ordered events. Queries return the current version without committing.

`runtime/hosts/state-wasm.mjs` is a browser/Node adapter using standard WebAssembly APIs. Its exact JSON codec encodes BigInt as numeric tokens and decodes integer tokens to BigInt. It rejects unsafe Number inputs; pass integers as BigInt. It preserves strings, including Unicode and escaped characters. For example:

```js
import {StatefulModule} from './runtime/hosts/state-wasm.mjs';
const module = await StatefulModule.instantiate(await (await fetch('/inventory.wasm')).arrayBuffer());
let state = module.create();
state.invoke('create', ['00000000000000000000000000000001', 'Part', 12n]);
state.invoke('restock', ['00000000000000000000000000000001', 8n]);
const checkpoint = state.snapshot();
state.dispose();
state = module.restore(checkpoint);
console.log(state.invoke('total', [])); // result: {Int: "20"}
state.acknowledge(state.version(), 0xffffffffffffffffn);
state.dispose();
```

### Bounds and failure semantics

An invocation request is limited to 4 MiB. Each buffer is limited to 64 MiB, live buffer bytes to 128 MiB, buffers to 256 and states to 128. Portable snapshots keep their existing 64 MiB / one-million-value / depth-128 limits and add a fixed 4,096-byte magnitude cap per exact integer. Layout generation has a shared 100,000-node expansion budget. These are interface accounting limits, not a bound on all state allocations or process memory. Native/Wasm execution still has no fuel limit. The host adapter rejects deeply nested JSON and integer values supplied as inexact Numbers.

The ABI reserves an output slot and enough byte accounting capacity before invoking a change. Failure to reserve returns 0 before execution. With no host imports or re-entrancy, the reservation survives until the response is installed. If a response exceeds 64 MiB, it is replaced by a small error carrying the actual `committed` flag; a successful change can therefore report a response-size error after commit. Allocation failure or a Wasm trap can interrupt execution. The adapter then refuses further calls to that instance; recovery requires a fresh instance and a saved checkpoint. It does not claim a trap preserves the interrupted in-memory state or provides durable exactly-once recovery.

Portable snapshots have identical bytes across the reference interpreter, native executables and Wasm implementations of the same program. Physical caches are rebuilt on restore. The format preserves commit version and pending outbox entries. It is a checkpoint protocol, not a storage adapter, write-ahead log or schema migration mechanism.

### Historical reproduction and evidence

`python3 bench/state-wasm.py` builds five implementations: inventory scanning/maintenance and u64-key scanning/maintenance/bounded u128 maintenance. It produces independent reference fixtures, runs native continuation, restores those checkpoints in a different Wasm implementation of the same program, compares every subsequent outcome and full snapshot bytes, acknowledges pending events, and returns a Wasm checkpoint to another native implementation for more future calls. The generated fixtures require nontrivial pending outboxes and acknowledgement that retains the newest event; operation and key selection use distinct bits of the deterministic generator.

`reports/state-wasm-phase1` archives generated sources, Cargo locks, binaries, fixtures, commands, hashes, toolchains and observations. Node/V8 checks 23,794 call outcomes across the five Wasm modules; the native transfer steps check 2,526 outcomes. The shared verifier also exercises malformed requests, wrong-program and corrupt snapshots, disposed/stale handles, count/byte limits, memory growth, exact u64 keys, commit counters above 2^53 and 2^63, u64 commit exhaustion with rollback, and refusal to reuse a trapped instance. The 34 JSON-codec checks are additional.

Serve this repository on localhost and open `bench/state-wasm.html` to run the same Wasm checks in a browser. `browser-validation.json` and `browser.png` record an actual Chromium 155 run with all five implementations passing. A browser result is observed through the browser UI, not inferred from Node. These are functional checks; this phase makes no Wasm performance ranking or formal machine-code correctness claim. The synchronous JSON interface is a bootstrap interface and its encoding cost matters for future benchmarks.
