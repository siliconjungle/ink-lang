# Current development and remaining work

Reviewed 3 December 2026 against the local Rigamaroll graphics workspace.
This is a development summary, not a published package or release receipt.
The distribution and independent packages still need coherent main pins, locked
integration checks, the matching core-package receipt and green CI. Installing
GitHub main does not automatically include unpublished local changes.

## Intended application

Deliver one Ink-authored Rigamaroll application and complete Ink Studio using
the same libraries, with generated generic platform hosts. No game-specific
handwritten Rust, JavaScript or WGSL should remain. Generic platform adapters
still implement OS/browser APIs. General graphics, source constraints and allowed
behavior sets, checked optimisation, CPU/GPU/format/layout/boundary planning,
learning/rendering loops and complete web/macOS/Windows acceptance remain in scope.

## Current evidence and its boundaries

| Area | Bounded evidence | Remaining boundary |
| --- | --- | --- |
| Typed graphics | Ink vertex/fragment source and libraries, WGSL/GLSL ES emission, shared ABI and render hosts | Full graphics coverage, numerical/refinement proofs and device coverage |
| Compute | Bounded entries and writable storage on real Metal/WebGPU fixtures; WebGL2 rejects compute | Workgroup memory, barriers, atomics, derivatives/uniformity and general scheduling |
| Game renderer | Typed Ink source; 165 frozen native images match | Complete browser scenes/lifecycle and strict performance |
| Browser candidate | One complete 448×252 entrance matches native WebGL2 output exactly | Split graph exact matches: native 133/166, WebGPU 28/166, WebGL2 11/166; full matrix open |
| Application protocol | Generated native/browser fixture hosts; exact fixture state/pixels; explicit JS or Wasm CPU | Complete effects, timing, recovery and actual game/Studio migration |
| Game CPU policy | Flow, menus, controls, Book/progression and several camera components compared independently | Animated camera, frame assembly, save codecs and integrated game loop |
| Numerical libraries | Eleven Ink functions; 38,788 cases agree across reference/native/JS/Wasm | Native platform differences; no game adoption or universal accuracy proof |
| Studio rendering | Main splat/contour/palette shaders authored in Ink; selected native/browser comparisons | Full application, resources/lifecycle, game consumption and performance |

The shipped game still uses its original host integration. Pure policy histories
and generic fixtures do not prove full game state, saves or performance. CPU
fallback is not GPU execution evidence.

## Remaining tasks

The local generated ledger `coverage/TASKS.md` has 31 completed tasks out of 46,
with no stale receipts at this review. Different task sizes make that unsuitable
as a completion percentage. Its 15 open tasks are:

1. Finish the one-source game, animated camera, frame assembly and game loop.
2. Finish common effects, input, audio, storage and recovery.
3. Finish Ink Studio in these libraries and integrate its output with the game.
4. Close the complete browser scene/lifecycle matrix.
5. Pass strict whole-game performance acceptance.
6. Complete required compute/effect/uniformity graphics coverage.
7. Connect graphics behavior sets/refinements to source-bound proofs.
8. Author reusable graphics optimisation laws in knowledge.
9. Select admitted CPU/GPU, representation and boundary plans using comparable costs.
10. Connect learning state/objectives/feedback to rendering.
11. Implement the admitted rendering differentiation domain.
12. Validate learned shader and execution-plan proposals.
13. Complete WebGPU/WebGL2 application exports and recovery.
14. Complete required macOS/Windows install, lifecycle and performance matrices.
15. Finish independent packages, pins/locks, core receipt, CI and publication.

macOS arm64 Metal and selected Chrome GPU paths have component evidence.
macOS x64, Windows Direct3D/Vulkan and required Safari/Firefox paths do not have
complete end-to-end acceptance. Native iOS, Android and Linux delivery are not
established by these results. WebGL2 has a separate capability contract; WGSL
compute does not become WebGL2 compute through translation.

## Performance and authority

The strict performance gate remains open. Three alternating paired shader-only
rounds for the integer-grid candidate include entrance p50 +0.66% and p95 +4.05%.
This is one-host shader isolation, not complete game FPS. The candidate remains
unadopted. Preserve losing measurements and the original baseline.

Correctness, applicability and profitability are separate. Graphics constraints,
exact/disjunctive/explicitly approximate contracts and transformation proofs must
bind actual source. Names, hashes, profiles and passing fixtures grant no rewrite
permission. Automatic selection needs comparable offline lifecycle evidence or
an admitted validated cost model; otherwise keep the conservative CPU baseline.
Runtime performs no profitability probes.

The local coverage inventory has 7,335 entries and 286 modules with 6,199
named declarations. Full-language feature gates remain open. Inventory presence
is not implementation, proof or device coverage. Historical receipts retain their
recorded identities.

## Further documentation and evidence

[Typed graphics](graphics-source.md), [render frames](render-frames.md),
[application hosts](applications.md), [numerical libraries](numerical-libraries.md),
[compute](gpu-compute.md), [target boundaries](lowering-parity.md) and
[production gates](../PLAN.md) describe separate interfaces and limits.

Local task/coverage ledgers live under `coverage/`. The sibling graphics workspace
retains `ink-dungeon/ink/APPLICATION-PORT.md`, `implementation-status.json` and
source-bound receipts under `proofs/`, including `camera-numerics-verified.json`.
Those paths may be absent from a standalone language checkout. Local Git source
overlays preserve reproduction inputs; they are not published-main/CI receipts.
Older reports absent from a trimmed checkout remain in Git with historical scope.
