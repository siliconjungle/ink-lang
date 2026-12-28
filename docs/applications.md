# One Ink application

Use `ink build-app` for trusted source. It generates a host executable or a
browser bundle. The generated program can call platform APIs. Run downloaded
extensions through the [sandbox](sandbox.md) with separate grants.

`std:application` is an ordinary Ink library defining typed inputs and external
effect commands. `std:render` describes the render graph, and `graphics { ... }`
contains checked vertex and fragment functions. Configuration, model transitions,
input interpretation and the choice of commands belong to Ink source.

The complete small example is
`examples/graphics/application.ink` in this repository.
It uses the existing record, payload enum, state, query, change, function, match
and fold syntax. Importing this library does not add executable core primitives.

The second fixture, `examples/graphics/field.ink`, generates 4,096 words of
seeded data on each step. It then draws a 512×512 two-pass frame.
[Estuary](../examples/graphics/estuary.ink) combines an authored station and
inlet, a seeded coastline, neighbour-dependent water, controller input, PCM
audio and keyed storage. Click, press a key or press the first gamepad button
to change the season. Each example emits typed events. The application host
acknowledges delivery before applying the returned commands.

```ink
import "std:application" as app;

change step(input:app.Input)->app.Output writes(Session) {
    Session=reduce_events(Session,input.events);
    let commands=[app.upload("settings",[Session.counter,input.sequence,0,0])];
    if !Session.running {
        return app.output(commands.concat([app.quit()]),false);
    }
    return app.output(commands,true);
}
```

For data shared by multiple windows, pass `--guard-storage save,world.slot` to
`ink build-app`. Supply a comma-separated list of distinct storage keys.
For each guarded key, load the record first. The host remembers the revision
it returned, including a confirmed missing key. A successful store updates
that revision. If another session wrote first, the store fails with
`stale checkpoint` and leaves the newer bytes in place. Reload and resolve
the conflict before saving again. Never retry a rejected write blindly.
Keys omitted from the list retain the usual store behavior.

Build into a fresh directory.

```sh
ink build-app examples/graphics/application.ink configuration step --frame frame --target all -o build/swatch
ink build-app examples/graphics/field.ink configuration step --frame frame --target web --web-cpu wasm32 --web-transfer words -o build/field
python3 -m http.server 8000 --bind 127.0.0.1 --directory build/field/web
```

Targets are `web` (WebGPU and WebGL2), `native` (the selected Cargo host target),
or `all`. `--web-cpu javascript|wasm32` explicitly selects the browser CPU
implementation; JavaScript remains the default. The Wasm option uses the same
checked state compiler and shared ABI codecs, preserving wide integers and exact
float payloads. Wasm builds require the Rust target `wasm32-unknown-unknown`.
The default `--web-transfer json` encodes the response as JSON. An explicit
`--web-transfer words` with Wasm moves upload arrays as little-endian u32 blocks
and retains the same command order and checkpoint encoding. Choose
`--web-graphics both|webgpu|webgl2` to control the emitted graphics paths.
When both are included, opening the page with `?api=webgl2` or `?api=webgpu`
selects the corresponding path. Automatic mode requests WebGPU first and
uses WebGL2 if no adapter is available. WebGPU requires a secure context.

## Borrowing large helper inputs

If a loop invokes a helper on the same input list, a value copy for every call
can dominate a frame. A trusted build can request a shared read of an immutable
helper parameter on the native Rust and Rust-Wasm paths.

```sh
ink build-app examples/graphics/estuary.ink configuration step --frame frame \
  --target all --web-cpu wasm32 --web-transfer words --rust-borrow cell.old \
  -o build/estuary
```

Use a comma-separated list of linked function and parameter names. The
compiler checks each site using the existing physical plan checker. It rejects
unknown, duplicate, scalar, recursive and locally owned parameters. A JS-only
build rejects the flag. With both native Rust and JavaScript enabled the
selection applies to Rust alone. The public calling convention, owned entry
point and snapshot encoding stay the same. Calls with computed arguments or
final owners can still materialize or move the value. The distribution records
the requested names and exact checked physical plan in `app.json` under
`rust_borrows`. Omit the flag for the normal owning implementation.

