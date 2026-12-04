# Procedural constructor prototypes, 4 December 2026

This is one development milestone in the four-expansion goal. It is not an
adopted compiler transform. Each candidate is a separately authored closed-entry
Ink program; finite `asset()` outputs are checked completely with independent
data and the reference evaluator. This does not establish an unchanged whole
module, public metadata or arbitrary source rewrite. A checked literal-image
binding and runtime/bundle integration remain required before automatic adoption.

Machine: macOS-26.5.2-arm64-arm-64bit; Node v26.1.0.
Five fresh process pairs, alternating baseline/candidate order. Cold observations
cover module import, construction and consumption of every output word; filesystem
inputs are warm. Each process also records seven warm rounds after warmup and
checks complete outputs and detached results before/after acquisition. Peak RSS
includes the adapter, expected data and all cold/warm work; it is not an isolated
asset allocation measurement. Other workers were not stopped for acquisition.

Full artifact size includes both the emitted standalone JavaScript module
(including decoder/runtime support) and its generated plan sidecar. Gzip-9 and
Brotli-5 compress each file separately. Reference checking and emission times
are reported separately; the compiler and installed Node runtime are common
prerequisites, not deployed artifact bytes. Process wall times include acquisition
validation overhead and are not application startup prices. No network, browser,
whole-game or universal performance result follows.

| Data family | Words | Candidate/baseline gzip bytes | Paired cold speedup | Paired warm speedup |
| --- | ---: | ---: | ---: | ---: |
| affine | 64 | 1.354× | 0.701× | 0.489× |
| affine | 1024 | 0.926× | 0.958× | 0.680× |
| affine | 4096 | 0.471× | 1.699× | 0.957× |
| affine | 16384 | 0.163× | 4.019× | 1.168× |
| shift | 64 | 1.343× | 0.699× | 0.684× |
| shift | 1024 | 0.874× | 0.980× | 0.653× |
| shift | 4096 | 0.385× | 1.816× | 0.959× |
| shift | 16384 | 0.126× | 4.505× | 1.170× |
| opaque | 64 | 1.403× | 0.702× | 0.973× |
| opaque | 1024 | 1.300× | 0.785× | 1.054× |
| opaque | 4096 | 1.114× | 0.873× | 1.041× |
| opaque | 16384 | 1.041× | 0.952× | 0.876× |

Speedups are medians of paired process ratios. Warm ratios use each process's
median raw round. The raw report retains all 120 cold observations and 840 warm
rounds, all adverse cells, exact output checks, emitted-file identities and the
source/compiler hashes. These are observations of designed fixtures, not
confidence intervals or a held-out application generalisation result.

Large regular assets justify continuing implementation of the literal-image
consumer. Small assets and opaque data retain the ordinary baseline. Payload
length alone is not the adoption objective: the 1,024-word affine case has fewer
gzip bytes but a larger Brotli artifact and slower observed cold/warm execution.
No automatic profile/default was enabled by this experiment.

Reproduction:

```sh
python3 bench/four-expansions/procedural_probe.py \
  --compiler /path/to/ink --output /temporary/procedural-prototypes \
  --sizes 64,1024,4096,16384 --families affine,shift,opaque --processes 5
```

The driver requires the Python `brotli` package. Generated source/modules,
compiler targets, expected outputs and exploratory pilots are disposable after
source/reproduction publication and the active investigation's need ends.
