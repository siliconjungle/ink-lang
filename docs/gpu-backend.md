# GPU builds and compiled CPU fallback

Ink emits eligible pure computation as WGSL for browser WebGPU and native wgpu.
The complete module also has compiled CPU implementations for state, unsupported
capabilities, explicit CPU calls and device failure. Current fallback uses typed
Rust/native or Rust/Wasm. The former C/Zig path is retired; its old measurements
remain historical evidence of their recorded revisions.

See [pure compute](gpu-compute.md) for collection/device capabilities. Raster
work uses [typed graphics](graphics-source.md) and [render frames](render-frames.md).
General WebGL2 execution of arbitrary compute is not provided.

## Build

```sh
cargo build --release --locked --bin ink
rustup target add wasm32-unknown-unknown
target/release/ink build examples/gpu.ink --target webgpu -o build/gpu
```

`--target gpu` is an alias. The bundle contains source identities, a manifest
with per-function GPU eligibility/fallback reasons, JavaScript source, compiled
Rust/Wasm CPU state, eligible shaders and a standalone native wgpu project.
Read `manifest.cpu` for the CPU Wasm path; do not assume the retired fixed
`cpu.wasm` filename. Dependencies retain their own pins and locks.

Core builds independently; the full distribution needs its pinned backend
packages. Rust/Cargo and the Wasm target replace the old Zig requirement.
A compatible adapter/driver is needed for actual device execution. Compiled CPU
fallback does not link an Ink AST interpreter.

## Browser host

Serve the output over localhost HTTP or HTTPS:

```javascript
import {loadInk} from './ink-gpu.mjs';
const ink=await loadInk(new URL('./', import.meta.url));
try {
    const outcome=await ink.call('total', [[1,2,3],4]);
    console.log(outcome.value, outcome.backend, outcome.reason);
} finally {
    await ink.dispose();
}
```

The complete-module host accepts `auto`, `cpu`, `javascript`, `gpu` and
`gpu-required`. `gpu` permits CPU fallback when lowering/execution is unavailable;
`gpu-required` rejects it. Check the reported backend for actual device evidence.
Kernel/resident adapters can have their own `run`/`close` or session interfaces;
those differ from the complete-module `call`/`dispose` interface.

Supply full-width integers as BigInt or exact decimal/wire values, never unsafe
JavaScript Numbers. Ordered state transitions, rollback, events and portable
snapshots retain the common ABI. See [parity](lowering-parity.md),
[Wasm ABI](wasm-abi.md) and [application hosts](applications.md).

## Selection and validation

Correctness, capability and profitability are separate. Saved target-bound
evidence may select already eligible implementations. Missing comparable evidence
retains the compiled CPU baseline; runtime does not benchmark alternatives or
speculatively replay state changes. Resource/device failures report fallback
reasons. Source arithmetic, representation or placement replacements still need
separate admitted evidence.

[Target parity](lowering-parity.md) describes mandatory CPU/Wasm conformance and
actual eligible GPU checks. A passing CPU fallback is not shader coverage.
Compiler, ABI, primitive/device implementation and drivers remain trusted.
Finite tests do not prove universal correctness or cross-device performance.
