# Application targets and validation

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
fixtures and compares each native readback. The browser harness checks
visible canvas pixels, repeats across forced loss, exercises keyboard input,
synthetic controller events, decoded offline audio, streamed asset corruption
and IndexedDB recovery. Select a single API via `INK_APP_API=webgl2` or
`INK_APP_API=webgpu`. For Playwright Firefox or WebKit set `INK_APP_BROWSER` to
`firefox` or `webkit`. A requested API without an adapter fails the run.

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

## Coverage and remaining checks

- Chrome passed both graphics APIs for the JavaScript and both Wasm bindings.
  Playwright Firefox 157 and WebKit 27.2 passed the same WebGL2 fixtures.
  Their isolated sessions returned no WebGPU adapter. Test those paths on
  equipped devices before relying on them.
- The native replay, real window surface, forced device recreation, PCM
  mixer, controller mapping, storage fallback and upload lifetime ran on
  macOS. Metal compiled both the WGSL path through wgpu and the emitted MSL
  libraries. The Vulkan check used MoltenVK 1.4.2, which ultimately runs over
  Metal. Explicit SPIR-V also passed spirv-val with Vulkan 1.1.
- The native project type-checked for Windows MSVC x86-64 and Linux GNU
  x86-64 with their Rust targets and Debian ALSA and udev metadata for Linux.
  Microsoft's [DXC](https://github.com/microsoft/DirectXShaderCompiler/releases/tag/v1.10.2611)
  compiled all five HLSL entries to DXIL at shader model 6.0. Real Windows
  [D3D12](https://learn.microsoft.com/en-us/windows/win32/direct3d12/directx-12-getting-started),
  Linux driver execution, device-specific gamepads, real speaker latency,
  suspend, storefront packaging and certification remain hardware gates.
- Explicit `--target native` selects the current Cargo host. The desktop
  adapter assumes a process, a window system, local storage and platform audio.
  Windows and Linux checks here were cross-target `cargo check` runs, with no
  claim of a linked executable on either platform.

## Deployment profiles

A desktop release can ship the ahead-of-time compiled model with the desktop
adapter. Keep optional distribution services outside the model. For example,
a [Steam Workshop](https://partner.steamgames.com/doc/features/workshop/implementation)
adapter can retrieve a package and hand the same bytes to verification.
Workshop subscription alone gives code no runtime permission.

For a restricted device, compile the trusted model ahead of time and supply
platform-owned adapters for input, storage, audio, display, account entitlements
and asset lifetimes. Keep a build option with no user executable content.
A second option can allow prevalidated data packs only. Only enable bounded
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
