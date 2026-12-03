# Large JavaScript record construction

Ink record updates remain ordinary checked source:

```ink
record View { camera:Vec2<f32>, a:u32, b:u32, c:u32, d:u32, }
fn update(old:View,value:u32)->View { return View{..old,d:value}; }
```

JavaScript lowering first uses its existing emitter. If that exceeds the ordinary
emission-work budget, a bounded second attempt can share literal record construction.
Unchanged fields keep their typed reads. Changed fields run at their original field
positions through synchronous callbacks, preserving getter order, failures and retry,
prototype fields, exact float payloads, and mutable loop snapshots. Owned records
and unsupported physical shapes retain ordinary emission.

The core, expression-depth and ordinary emission-work limits are unchanged. Modules
that already fit ordinary emission keep identical generated output. This mechanism
does not skip source work, grant a rewrite or range fact, or select CPU/GPU placement.
The shared template registry also has its own finite count and byte bounds.

Validation includes all 88 JavaScript package tests, explicit 96-field mask-boundary
and reordered-field controls, and two retained complete-application comparisons on
reference/native/JavaScript/actual-Wasm: 822 main-history calls and 402 supplementary
calls, each with exact portable snapshots and per-call restores. The supplementary
history uses controlled restored-run setup. These bounded checks do not establish
whole-game performance, live host integration, platform exports or complete Studio
migration.