In Estuary each of 4,096 cell updates reads five neighbouring levels from a
single prior frame. Reusing a reference avoids requesting 4,096 copies of that
16 KiB input. The [timing and device guide](application-targets.md#estuary)
repeats the comparison on both targets. Measure each workload independently.

## Building a large native application

A trusted application can use the typed Rust entry points directly. This
example selects the immutable Session parameters by their source type.

```sh
ink build-app examples/graphics/estuary.ink configuration step --frame frame \
  --target native --native-typed --rust-borrow-type Estuary.Session \
  --native-share-records Estuary.Session -o build/typed-estuary
```

`--rust-borrow-type` accepts comma-separated module-qualified types. Only
parameters eligible for checked shared reads are selected. A type with no
eligible parameter is an error. The receipt lists the actual parameters.

`--native-typed` splits helpers into library crates, keeps recursive functions
together and omits the dynamic invocation API. The host still has typed
actions, snapshots, events and replay. Use a native or combined target without
source maps. Writable graphics buffers start from the content-addressed files
in the application package. Keep the assets with the executable. Startup and
device recovery check the declared lengths and digests.

`--native-share-records` requires this mode. It gives the selected immutable
application records shared storage on native builds. Equality, snapshots and
state transitions retain value semantics. Use this for large, frequently
copied records. Sharing small records can cost more than copying them.

## Debugging generated code

Pass `--source-map` to place [source maps](development-tools.md#source-maps)
in a separate `debug/` tree. A map of `web/model.wasm` goes in
`debug/web/model.wasm.map`. Maps for `web/model.mjs`, `native/src/lib.rs`,
`wasm/src/lib.rs` and `render/shader.wgsl` follow the same convention. The
WebGL2 path also writes the individual GLSL stages and maps in `debug/web/`.
If the app takes raw WGSL, only the CPU paths have an Ink source to map.

~~~sh
ink build-app examples/graphics/field.ink configuration step --frame frame --target web --web-cpu wasm32 --source-map -o build/debug-field
node tools/verify_source_maps.mjs --app build/debug-field build/debug-field/web/model.wasm build/debug-field/render/shader.wgsl
~~~

Serve only `web/`. Keep `debug/` private because maps contain original source.
Debug builds preserve function boundaries for binary lookup and can have
different performance. The example above uses the same browser transfer and
state protocol as a normal build.
`--shader FILE` supplies raw WGSL as an alternative to the typed shader source.
`--graphics SOURCE` allows graphics to come from another checked source
graph. Shared source paths must contain identical bytes in the CPU and graphics
captures. `--cargo PATH` selects the Cargo entry point. Native generation uses a
locked dependency graph. On macOS, a native executable is also packaged in an
ad-hoc signed `.app`; this is not notarization or a distribution signing service.

The output contains its source identities, explicit assets, generated CPU state,
generated shaders and shared runtime bindings. Browser output can be served over
HTTP. Native output has a standalone executable under `bin/`. Application effects
use generic browser and native adapters in the independent `ink-runtime` package.
These adapters contain platform API calls; they do not contain game behavior.

## Ordered transitions and effects

`Input` contains a sequence number, elapsed seconds and an ordered event list.
An alternate `TimedInput` includes a monotonic timestamp and `ExtendedEvent` per
event. This adds visibility, pointer lock, controller connect, axis and button
changes, asset residency notifications, audio completion and device availability.
The application owns elapsed-time clamping, repeat handling and filtering.

A controller slot lasts for its connection. Use axes 0–3 for left X, left Y,
right X and right Y, with positive Y downward. Standard buttons 0–3 are
south, east, west and north. Indices 4–7 are the left and right shoulders
followed by analog triggers. Indices 8–11 are select, start and both stick
clicks. Indices 12–15 are up, down, left and right. Index 16 is the system
button where available. A missing reading returns to neutral. The browser
ignores pads without the standard mapping. The native host favors explicit
mappings. See the [virtual controller exercise](application-targets.md#virtual-controller-exercise)
for the fallback and its limits.

A committed model action exposes its outbox in commit and position order.
The browser adapter dispatches a cancelable `ink-event` on the canvas or invokes
an injected `onEvent` receiver. Declining delivery holds the pending commands.
The caller can retry via `await app.retry()` without advancing the model again.
The native window host writes the events as JSON lines. Embedders can use
the generated model and supply a receiver. Make durable consumers idempotent
by application, commit and position. A checkpoint preserves unacknowledged
events. It does not journal pending external commands. State commits and
external effects are separate durability boundaries.
`Quit` terminates command processing and prevents presentation. A closed browser
application rejects further steps. Native replay stops at the same command.
Input interpretation, key-repeat policy, camera motion, game progression and the
response to close requests are authored in Ink. A close request is an event;
the application chooses when to return `Quit`.

The browser sends a zero-delta pointer position before each unlocked button
press and release. A touch can start and end without a motion event. Pointer
lock keeps relative motion and sends button edges without absolute positions.

Events cover keys, pointer position or relative motion, buttons, wheel, logical
size, focus, text, effect completions, faults and close. Commands cover named
buffer uploads, title, pointer lock, cursor visibility, quit, audio play/stop and
keyed store/load. Their complete types are in
`stdlib/application.ink` in this repository.
`upload_floats(name, values)` is itself written in Ink: it maps the existing exact
`f32_bits` operation over the values and calls `upload`. It preserves signed zero,
subnormals and explicit exceptional payloads. The host uploads little-endian word
bytes through the same binding as integer data. This does not change the shader's
floating-point arithmetic contract or authorize narrowing to a smaller format.
Store/load completions arrive in a later input. Effect failures produce a fault
or a failed completion; they cannot roll back an already committed model action.
Assets are explicit configuration inputs, copied into content-addressed files and
embedded into the native executable. Buffer assets use little-endian u32 words.
An application can declare up to 1,024 nonempty assets of at most 128 MiB
each, totaling at most 2 GiB. Repeated declarations count toward the total
even when their content is identical. The packager writes each unique payload
once. It hashes buffer data in 64 KiB chunks as it copies the bytes into the
staging directory. Audio validation holds one WAV file at a time in memory.

Native uploads are normally submitted with the rendered frame. Skipped frames
flush pending transfers, retire their staging allocations and apply backpressure
before consuming another input. Unpresented ticks are paced; queued events and
the elapsed clock remain intact. This is resource lifecycle handling, not an
automatic placement or profitability decision.

## Presenting several views in one frame

Use `app.subview` to draw the same graph with different buffer contents for
specific parts of the render target. For example, a second player can look
into another room while the first stays outside.

```ink
return app.output([
    app.upload("settings",[0,0,0,0]),
    app.subview([app.Region{x:48,y:0,width:48,height:64}]),
    app.upload("settings",[1]),
],true);
```

In the 96 × 64 Swatch example this produces a blue left half and a red right
half. The host draws the first view across the whole surface. Each subview
starts a new group of uploads, runs the graph once and replaces its listed
rectangles in order. The last group wins in overlaps. Coordinates use the
top-left origin of `render_size` in pixels. Each rectangle must be nonempty
and fit entirely inside that surface.

A frame supports seven additional groups, each with 1–16 rectangles. The
combined upload limit following the first subview is 16,777,216 u32 words.
Each prefix write preserves the remainder of the buffer. The next frame
starts with the final group's data, so restore the first view's inputs when
needed. A frame with `present=false` still commits the uploads. A presented
frame acquires the display once. The graph runs once per group, so share one
group across rectangles with identical scene inputs.

Run `cargo test --test applications subviews_keep_order` for the web command
and replay check. Set `INK_TEST_SUBVIEW_GPU=1` on a native graphics host to
build the combined application and verify the native pixels before and after
deliberate device loss.

## Resource contracts

- Browser entry points are `createModel`, `replay` and `createApplication` in
  `web/application.mjs`. Supply `live: false` for manual steps and `snapshot`
  for a state checkpoint. Close each instance. The native executable also
  supports offline model, render and recovery replays.
- `Play`, `Stop` and `Volume` use voice IDs. Assets are PCM16 mono or stereo WAV.
  The browser resumes audio on a user gesture. Native audio uses a bounded
  mixer. A missing or denied device is an operational fault.
- `Store` and `Load` use bounded application-local keys and values up to
  4 MiB per record. The host delivers a large load in its own frame. The Wasm
  application step accepts up to 17 MiB of JSON to allow for decimal byte
  values and event metadata. The web host caps aggregate completion data at
  4,194,304 words per step. The general action ABI retains its 4 MiB request limit.
  Two checksummed generations in IndexedDB or the local application
  directory allow recovery. A recovery warning accompanies the previous
  generation. Use the separate [portable records](portable-data.md) API for
  versioned extension data and migrations.
- `Stream` fetches 1 to 262,144 bytes from a declared asset and checks covering
  64 KiB chunk hashes. The browser supports HTTP ranges and verifies full-file
  responses when a server ignores ranges. `Prefetch` and `Release` affect its
  evictable cache. Native bytes are embedded in the executable. Releasing
  cached bytes leaves active render buffers and playing voices valid.
- The renderer retains the latest buffer words and recreates device resources
  from them on loss. Skipping presentation still flushes transfers. Run the
  generated native feature `application-proof` on hardware to check the
  negative control, live staging buffers and exact final contents.

See [application targets](application-targets.md) for reproducible fixture
commands, measured scope, compatibility and open platform checks.
