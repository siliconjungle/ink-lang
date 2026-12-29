# Application targets and validation

## Large interfaces

`ink build-app` uses the application entry points. Ordinary `ink build` modules
also describe the complete dynamic interface, including helper signatures.
Repeated nesting can make those descriptions grow exponentially. In a Rust
module the signatures must fit one source file, even when the ABI JSON is
read through `include_str!`. The Rust emitter reports a size error before
expanding types whose descriptions alone would exceed
[rustc's source file limit](https://github.com/rust-lang/rust/blob/1.90.0/compiler/rustc_span/src/lib.rs#L1806).
The [JavaScript target](javascript-backend.md) performs the corresponding check
for its module. These checks leave application entry points and existing
validation rules unchanged.

## Repeat a run

The following commands use the current distribution and a fresh output tree.
Set `INK_COMPILED_TARGET_DIR` to an absolute, writable, shared Cargo target
directory to reuse dependency builds. Install the Rust `wasm32-unknown-unknown`
target and the locked browser tooling in `bench/gpu` first. The scripts use
the local Chrome installation on macOS. Set `INK_CHROME` elsewhere.

```sh
npm ci --prefix bench/gpu --ignore-scripts
source_file=examples/graphics/field.ink
ink build-app "$source_file" configuration step --frame frame --target web -o build/f-js
ink build-app "$source_file" configuration step --frame frame --target web --web-cpu wasm32 -o build/f-json
ink build-app "$source_file" configuration step --frame frame --target all --web-cpu wasm32 --web-transfer words -o build/f-words
app=build/f-words/bin/ink-application
"$app" --window-check examples/graphics/input.json
"$app" --replay-recovery examples/graphics/input.json build/f-history
node tools/compare_application_replays.mjs build/f-js build/f-json build/f-words build/f-history
cargo test --locked --release --manifest-path build/f-words/native/Cargo.toml --bin ink-application --features application-proof
node tools/bench_application_transfers.mjs build/f-json build/f-words
for n in 1 2 3
do
  INK_APP_FRAMES=600 node tools/verify_application_browser.mjs build/f-js build/f-json build/f-words > "build/browser-$n.jsonl" || exit 1
done
python3 tools/check_application_budget.py build/f-words --max-p95-ms 8 --max-mean-ms 8 \
  --browser build/browser-1.jsonl --browser build/browser-2.jsonl --browser build/browser-3.jsonl
```

The replay checks all upload words, events, quit order, snapshots, failed
delivery and retry. It calculates independent expected pixels for the two
original fixtures and compares each native readback. Estuary has a separate
[reference model](../tools/estuary_reference.mjs) for the terrain, water,
commands and all RGBA pixels. The browser harness checks
visible canvas pixels, repeats across forced loss, exercises keyboard input,
synthetic controller events, decoded offline audio, streamed asset corruption
and IndexedDB recovery. Select a single API via `INK_APP_API=webgl2` or
`INK_APP_API=webgpu`. For Playwright Firefox or WebKit set `INK_APP_BROWSER` to
`firefox` or `webkit`. A requested API without an adapter fails the run.

Set `INK_APP_HEADED=1` on a host where WebGPU requires a window compositor.
Use separate browser profiles and trusted local bundles. When combining
browser engines, concatenate the JSONL files **by round** and supply one
`--browser` argument per combined round. The budget tool verifies model,
shader, fixture identity, final snapshots, timings and sample counts. It
reports p99 and maximum step time in addition to p50, p95 and elapsed time
per frame. Add `--max-p99-ms` for a tail-latency gate. `--require-hardware`
and `--backend Metal|Vulkan|Dx12` restrict the native measurements.

## Bounded measurements

On 18 December 2026 the following measurements ran on an Apple M4 Pro with
Chrome 159.0.8154.108. Each entry is the median across three fresh runs with
32 warm-up frames and 600 measured frames. The input cycle is a keyboard,
controller and pointer event. The model produces 4,096 u32 words per step,
updates a GPU buffer and renders two 512×512 passes. The script checks equality
of final model checkpoints across all the reported execution paths.

| Field path | Elapsed ms per frame | p95 step ms |
| --- | ---: | ---: |
| Native model alone | 0.016 | 0.016 |
| Metal | 0.094 | 0.149 |
| Vulkan via MoltenVK | 0.110 | 0.189 |
| WebGPU with JS | 0.171 | 0.400 |
| WebGPU with Wasm and JSON | 0.674 | 0.800 |
| WebGPU with Wasm and words | 0.176 | 0.300 |
| WebGL2 with JS | 0.201 | 0.300 |
| WebGL2 with Wasm and JSON | 0.774 | 0.900 |
| WebGL2 with Wasm and words | 0.224 | 0.300 |

The mean includes the final GPU drain and a browser readback. The p95 measures
step time with bounded submissions. Browser timer precision is coarse. These
figures exclude startup, display synchronization, physical input and long-term
thermal load. The 8 ms gates are adjustable fixture budgets. Choose thresholds
and representative scenes for each application. The gate exits unsuccessfully
on a budget miss, incomplete history or checkpoint divergence.

The independent Node 22.22.1 transfer experiment alternated seven fresh
processes per option with 300 timed model steps after warm-up. It hashed all
responses and final state outside the timed sections. Field's median time
changed from 0.605 to 0.032 ms. For the four-word Swatch it changed from
0.033 to 0.028 ms, with p95 at 0.057 and 0.058 ms respectively. Both
experiments produced matching hashes. The transfer format remains explicit.
These measurements grant no optimization or placement authority.

## Estuary

The scene is [ordinary Ink](../examples/graphics/estuary.ink). It updates
4,096 persistent cells from the preceding grid, mixes authored and seeded
regions and renders two 1024×1024 passes. A changing input drives the season,
occasional audio and a saved value. The browser check verifies an actual
offline PCM render and a read from IndexedDB. The native model benchmark
generates those commands but does not open audio or change a user's save.

```sh
for mode in baseline borrowed
do
  set --
  if [ "$mode" = borrowed ]; then set -- --rust-borrow cell.old; fi
  ink build-app examples/graphics/estuary.ink configuration step --frame frame \
    --target all --web-cpu wasm32 --web-transfer words "$@" -o "build/$mode"
done
INK_APP_FRAMES=600 INK_APP_ROUNDS=7 node tools/bench_application_transfers.mjs \
  build/baseline build/borrowed --borrow
node tools/compare_application_replays.mjs build/baseline build/borrowed
```

Seven alternating pairs of fresh processes used 32 warm-up and 600 timed
steps. The two Wasm builds matched the digest of all measured responses and
the checkpoint. Both native models matched the same checkpoint. Use the
independent replay to check the short history of individual commands and
delivery after rejection.

| Model only, Apple M4 Pro | Baseline median ms | Borrowed median ms | Baseline p95 ms | Borrowed p95 ms |
| --- | ---: | ---: | ---: | ---: |
| Rust | 0.757 | 0.034 | 0.937 | 0.038 |
| Rust-Wasm with words, Node 22.22.1 | 0.816 | 0.067 | 0.945 | 0.151 |

A separate check measured 51 paths across Swatch, Field and Estuary. Each
scene ran 17 paths, including the native model, native Metal and five
browser/API combinations for each of JavaScript, Wasm JSON and Wasm words.
Across 91,800 timed iterations, the slowest median throughput was 2.50 ms,
the highest median p95 was 5 ms and the highest median p99 was 6 ms.
All met the 8 ms mean and p95 gates. One Firefox WebGPU Swatch step took
50 ms. The median of three trials cannot guarantee a hitch-free frame.

| Estuary including drawing, Wasm words on web | Elapsed ms per frame | p95 step ms | p99 step ms |
| --- | ---: | ---: | ---: |
| Native Metal | 0.446 | 1.119 | 1.616 |
| Chrome WebGPU | 0.236 | 0.4 | 0.7 |
| Chrome WebGL2 | 0.236 | 0.3 | 0.8 |
| Firefox WebGPU | 1.790 | 4 | 5 |
| Firefox WebGL2 | 0.370 | 1 | 2 |
| WebKit WebGL2 | 0.373 | 1 | 2 |

The browser runtime allows at most two outstanding draws. On a slow
completion it makes one empty submission after 2 ms and still awaits the
original fence. This addresses a [polling delay observed in Firefox](https://bugzilla.mozilla.org/show_bug.cgi?id=2008103).
A 120-frame Field diagnostic went from 54.9 to 2.075 ms per frame with the
same snapshot. The timer stops on completion. Closing a renderer prevents
late submissions. No extra draw, device reset or early retirement is allowed.

## Native device checks

Run these commands on a trusted native bundle. Replace `metal` with
`vulkan` on Linux or `dx12` on Windows. The optional window check creates a
hidden surface. Add `--offline` to require cached, locked dependencies.

```sh
python3 tools/verify_application_devices.py build/borrowed --backend metal \
  --window --audio --report build/device.json
python3 tools/verify_application_devices.py build/borrowed --backend metal \
  --controller-ms 15000 --require-motion --report build/controller.json
```

The script enables the generated `application-proof` feature. Ordinary
builds omit these checks. It requires the requested API and a driver-reported
integrated or discrete adapter. `--allow-software` opts into software validation.
The check destroys the device, waits for its loss callback, rejects use of
the lost device, recreates it and verifies exact pixels and state before
continuing. Its report records the model, binary, trace and readback hashes.
A driver classification cannot attest to the physical device. A desktop
window and a headless device can select different adapters.

`--audio` opens only the output stream, renders two voices, counts callbacks,
checks a single completion and replaces every sample with digital silence
before submission. It injects the error signal and reopens a real output.
On the measured 48 kHz stereo device both sessions mixed 49,152 frames in
96 callbacks. The p95 intervals were 10.677 and 10.676 ms. The device's
10.666 ms median scheduled delay is an estimate. Acoustic latency, physical
hot unplug and audible quality require separate equipment.

`--controller-ms` counts normalized samples, validates mapping and passes
the events through a timed application. It simulates a focus change. With
`--require-motion`, start at rest, move and release a stick, then press and
release a button on the same device. No raw values or controller identifiers
are included. The local run observed one mapped controller and 203 samples
without movement. It has no claim to manual input validation.

### Virtual controller exercise

Use an isolated headless Linux test environment with one tester, no other
gamepads, [uinput](https://docs.kernel.org/input/uinput.html) and Python
`evdev`. The fixture sends gamepad events to the guest OS. Any program
listening to gamepad input in that session can observe them. Give the
emitter access to the virtual input interface and the tester access to
the new event device. Run the generated application as a normal user.

Build a timed model such as Estuary. In one terminal, start the emitter.
In a second, start the application check as soon as the emitter prints
`ready`. In automated runs a supervisor can start the check on that line.
For example, in a clean workspace with the lab permissions already set up,
use the following commands.

```sh
manifest=build/borrowed/native/Cargo.toml
cargo build --locked --release --manifest-path "$manifest" --target-dir build/qa \
  --bin ink-application --features application-proof
python3 - <<'PY'
import subprocess
import sys
emitter = subprocess.Popen([sys.executable, "-I", "tools/emit_virtual_gamepad.py"],
                           stdout=subprocess.PIPE, text=True)
try:
    if emitter.stdout.readline().strip() != "ready":
        raise RuntimeError("virtual controller unavailable")
    subprocess.run(["build/qa/release/ink-application", "--check-controller-fixture", "8000"],
                   timeout=15, check=True)
finally:
    emitter.wait(timeout=15)
if emitter.returncode:
    raise RuntimeError("virtual gamepad failed")
PY
```

An Ubuntu ARM64 test through the Linux input driver initially saw 11 of
17 buttons on a generic pad with no controller database entry. Preserving
hat events and using paired Z axes as the fallback triggers recovered all
17. The strict fixture then passed 52 transitions including the signs and
release of all four axes, D-pad directions, and half and full pressure
on both triggers. The generated timed model processed 55 steps including
connection and a focus cycle. Reports contain counts only.

Browser fixtures inject the same standard indices into the sampling API.
Across 15 Estuary routes all passed 52 transitions and agreed on the final
state after 600 timed frames per route. This tests adapter behavior. A
physical controller cycle, actual unplug and platform certification still
need the corresponding equipment.

## Coverage and remaining checks

- Chrome 159 and Playwright Firefox 157 with the window compositor passed
  WebGPU and WebGL2. WebKit 27.2 passed WebGL2. Neither the isolated WebKit
  session nor the system WebKit view exposed WebGPU on this Mac running
  macOS 15.7.4. [WebKit's platform note](https://bugs.webkit.org/show_bug.cgi?id=299237#c3)
  specifies macOS Tahoe or newer for Safari WebGPU.
- All three samples matched independently computed pixels and each other's
  per-fixture snapshots on Apple M4 Pro Metal, Vulkan via MoltenVK 1.4.2
  and Linux Vulkan with Mesa llvmpipe on Ubuntu 24.04 AArch64. The Linux
  run used a virtual X server and correctly failed the hardware-only gate.
  Direct Linux GPU testing remains open. The Estuary recovery and redraw took
  9.677 ms, 19.584 ms and 43.330 ms respectively in individual trials.
- Windows x86-64 MSVC and Linux x86-64 GNU passed Rust target checks.
  The three generated native projects also linked as Windows x64 PE files
  through the [GNU cross target](https://doc.rust-lang.org/rustc/platform-support/windows-gnu.html).
  Estuary linked both with and without the device checks. Real Windows
  [D3D12](https://learn.microsoft.com/en-us/windows/win32/direct3d12/directx-12-getting-started)
  execution, device restoration, suspend and packaging remain separate.
- Explicit shader outputs passed Metal library compilation and SPIR-V
  validation for Vulkan 1.1. Microsoft's [DXC](https://github.com/microsoft/DirectXShaderCompiler/releases/tag/v1.10.2611)
  compiled all eight HLSL entries from the three examples to DXIL at shader
  model 6.0. These are shader compilation checks. The real device still
  needs to create each pipeline and repeat the readback and recovery tests.
- Explicit `--target native` selects the current Cargo host. The desktop
  adapter assumes a process, window system, local storage and platform audio.
  The sample thresholds apply to these workloads. Establish product limits
  using representative content and the intended hardware.

## Deployment profiles

A desktop release can ship the ahead-of-time compiled model with the desktop
adapter. Keep optional distribution services outside the model. For example,
a [Steam Workshop](https://partner.steamgames.com/doc/features/workshop/implementation)
adapter can retrieve a package and hand the same bytes to verification.
Workshop subscription alone gives code no runtime permission.

For a restricted device, compile the trusted model ahead of time and supply
platform-owned adapters for input, storage, audio, display, account entitlements
and asset lifetimes. Keep a build option with no user executable content.
The [signed data reader](data-packs.md) also supports a typed content profile
with author-supplied values and host-supplied schemas. Only enable bounded
interpreted programs if allowed for that platform and release. Avoid assuming
that a particular source of downloads, JIT, arbitrary file access, or an
in-process compiler is available. Test suspend/resume, user changes,
offline saves, revocation freshness, sandbox budgets, shader translation
and signed updates on each approved device.

Treat console deployment as an engineering proposal. Vendor onboarding and
device testing remain separate. Consult [Xbox onboarding](https://learn.microsoft.com/en-us/gaming/game-publishing/onboarding/overview),
[Nintendo's developer process](https://developer.nintendo.com/the-process) and
[PlayStation Partners](https://partners.playstation.net/) before selecting an
adapter or enabling downloadable executable content.
