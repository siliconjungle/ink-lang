# Actual-device complete lifetimes

The opt-in trace follows actual logical WebGPU buffer allocation/destruction, including scratch and readback. Explicit measured-region attribution resolves host clock ties. Its complete timeline feeds the existing offline selector; ordinary execution leaves tracing disabled.

The acquisition uses real Chrome WebGPU, an unchanged checked wrapping-u32 map and three literal strategies: compiled CPU, a resident device session, and a session materialized to the host after each iteration. Six cells with five rotated training samples and three independent held-out input offsets per strategy give 144 complete engine lifetimes. Every output element and full digest agree.

The prepared boundary starts after browser launch/host-module import with existing owned input values. It includes engine setup, capture/upload, actual iterations and fences, full final read/validation/hash, session and engine teardown. Source checking/build and browser startup are excluded. Browser GPU service/driver caches may persist; these are not cold GPU timings. Every gap is charged. Device peaks are logical buffer charges with actual temporary overlap. Driver reclamation, private host heap and browser RSS remain unmeasured.

| Elements | Iterations | Selection | Held-out CPU ms | Held-out resident GPU ms | Held-out materialized GPU ms | Selected / CPU |
|---:|---:|:---|---:|---:|---:|---:|
| 64 | 1 | cpu | 13.52 | 21.22 | 22.40 | 1.000 |
| 64 | 32 | cpu | 16.38 | 21.79 | 46.40 | 1.000 |
| 16384 | 1 | cpu | 16.52 | 23.75 | 25.30 | 1.000 |
| 16384 | 32 | cpu | 17.15 | 23.54 | 75.28 | 1.000 |
| 262144 | 1 | cpu | 27.51 | 36.58 | 35.87 | 1.000 |
| 262144 | 32 | gpu-resident | 42.82 | 37.17 | 443.12 | 0.868 |

The training-only selector requires three samples per phase and a 5% sample-extrema margin. CPU wins selection in five cells; resident GPU is selected at 262,144 words/32 iterations and is about 13% faster on held-out inputs. Removing output evidence retains CPU. Allocation overflow invalidates evidence while execution/cleanup continue. No runtime probe or new default is enabled. These observations grant no source equality, physical-memory admission proof or general hardware prediction.

Target: `{"hardware": "{\"vendor\":\"apple\",\"architecture\":\"metal-3\",\"device\":\"\",\"description\":\"\",\"isFallbackAdapter\":false}", "driver": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/158.0.0.0 Safari/537.36", "toolchain": "Chrome WebGPU/Wasm", "backend": "literal compute bundle", "bridge": "complete-engine-buffer-timeline-v1"}`. Browser: `158.0.8127.108`. Raw identities, complete allocation timelines, regions and observations: `device-lifecycle-results-v1.json.gz` and `device-lifecycle-selection-v1.json.gz`. Reproduce with `device_lifecycle_probe.mjs` and `device_lifecycle_selection.py`; build is outside this prepared boundary.

## Final package recheck

A follow-up hardens optional observation failure handling: even a host clock error with a throwing message getter cannot change the requested execution. Dedicated device tests pass. The final pinned packages were rebuilt and all 144 actual-device lifetimes rerun with frozen input identities. Every complete output still matches. In this acquisition the conservative extrema guard retains CPU in all six cells. At 262,144 words/32 iterations, held-out medians are 39.86 ms CPU and 35.17 ms resident GPU, but the training margin does not pass the guard. No GPU choice is adopted from these final prices.

`device-lifecycle-results-v2.json.gz` and `device-lifecycle-selection-v2.json.gz` bind this final package acquisition. Version 1 remains scoped to its earlier exact artifacts; do not pool the samples. The measurements demonstrate why complete context and uncertainty matter, rather than establishing a blanket GPU speedup.
