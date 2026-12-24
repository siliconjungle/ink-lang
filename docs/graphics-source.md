# Typed Ink graphics source

## Published source path

The distribution accepts `graphics { ... }` blocks in trusted modules. Its
front end translates graphics type names, resource declarations, result
attributes and module-qualified calls to WGSL. Naga parses and validates the
complete module. CPU declarations are checked separately. Shader names must
be unique across the linked shader graph. The manifest records original and
generated line origins and a hash of the WGSL.

```sh
ink emit-shader examples/graphics/field.ink --target wgsl -o build/field-shader
ink build-render examples/graphics/application.ink frame -o build/swatch-render
```


## Finding an emitted shader in the Ink source

Add `--source-map` to either command. The [maps](development-tools.md#source-maps)
embed original Ink text including private definitions, so keep them local.
The checked graphics graph supplies the original module and function name.
WGSL also maps helper declarations. Metal and HLSL use the compiler's
translated entry names. Each WebGL program has its own `main`, so mapped
builds emit a `stage-N.glsl` and sidecar for each exact string in the
stage table. The entry name in each map identifies its origin.

In SPIR-V the lookup follows `OpEntryPoint` IDs to `OpFunction` offsets,
using the [Khronos instruction grammar](https://github.com/KhronosGroup/SPIRV-Headers/blob/main/include/spirv/unified1/spirv.core.grammar.json).
Offsets are bytes on a single logical line. These maps refer to the emitted
shader or SPIR-V module. Further driver compilation can move instructions.
`build-render` requires Ink graphics source to emit a map. A raw WGSL file
has no corresponding Ink declaration.

~~~sh
ink emit-shader examples/graphics/field.ink --target spirv --source-map -o build/field-spv
node tools/verify_source_maps.mjs build/field-spv/shader.spv
~~~

## Supported targets
Emission targets are `wgsl`, `webgl2`, `spirv`, `msl` and `hlsl`. WebGL2 has a
smaller feature set. Its read-only u32 storage path uses integer textures and
bounds-checked fetches. Unsupported translations fail the selected build.
For a separate shader module pass `--graphics SOURCE` to `build-render` or
`build-app`. Raw `--shader SHADER.wgsl` also remains available. See
[applications](applications.md) and [target checks](application-targets.md).

### Metal resource layouts

The Metal emitter records `metal_bindings` in `shader.json`, keyed by
the original entry name. Each row maps the logical `group` and `binding`
to a Metal resource `kind` and physical `index`. Bind resources using the
row for each entry. Allocation preserves low indices and assigns high
IDs to the first free index in that entry's buffer, texture or sampler
table. A sparse binding such as 999 can occupy buffer 0 in one entry
and buffer 1 in another. Group zero is supported. The emitter reserves
buffer 30 for array sizes, with capacities of 30 buffers, 30 textures
and 16 samplers per entry.

## Earlier experimental graphics branch

The remaining design and experiments below refer to the separate development
branch. Only the published path above is covered by the current distribution
tests. In particular, the additional graph judgments and experimental lowering
flags below are outside this release.

Graphics code uses ordinary named Ink functions, records, variables and expressions
inside an explicit `graphics` region. That region selects the native graphics
numerical domain. The compiler resolves symbols, infers numeric/vector types,
constructs expression references, and regenerates the sealed graphics judgments.
Application and library authors do not construct JSON or assign graph/type IDs.
The internal graph wire format remains available to compiler components and tests.

```ink
module example;
import "std:graphics" as graphics;

graphics {
    @group(0) @binding(0)
    texture art: Texture2D<f32>;

    @fragment
    @location(0)
    fn color(@location(0) uv: Vec2<f32>) -> Vec4<f32> {
        return graphics.sample_nearest(art, uv);
    }
}
```

`ink emit-shader SOURCE -o DIRECTORY` compiles the source's stage declarations.
`--target wgsl` (the default), `--target wgpu` and `--target webgpu` emit the
same WGSL and host binding bundle. `--target webgl2` emits GLSL ES 3.00 per stage,
a `shader-webgl2.json` receipt and a JavaScript metadata module. The receipt maps
original entry names to GLSL `main` functions and original texture/sampler bindings
to GLSL uniform names. It preserves the same checked graphics program identity.
This command emits shaders and binding information. WebGL2 emission uses Naga's WebGL profile, coordinate
conversion and target feature checking. The portable emitter explicitly restricts
dynamic fixed-array, vector and matrix indices, including local pointer writes;
Naga's GLSL writer does not implement its requested index bounds policy. Signed
indices below zero select the first element and excessive indices select the last.
Invalid creation-time accesses still reject before this target transformation.
Texture fetch bounds use WebGL2's mandated safe texel-fetch behavior. These bounds
restrictions do not establish exact cross-target results for defective accesses.

`ink build-render FRAME_SOURCE FRAME_FUNCTION --graphics SHADER_SOURCE -o DIRECTORY`
links them to the checked render frame. The output includes WGSL, Rust/JavaScript
bindings, shared buffer-layout descriptors and source receipts. `ink check SOURCE`
checks both ordinary and graphics declarations. Source capture retains original
bytes and hashes; masking graphics regions for ordinary parsing preserves offsets
and newlines. Neither masking nor source hashes grant shader admission.

`build-render ... --graphics SOURCE --target webgl2` links the same frame to the
GLSL bundle and a generated WebGL2 frame host. It supports declared multiple color
attachments, premultiplied blending, load/clear behavior, viewports, explicit
fallback frames, uniform codecs, read-only word textures, direct draws and packed
instance counts. RGBA8, RGBA16F and RGBA32F target formats retain their authored
precision; float rendering/blending capabilities are checked explicitly. No lower
precision target is substituted implicitly. Each stage contains only declarations
transitively reachable from its entry, after validating the full source. Frame
bundles retain only the entry roots named by the checked primary and fallback
passes. Source-wide `emit-shader` still emits all declared entries. Unknown or
empty explicit entry selections reject; selecting roots cannot hide invalid
constants elsewhere in the source.

The WebGL2 adapter exports `createRenderFrame(gl, surfaceFormat, width, height,
clearParameters, budgets)`. Clear values accept RGBA sequences or `{r,g,b,a}`.
An optional `maxTextureDimension2D` budget may restrict the actual device limit;
the first authored frame that fits is selected. This is capability/budget handling,
not a profitable quality or algorithm choice. `await frame.bind(namedWords)`
captures all source buffers before awaiting codecs and returns bindings with
`await bindings.update(changedNamedWords)` and `bindings.close()`. Inputs are
Uint32Array words in the shared source layout. Uniform prefix shapes use ABI
descriptors. Updates reuse allocations, resize storage textures when necessary,
serialize concurrent batches, and reject drawing while a batch is pending.
Codec rejection leaves the prior frame usable; GPU upload failure invalidates the
bindings instead of exposing partially updated resources. `frame.close()` releases
all owned objects. `frame.lost` resolves with `context-lost` or `closed`. A loss
permanently invalidates the old frame, including after context restoration; a
new frame can be constructed from retained source words. Application-level state
recovery and fallback orchestration above this adapter remain unfinished.

`frame.draw(framebuffer, bindings)` preserves logical row order in an offscreen
RGBA target. `frame.draw(null, bindings)` presents to a matching RGBA8 canvas,
flipping only the final copy. Intermediate textures keep the same logical
coordinate system as WGSL. The host owns the GL context state while drawing.
Offscreen destinations must match the declared dimensions/format. The WebGPU and
wgpu adapters retain their existing resident-buffer/encoder APIs; a common Ink
application/effect boundary above these adapters remains unfinished.

Flat first-vertex interpolation is an explicit stage requirement in the WebGL2
receipt. GLSL's `flat` qualifier alone does not select that convention. The host
requires [WEBGL_provoking_vertex](https://registry.khronos.org/webgl/extensions/WEBGL_provoking_vertex/)
and selects FIRST for affected passes; unsupported devices reject. It never
silently substitutes last-vertex data. Flat `either` remains unconstrained.

`std:graphics` implements nearest sampling, bounded exact integer-grid addressing
and sRGB conversion as typed Ink helpers. `grid_texel` rejects empty rectangles,
outside coordinates and intermediate u32 multiplication overflow; its `valid`
result must be checked before using the returned texel. Integer addressing is an
authored operation, not an automatic replacement of floating-point sampling.
`std:graphics_present` implements the shared presenter consumed by Rigamaroll and
Studio. `examples/graphics/present.ink` shows the authoring syntax, and `frame.ink`
provides a two-pass frame. The former JSON builder has been removed from public
libraries and commands; its remaining uses are explicitly internal test fixtures.

The current frontend supports typed resource declarations, records and field IO
attributes, vertex/fragment stages and the compute subset below, imported helpers, named local bindings, mutable
locals, assignments and compound updates, branches, while/for/loop control,
switches, break/continue/discard, module constants, scalar/vector/matrix/array
constructors, numeric conversion, `reinterpret<T>` word casts, record construction, member/index access,
texture dimensions/loads and admitted math intrinsics. CPU helpers do not become
native graphics computations through an implicit conversion. Unsupported generic
shader functions, source forms, types and capabilities reject. Additional frontend
forms and capability checks are still needed for the complete application stack.
Rigamaroll's main renderer now has a typed Ink source with 398 functions, including
its browser split-scene stages. Full regression validation remains in progress.
Ink Studio's smooth rasterizer, contour rasterizer and palette resolve likewise
compile from `src/gaussian_graphics.ink` and `src/contour_graphics.ink` in the Studio
repository. Its render-frame declaration selects the generated shader entries;
native and browser hosts consume the same authored graphics sources. Application
host integration and full target coverage remain separate work.

Source expressions preserve left-to-right evaluation. Loads and calls are captured
at their source positions. Boolean short-circuiting lowers to checked branches;
immutable bindings retain their value across later writes. Compiler-private slots
are hygienic, and lexical scopes cannot leak branch or loop bindings. Structured
control and ordered effects are checked again in the graph. A `for` loop's update
executes in its continuing block, including after `continue`; its initial bindings
remain local to that loop. Switch selectors and case values must have the admitted
integer scalar type.

`discard;` terminates the current fragment invocation. Core derives this
fragment-only effect through the bounded function call DAG and rejects any vertex
entry that reaches it, including through shared helpers. Statements after an
unconditional discard and discard escaping a continuing block reject. This does
not admit implicit derivatives or their separate uniformity requirements.

Word shifts accept I32 or U32 values and matching U32 count shapes; the result
retains the left operand's signedness and shape. Right shifts of I32 values are
arithmetic, and counts use their low five bits. Scalar and vector counts cannot
be interchanged implicitly. Constant evaluation preserves the same word behavior.

The graphics graph distinguishes eager Boolean values from conditional `&&`/`||`
expressions. A conditional RHS executes only when needed, including its buffer or
local reads. Source expressions containing calls retain structured branch blocks
and captured arguments. The WGSL emitter keeps linear conditional reads inline;
shared RHS work uses a branch and one captured value. It never lifts a conditional
read or helper call before its guard. These are literal evaluation mechanisms,
not algebraic rewrites or placement decisions.

Core also derives a bounded set of read-copy facts for literal emission. A trailing
run of loads may use the next statement directly when each value is consumed once
there. Reads used conditionally, reused later, or separated from their consumer by
an effect retain their captures. Floating-point address calculations retain their
binding boundaries. Exhausting this optional analysis keeps ordinary emission;
the facts grant no arithmetic rewrite or profitable placement authority.

Literal initializers of function-scope mutable locals retain their initial values
in the checked local declaration. They do not become a zero-filled array followed
by a full array assignment. The variable remains mutable, component words and
order stay unchanged, and declarations inside loops/control retain their explicit
resets. This preserves the source initializer representation; it does not evaluate
arithmetic or helpers, narrow values, or choose a different algorithm.

The numerical domain is separate from ordinary Ink's exact binary32 meanings.
Native shader precision and exceptional-value behavior follow the graphics target's
contract. This grants no replacement of ordinary Ink F32 operations, F32 narrowing,
algebraic rewrite, placement or profitability authority. Scalar constants retain
words. Finite binary32 constants emit round-trip decimal `f` literals, preserving
their creation-time phase; nonfinite words use bitcasts. Pure expression trees
retain source arithmetic grouping. Authored `let` bindings retain their rounding
boundaries, while loads and calls remain captured in source order. Closed module
constants use a bounded, checked evaluator; unsupported constant work rejects.
Tests and GPU
comparisons are implementation evidence, not compiler/hardware correctness proofs.
The native intrinsic signatures track the [WGSL numerical contract](https://www.w3.org/TR/WGSL/#numeric-builtin-functions).

WGSL uniform/storage globals currently use the checked identity representation.
The shared ABI determines and validates offsets, alignments, matrix/array strides
and runtime tails; the emitted metadata exposes that same layout to hosts. Invalid
uniforms are not silently padded, bool buffers are not silently re-encoded, and
logical F32 values are not narrowed. Storage-image format selection and alternative
buffer representations still require their own admission. Half arithmetic requires
its explicit source/target capabilities and does not authorize F32 narrowing.

Authored compute entries use `@compute @workgroup_size(8,4,2)`. One to three
positive decimal u32 literal dimensions are required; omitted trailing dimensions
are one. Their product must fit u32. Pipeline creation additionally enforces the
actual device's per-axis and invocation limits; source checking does not promise
that any particular workgroup fits a device. Compute entries return no value and
accept only the admitted built-ins: `global_invocation_id`, `local_invocation_id`,
`workgroup_id`, `num_workgroups` (Vec3<u32>) and `local_invocation_index` (u32),
including record-shaped inputs. Locations, render-only built-ins and transitive
discard reject. The shader receipt retains checked compute entry names and sizes.

`storage` and `storage(read)` retain the existing read-only buffer meaning.
`storage(read_write)` explicitly allows ordinary storage loads/stores. Pointer
access checks still reject writes through read-only resources. Concurrent memory
behavior follows the graphics target contract; this does not prove race freedom,
sequential CPU equivalence or permission to move source state onto a GPU. The
independent device fixture assigns disjoint output cells and tests all five
invocation built-ins, full-word wrapping arithmetic and short destination guards.
Native Metal and browser WebGPU execute those fixtures; WebGL2 explicitly rejects
compute rather than silently substituting another implementation. Generic
application scheduling and proof-admitted render/CPU alternatives remain open.
See [WGSL compute IO](https://www.w3.org/TR/2026/CRD-WGSL-20261128/#compute-shader-stage)
and [workgroup dimensions](https://www.w3.org/TR/2026/CRD-WGSL-20261128/#workgroup-size).

Atomics, workgroup memory/effects, implicit derivatives, barriers and their
uniformity obligations remain closed until their checks and frontend forms exist.
The WebGL2 shader target emits column-major `std140` uniform blocks with a
structural word-preserving codec derived by the shared ABI. A matrix may need a
different column stride, so WGSL buffer bytes are never reused implicitly. The
codec pairs the same typed scalar components at their respective offsets; it
copies raw words and zeroes padding, including when decoding. Padding bytes are
not logical values. Source and target size/work limits are checked before an
allocation or transfer. The generated module exports `encodeUniform(group, slot,
words)` and invokes the same Rust implementation through Wasm; private type
descriptors remain independent of mutable public metadata. The shader bundle
reflects active uniform block names, bindings and the checked codec. Its rounded
binding capacity may exceed the driver's minimum block size for scalar/vector
roots; hosts must provide at least the driver's required extent.
Only WebGL2 bundles with uniforms or transported storage include `ink-graphics.mjs` and
`ink-graphics.wasm`. The normal execution selector's Wasm module contains no
graphics codec exports, and WGSL/WebGPU shader bundles acquire no new runtime
dependency. ABI `tools/build-graphics.sh` rebuilds the dedicated codec artifact.

The fixed ABI layout rules follow [OpenGL ES 3.0 section 2.12.6.4](https://registry.khronos.org/OpenGL/specs/es/3.0/es_spec_3.0.pdf).
The bridge currently admits source types already valid for the WGSL identity
uniform representation. F16, atomics, runtime arrays and explicit member layout
attributes reject. Other source/target representations still need their own
admission. This codec introduces no arithmetic rewrite, precision conversion,
profitability model or automatic cross-domain placement.

WebGL2 read-only storage uses a checked word-texture representation. Core derives
read-only pointer use from the complete checked program; writable storage rejects.
The ABI derives source offsets, matrix/array strides and runtime tails from the
same source identity layout used by WGSL. Each R32UI texture carries the exact
binding word count in its first texel, followed by unchanged source words and
zero row padding. Runtime array length uses that count, not texture capacity.
Captured storage references preserve both their resource and evaluated word
offset. Fixed-shape loads reconstruct vectors, matrices, arrays and records;
whole runtime-array loads remain unavailable. Nested fixed arrays use transparent
private record wrappers because GLSL ES 3.00 has no arrays of arrays.

Generated `encodeStorage(group, slot, words, maximumTextureDimension)` uses the
same Rust codec via its dedicated Wasm artifact. Private canonical binding/minimum
descriptors remain independent of public mutable metadata. The transport eagerly
captures an intrinsic Uint32Array view before awaiting Wasm initialization, keeps
all raw words, and bounds source data to 16,777,216 words. Buffer size and texture
dimensions must satisfy both the transport and actual device limits. Original
WGSL validation still precedes substitution, so invalid constant indexing cannot
become legal. Dynamic out-of-bounds source indexing has the graphics contract's
allowed dynamic-error behavior; this bridge does not promise exact cross-API
results for defective source accesses. Function-local captured references are
validated; storage pointer formal parameters still need broader target coverage.

The ES 3.00 lowering also implements the fixed 32-bit count, leading/trailing
zero, reverse, first-bit, extract and insert primitives with bounded integer
operations. Signed/vector shapes retain their checked meanings, including zero,
all-one and clipped offset/count cases. Integer and Boolean vector selection
uses component-wise scalar selection rather than unsupported GLSL mix overloads.
Private helper calls capture operands once and remain inside conditional branches;
creation-time operations retain their original constant phase. These literal
primitive implementations are trusted backend machinery, not checked algebraic
rewrites or evidence of optimal performance. WGSL/WebGPU/native emission remains
unchanged. Cross-domain algorithm and profitability selection remains separate.

Runtime F32-to-I32/U32 conversions in the ES 3.00 path explicitly clamp to the
integer range representable by F32 before truncation: the positive limits are
2147483520 and 4294967040, respectively. This follows the graphics domain's
[WGSL conversion contract](https://www.w3.org/TR/WGSL/#floating-point-conversion),
including scalar and vector shapes; it is not ordinary executable-core F32
conversion. Runtime shift counts are explicitly masked modulo 32 with matching
scalar/vector U32 shapes. The original shader validation and creation-time
operations remain intact, so invalid constant shifts still reject. These literal
target adaptations leave native/WebGPU emission unchanged. Independent finite
conversion and shift expectations match eight raw-word readbacks on each tested
native Metal, browser WebGPU and WebGL2 hardware path. NaN conversions and broader
numeric conformance are outside that finite-input proof.

The WebGL2 path can share repeated calls to the same callee within one source
function. Core derives a bounded control graph from the checked function;
the backend emits one target call site per callee with typed argument/result
slots and a private continuation. Values crossing graph blocks retain their
evaluated snapshots. Source conditions, call order, mutable writes, loop
continuations, switch exits and fragment discard retain their execution sites.
Pointer/handle captures and unsupported control forms keep ordinary emission.
This is literal lowering machinery, with no arithmetic rewrite, convergence,
placement or profitability authority. Native/WebGPU emission is unchanged.

Independent scalar traces cover private writes, captured addresses and loop
exits; five hardware fixtures cover records, matrices, nested arrays and lazy
fragment discard on native Metal, WebGPU and WebGL2. These cases do not prove
the whole lowering. On the tested Apple M2 browser the complete props diagnostic
now renders, but the earlier unified complete scene still loses its context during pipeline
creation. A separate system Metal compilation probe attributes most of the
stall to pipeline compilation; a diagnostic Metal no-inline variant is much
faster, but that attribute is not available through WebGL2. Disabling loop
unrolling did not resolve the stall. Draw-time resource metadata was also
insufficient. Those diagnostics are neither production substitutions nor
whole-game performance acceptance.

An explicit candidate, `ink emit-shader SOURCE --target webgl2 --call-routing
whole-stage -o DIRECTORY`, routes a stage's reachable nonrecursive calls through
one body per function. The dispatcher uses a bounded two-part label: the upper
16 bits select the function, and the lower 16 bits select its entry/block. An
outer function switch contains that function's block switch; calls and returns
retain the same typed frames and continuation labels. This grouping is literal
control transport, not a profitable-selection rule. Each entry is isolated before routing, so unrelated
fragment discard and resource bindings cannot reach it. Core derives the call
forest and typed frame lifetimes: all ancestor frames are disjoint, sibling
frames may reuse slots, and joins reserve the maximum incoming extent. Argument
evaluation precedes entry into a callee; locals are initialized afresh on every
invocation; evaluated values survive intervening calls and mutable writes.
The backend currently requires plain scalar/vector/matrix/fixed aggregate
carriers and rejects pointer/handle captures. Atomics, derivatives, workgroup
convergence and recursive calls have no admission through this mechanism.
The option is experimental and explicit, adds no source syntax, leaves ordinary
native/WebGPU emission unchanged, and does not grant performance acceptance or
automatic selection. Compilation cost, steady-state register/storage costs and
whole-frame outputs must be measured independently before selecting it. The
previous flat full-scene candidate completed the system Metal pipeline diagnostic
in about 162.5 seconds; this does not establish browser frame acceptance. The
grouped candidate is being validated separately.

The later explicit split/integer-grid candidate renders one complete 448×252
entrance on the tested Apple M2 WebGL2 path with all 451,584 RGBA bytes matching
native. The full captured matrix is still open: the split graph matches 133/166
native frames, 28/166 WebGPU frames and 11/166 WebGL2 frames exactly. These are
different acceptance scopes; the entrance milestone does not close the full
scene/lifecycle matrix. Strict shader performance also fails for some measured
metrics, so the candidate has not become the shipped default. Numerical behavior,
data formats and pass changes still need their own contracts and admission.

Real browser WebGPU and WebGL2 presenter
readbacks match the native Metal references in the retained validation suite;
WebGL2 bounds cases also exercise negative and excessive coordinates/mip levels.
Those comparisons establish the tested cases, not general target equivalence.
The full game's thirteen generated GLSL stages compile and all twelve pass pairs
link on the tested WebGL2 hardware. Compilation/linking does not establish game
pixel equivalence or a working application. WebGL2 algorithm alternatives,
quality/layout declarations, complete
application hosts, and joint CPU/GPU/render planning remain unfinished. Studio's
main shaders are authored in Ink; both applications need the full regression
gates. The main game renderer's Ink port has passed the frozen native image matrix,
but its performance gate remains open. Exact image checks do not establish
performance, state/save compatibility or broader device coverage.

The same explicit option is accepted by `ink build-render FRAME_SOURCE FRAME_FUNCTION
--graphics SHADER_SOURCE --target webgl2 --call-routing whole-stage -o DIRECTORY`.
It links the candidate into the checked frame and ordinary generic WebGL2 host.
Other targets and raw `--shader` inputs reject the option. Frame attachment,
resource, recovery and performance obligations are unchanged.
