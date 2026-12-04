# Integrated exact data-image measurements, 4 December 2026

The baseline and candidate compile the same unchanged Ink module. Every candidate
is independently admitted by complete finite reference comparison. Original root
exports and logical metadata match. Each measured process checks the whole result
and detachment. This is an explicit, unadopted candidate path; no default changes.

Machine and Node match the preceding constructor prototype (Node v26.1.0).
Five alternating fresh-process pairs for each of eight proposed cells, plus five
baseline-only processes for each of four opaque controls: 100 cold observations
and 700 raw warm rounds. Filesystem inputs are warm. Other workers were preserved.

Artifact totals include the original main JS module, its complete plan sidecar,
every provider module and every provider sidecar. Gzip-9/Brotli-5 apply per file.
The compiler and installed Node are common prerequisites. Cold time measures module
import, construction and consumption inside a fresh Node process; it excludes Node
startup and the independent oracle load. Warm calls include construction/consumption.
RSS is whole-process peak including validation data, not isolated asset memory.

| Family | Words | Gzip ratio | Brotli ratio | Paired cold speedup | Paired warm speedup | Build time ratio |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| affine | 64 | 2.307× | 2.261× | 0.448× | 0.706× | 5.679× |
| affine | 1024 | 1.585× | 1.927× | 0.625× | 0.706× | 6.351× |
| affine | 4096 | 0.811× | 1.398× | 1.172× | 0.972× | 7.189× |
| affine | 16384 | 0.282× | 0.638× | 3.104× | 0.992× | 7.527× |
| shift | 64 | 2.288× | 2.241× | 0.447× | 0.868× | 5.696× |
| shift | 1024 | 1.497× | 1.660× | 0.610× | 0.704× | 7.109× |
| shift | 4096 | 0.664× | 0.940× | 1.256× | 0.918× | 8.961× |
| shift | 16384 | 0.218× | 0.332× | 3.275× | 1.276× | 9.752× |
| opaque | 64 | ordinary | ordinary | no compact proposal | ordinary | ordinary |
| opaque | 1024 | ordinary | ordinary | no compact proposal | ordinary | ordinary |
| opaque | 4096 | ordinary | ordinary | no compact proposal | ordinary | ordinary |
| opaque | 16384 | ordinary | ordinary | no compact proposal | ordinary | ordinary |

Ratios below one favor candidate artifact size. Speedups above one favor candidate
execution. Build ratios above one are slower. Build/reference/discovery measurements
are single acquisitions per cell and remain separate from runtime prices; they are
not confidence estimates. All raw rounds, input/whole-artifact digests and RSS values
are in [the acquisition](data-image-results.json).

At 16,384 words, affine/shift gzip totals shrink about 72–78%, Brotli totals about
36–67%, and cold module construction improves about 3.1–3.3×. Their whole-process
RSS medians were about 16–19% lower. Affine warm timings were mixed (median near
parity); shift warm speedups ranged about 1.07–1.53× across five pairs. Small cells
lose significantly, and affine 4,096-word data grows under Brotli. Exact admission
and provider generation make the measured builds about 6–10× slower, so a single
compile-and-run objective can prefer the ordinary candidate.

Opaque data produces no compact exact recipe and retains the ordinary module. The
previous raw-through-generic-decoder losses remain useful controls in the earlier
prototype report; this proposal tool now declines that pointless candidate. No
network, browser, full-game, universal compression or compiler-correctness claim
follows. Existing binary/compressed asset strategies have not all been compared;
this is not an optimal-portfolio result.

Retain the explicit candidate machinery for large regular startup/size workloads.
Keep ordinary builds as default. Automatic adoption still needs compatible offline
selection evidence for the actual deployment horizon and objectives, including
build/check costs where they belong. The other three expansion gates remain open.

Reproduce from the coherent staged source:

```sh
CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_INCREMENTAL=0 cargo build --release --locked --bin ink
python3 bench/four-expansions/data_image_probe.py --compiler target/release/ink \
  --output .runtime/data-images-fresh --processes 5
```

## Coherent package recheck

The complete 12-cell / 100-process matrix was repeated with the independently
pinned library-interface core and current JS emitter. Full raw observations and
updated compiler/provider/artifact fingerprints are in `data-image-results-v2.json`.
At 16,384 words, paired median recheck ratios are:

- affine: gzip ratio 0.285, cold speedup 3.073, warm speedup 1.219.
- shift: gzip ratio 0.219, cold speedup 3.259, warm speedup 1.186.

The small/opaque controls and build costs remain part of this acquisition. These
are separate measurements; no production default or cross-target claim follows.

## Explicit complete-bundle size selection

The opt-in planner now builds ordinary source and each bounded proposed packet, then selects a strict improvement under a full raw-byte or individually gzip-9 encoded-file objective. It prices all provider modules and metadata, copies emitted bytes unchanged, retains replay sources, and keeps ordinary output on ties/failed candidates. Integration checks cover an eight-word loss (ordinary retained), a 16,384-word gain, exact complete outputs, unchanged metadata/exports and detached results.

A coherent-compiler affine 16,384-word acquisition selected candidate-0 at 82268 total gzip-9 bytes versus 289106 ordinary bytes (ratio 0.285). Receipt: `data-size-selection-affine-v1.json`. Build times are single observations; this explicit size choice does not price or assert startup/runtime gains. No latency default changes.
