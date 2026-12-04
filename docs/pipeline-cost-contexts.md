# Complete pipeline cost contexts

Packed browser and native pipelines obtain their measurement identity and workload
features from `ink-abi`. A list of function names cannot identify an execution:
the same functions can have different input bindings, dependencies, outputs and
feedback. Saved prices for those executions must remain separate.

The compact `ink-complete-pipeline-v1` scope binds:

- The checked source, emitted CPU/JavaScript, runtime host and physical GPU
  implementation identities.
- Constant port types, scalar shapes and proportional list shapes, including
  intermediate result capacities and each stage's dispatch count.
- Named inputs, ordered arguments, dependencies, output selections and
  simultaneous feedback bindings.
- Ordinary captured calls versus explicitly prepared input lifetimes.

Browser names normalize to UTF-16 units in the shared Rust contract, including
opaque lone-surrogate names. Native and browser descriptions use the same key.
Object fields and input/feedback bindings have canonical ordering; ordered stages,
arguments and outputs retain their order. This is a measurement identity, not a
proof of semantic equality or a permission to rewrite the program.

Proportionally larger list ports can share a measured family. Their aggregate
input elements, bytes, output capacity, dispatches and iteration horizon remain
bounded model features. Different port distributions get different scopes even
when aggregate totals agree. Scalar sizes and a hidden intermediate scale that
the features cannot recover remain exact. A model must declare a domain for every
known feature. Missing identities, missing comparable CPU evidence and unsupported
domains retain compiled CPU execution. Unknown output capacity is omitted rather
than asserted to be zero.

## Collecting offline observations

Use the generated host's description of the same plan being timed:

```js
const context = await engine.describePipelineCall(plan);
// context: { scope, boundary, features, required_domains }
const result = await engine.pipeline(plan, {
  backend: 'gpu-required',
  placement: 'whole',
});
```

The description captures and validates inputs without executing the source
computation. Do that outside the timed interval if the intended measurement
excludes this separate diagnostic call. Ordinary execution still includes its own
capture and required selection work. Validate every complete output against an
independent oracle. Required GPU execution must fail rather than turn a CPU
fallback into a GPU observation.

Prepared calls expose `await call.describe()` for their retained snapshot and
lifetime. Native packed programs expose `--describe-pipeline-call PLAN.json`.
These descriptions trigger no fitting, trial execution or profitability probes.
Browser metadata reuse shares the existing 8 MB / 256-entry decision cache and
returns detached replies.

The current browser portfolio collector uses this complete-call context. It no
longer constructs a key from the function name or uses a placement segment's
feature vector as an ordinary whole-call description. Historical observations and
fitted models keep their original scopes and source identities; they are not
relabelled as measurements of this host.

## Remaining acceptance work

This contract distinguishes ordinary and prepared calls. Comparable cold/warm
CPU, shader and device preparation, setup amortization, residency, migration and
readback lifetimes still need their own admitted cost evidence before broader
automatic choices. The context alone does not establish that those costs have
been measured. Scalar hosts and resident/session engines retain their separate
measurement contracts.

Exact native/JavaScript/Rust-Wasm/WebGPU value comparisons test the implementation;
they do not prove compiler correctness or speed. Warm metadata microbenchmarks
measure description overhead only. Whole-game frames, strict paired performance,
full graphics coverage, Rigamaroll/Studio integration and platform exports remain
separate open gates. No optimal-placement or zero-regression game claim follows
from publishing these packages.
