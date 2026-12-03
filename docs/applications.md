# One Ink application

Development integration: this interface is implemented in the local graphics
checkout and is not yet a complete published game/Studio release. See
[current development](current-development.md) for package status and remaining
acceptance gates. The commands below require that development compiler.

`std:application` is an ordinary Ink library defining typed inputs and external
effect commands. `std:render` describes the render graph, and `graphics { ... }`
contains checked vertex and fragment functions. Configuration, model transitions,
input interpretation and the choice of commands belong to Ink source.

The complete small example is
`examples/graphics/application.ink` in the development checkout.
It uses the existing record, payload enum, state, query, change, function, match
and fold syntax. Importing this library does not add executable core primitives.

The current application entry binding consumes `app.Output.commands`. Its selected
step must not declare core event emissions: an event-consuming application bridge
is still pending, and builds reject that unsupported binding before creating an
output bundle. Other exported state actions retain their ordinary outbox and
acknowledgement APIs for explicit state clients.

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

Build into a fresh directory:

```sh
ink build-app application.ink configuration step --frame frame --target all -o bundle
```

Targets are `web` (WebGPU and WebGL2), `native` (the selected Cargo host target),
or `all`. `--web-cpu javascript|wasm32` explicitly selects the browser CPU
implementation; JavaScript remains the default. The Wasm option uses the same
checked state compiler and shared ABI codecs, preserving wide integers and exact
float payloads. It does not run a profitability probe or claim a performance win.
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
The model action commits before its returned commands execute, in list order.
`Quit` terminates command processing and prevents presentation. A closed browser
application rejects further steps. Native replay stops at the same command.
Input interpretation, key-repeat policy, camera motion, game progression and the
response to close requests are authored in Ink. A close request is an event;
the application chooses when to return `Quit`.

Events cover keys, pointer position or relative motion, buttons, wheel, logical
size, focus, text, effect completions, faults and close. Commands cover named
buffer uploads, title, pointer lock, cursor visibility, quit, audio play/stop and
keyed store/load. Their complete types are in
`stdlib/application.ink` in that same development checkout.
`upload_floats(name, values)` is itself written in Ink: it maps the existing exact
`f32_bits` operation over the values and calls `upload`. It preserves signed zero,
subnormals and explicit exceptional payloads. The host uploads little-endian word
bytes through the same binding as integer data. This does not change the shader's
floating-point arithmetic contract or authorize narrowing to a smaller format.
Store/load completions arrive in a later input. Effect failures produce a fault
or a failed completion; they cannot roll back an already committed model action.
Assets are explicit configuration inputs, copied into content-addressed files and
embedded into the native executable. Buffer assets use little-endian u32 words.

Native uploads are normally submitted with the rendered frame. Skipped frames
flush pending transfers, retire their staging allocations and apply backpressure
before consuming another input. Unpresented ticks are paced; queued events and
the elapsed clock remain intact. This is resource lifecycle handling, not an
automatic placement or profitability decision.

## Validation and current limits

The selected step action currently has no consumer for the executable core's
event outbox. Emitting step entries are rejected; commands returned through
`app.Output` are a separate ordered host protocol. Standalone state modules still
support events and acknowledgement. Per-event timestamps, visibility/occlusion,
pointer-capture acknowledgement, gamepad parity, source-selected frame graphs,
complete audio behavior, persistence/recovery and all platform gates remain
unfinished. Input elapsed time is supplied raw; application code owns its clamp
and mode-clock policy.

The generated native executable accepts `--replay INPUT.json FRESH_OUTPUT_DIR`.
It executes model transitions and GPU buffer/render commands, saves exact RGBA
readbacks and a portable state snapshot, and records other effects without
executing them. Replay does not verify windows, audio, storage or physical input.
The repository validation tool `compare_application_replays.mjs` compares native
and JavaScript transitions and snapshots against independently generated fixture
outputs and checks native pixels byte for byte. Browser validation checks actual
canvas pixels on each selected API separately.

The opt-in generated Cargo feature `application-proof` enables a hardware test
for non-presenting upload lifetime. It first demonstrates retained native staging
buffers in a bounded negative control, then checks live buffer counts across
repeated flushes and reads back the final buffer exactly. The feature is absent
from normal builds. These checks do not establish game performance.

This is a foundation, not full application acceptance. Complete Rigamaroll and
Studio host migration, durable save/recovery behavior, audio/input parity,
context/device recovery, full Windows/macOS/browser validation and strict game
performance gates remain required. The native state adapter constructs typed input from the host event packet and
returns typed output directly. Upload words bypass JSON serialization; small
external effects still use their portable wire values. Input construction, word
encoding and whole-life costs still require measurement before game adoption. No conformance result admits a faster representation, CPU/GPU move,
numerical rewrite or learned rendering change. Those require separate checked
correctness/applicability and comparable offline profitability evidence.
