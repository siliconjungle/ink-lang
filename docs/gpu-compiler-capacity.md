# Explicit GPU compiler capacity

The same Ink module can be compiled with an explicit limit on statically emitted
scalar software-binary32 operations per grouped graph stage. Larger groups retry
literal ordered decomposition at eager call/binding boundaries. Lazy arms remain
inside their branches; unsupported decompositions retain CPU fallback. Fixed
expression, graph-stage and traversal budgets are unchanged. This setting does
not change source arithmetic, promise device support for every shader, or bound
dynamic loop iterations and every kind of GPU stage.

With no setting, existing fused shader output remains unchanged. Integer groups
retain their existing shader bytes. An explicit limit must be a positive integer.

```sh
ink build game.ink --target webgpu --gpu-max-grouped-scalar-float-ops 64 -o build/game
ink compile game.ink --plan plan.json --target webgpu --gpu-max-grouped-scalar-float-ops 64 -o build/game
ink build-model model.ink training.json --target webgpu --gpu-max-grouped-scalar-float-ops 64 -o build/model
```

`compile` currently requires an already checked `--plan` when this control is
supplied; search-driven `compile --optimise` does not consume it. Unsupported
commands/targets, duplicate flags, missing values, zero and malformed/out-of-range
numbers reject. Trained builds forward the setting to their child compiler and
bind the descriptor in both the artifact and its compilation plan. Verification
checks that those descriptors agree. Initialized composed builds also carry it
into all emitted device entries.

The GPU package exposes `compute::ComputeLimits`, `lower_with_limits`,
`lower_entry_with_limits` and `gpu::lower_with_limits`. Runtime source, checked
selection, plan and route emission each have a `*_with_limits` counterpart. Mixed
modules propagate the control through every eligible pure closure. Distribution
facades install the independently pinned planner in those nested bundles.
Default APIs retain the existing fused implementation.

Capacity and profitability are separate. Additional stages can avoid a device
compiler failure while adding transfer/dispatch cost. The compiler does not infer
this limit from a game name, shader hash, platform name or online timing. No
blanket limit of 64 is adopted. Automatic grouping/placement needs comparable
lifecycle evidence; absent that evidence the compiled CPU baseline remains.
Physical GPU measurement identities distinguish the resulting implementations.

The retained large software-float fixture reproduces the original one-stage
shader and the final explicit-64 API's eight-stage manifest and shader bytes. The
eight kernels match the prior macOS/Linux raw-word and frozen-history device
checks. This is byte correspondence with retained device evidence, not a new
hardware run or game-performance result. An older hard-limit diagnostic manifest
has one additional explanatory limitations string; it remains historical data.

Validation covers GPU lowering, runtime propagation and compiler/trained-artifact
paths, including actual Rust-Wasm fallback builds. The browser CI's large composed
fixture explicitly uses 64 for its compiler-capacity test. Every original history
assertion stays in place. Full CI is accepted only when every required job is
green. Full rendering profiles, automatic cross-domain optimization, game/Studio
integration, exports and strict whole-game performance acceptance remain open.
