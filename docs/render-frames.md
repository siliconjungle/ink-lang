# Render frames

Import `std:render` to describe a sequence of raster passes once. A pure
zero-argument function returns a checked `render.Frame`. In the local graphics
integration, author the shaders in Ink too:

```sh
ink build-render examples/graphics/frame.ink frame \
  --graphics examples/graphics/present.ink --target wgpu -o build/render
ink build-render examples/graphics/frame.ink frame \
  --graphics examples/graphics/present.ink --target webgl2 -o build/render-webgl2
```

These development examples require the [typed graphics compiler](graphics-source.md)
and are not yet a coherent published package release. The same checked source
can emit WGSL for wgpu/WebGPU or GLSL ES 3.00 for admitted WebGL2 raster work.
The optional raw `--shader scene.wgsl` input remains available for existing
integrations; handwritten WGSL is not required by the source-authoring path.
See [current development](current-development.md) for complete game/Studio and
platform acceptance boundaries. [build-app](applications.md) additionally
assembles the ordinary Ink application state/event/command loop and generic hosts.

A frame declares temporary color textures at integer multiples of the output
size or at fixed pixel dimensions. The adapter supplies the texture view named `surface`. Each pass
specifies its shader entries, topology, premultiplied blending, attachments,
resources, and draw. An attachment can clear to a packed RGBA8 color, clear
to a named value supplied by the adapter, or load the preceding pass's image.
The builder checks the WGSL module, shader slots and stages, output locations,
attachment sizes, and order of texture reads and writes.

For exact object IDs or packed shadow layers, write a scalar `u32` to
an offscreen `Rgba8Unorm` attachment. Every writer must use this form.
Keep the ordinary image binding (`Resource.FloatTexture`) in the frame.
The compiler resolves the attachment and its readers to `R32Uint` and
`UintTexture` in the host plan. Read `textureLoad(map, cell, 0).x` from a
`Texture2D<u32>`. Red occupies the low byte of a packed shader word, as in
`pack4x8unorm`. The usual `render.clear("labels", 0xRRGGBBAA)` color
therefore reads back as `0xAABBGGRR`.
`render.load` preserves the preceding contents. Blending and named color
clears are rejected on these targets. The two passes in
[words.ink](../examples/graphics/words.ink) test both a write and a
preserved clear value. The result should be solid green.

A `ViewportFrame` can scale a texture's width and height independently and
restrict a draw to an integer rectangle measured in output-size units. The
hosts encode consecutive draws that load the same attachments in one render
pass. This lets several viewport regions of an atlas share the same attachments.
`ViewportFrameWithFallback` selects a checked separate frame when its primary
textures exceed the device limits.

Use `render.direct(vertices, instances)` for a fixed draw or
`render.packed(vertices, "name")` to use the leading u32 of a resident
Ink GPU list as the instance count. Bind that same list as read-only storage
and supply its buffer with `COPY_SRC` usage. The generated renderer patches the
draw arguments on the GPU and reuses them across passes with the same source
and vertex count. It retains draw arguments, textures, and pipelines across
frames. On wgpu backends without this indirect path, callers supply an upper
bound for the draw and the shader must discard instances past the list count.

Rust includes the generated `render.rs` module alongside the other build
artifacts. It uses its generated pinned wgpu, serde and serde_json dependencies. WebGPU imports
`createRenderFrame` from the generated `render.mjs`. Create a frame when the
surface size or format changes, bind named buffers when their allocations
change, then encode its draws into an existing command encoder. Compute and
raster can share a device and resident buffers. Applications still control
the surface, command submission, and any ordering relative to work outside
the frame.

A frame may contain 1 to 128 passes and up to 32 render textures. Passes
can load targets that earlier passes wrote and share their depth buffers
when the extents match.

The current binding model uses group zero and supports uniform buffers,
read-only storage buffers, and 2D float textures addressed with
`textureLoad`. Each pass declares up to sixteen bindings. Slot numbers
are logical IDs between 0 and 999, and may be sparse. The capacity of a
pass depends on the resources it uses, even when other passes in the
shader module use hundreds of distinct IDs.

Graphics blocks can refer to a resource in an imported module by its
qualified name. For example, after `import "sun.ink" as sun;`, a
fragment in another module can call `textureLoad(sun.front, cell, 0)`
using the texture declared in `sun.ink`. The compiler checks the name
against the module's top-level declarations. Both modules use the same
binding and its original slot. The pass still needs to declare that
slot with the appropriate stage and resource kind.

These frames use procedural vertices and color attachments. Use
`std:depth` for a depth attachment shared by passes of the same extent.
`depth.SizedFrame` accepts `depth.fixed("light", 1280, 1280, format)` alongside
`depth.relative(scene)`, where `scene` is a regular `render.Texture`. Each
fixed dimension must be between 1 and 16384 and fit the device. A fixed
target uses scale 1 and its full pixel rectangle. Relative viewports are
only valid for scaled targets.

Start each extent with `depth.Depth.Clear` before using `Write` or `Test`.
A 512 × 512 fixed target and a 512 × 512 window keep separate depth
attachments even when their physical sizes happen to match. All color
attachments of a pass must agree on both sizing mode and dimensions.
Stencil attachments, vertex buffers, samplers, and compute scheduling
remain outside this interface.

The driver fixture combines fixed and relative color targets, including
two equal-sized targets with distinct depth and a non-square strip.
The fixed and relative triangles have opposite winding. Their fragments
check both values of `@builtin(front_facing)`. On WebGL2 the vertex
adapter reflects clip Y to preserve logical texture rows, so the host
sets clockwise winding to preserve the source triangle's facing.
It checks every channel after two draws in WebGPU, WebGL2 and native
wgpu, including recovery of the native device. Install the browser test
dependencies under `bench/gpu`, then run the following commands.

```sh
ink build-app tests/target_extents.ink configuration step --frame frame --target all -o build/target-extents
node tools/verify_target_extents.mjs build/target-extents
```

## Numerical domains and open planning work

A frame names an authored pass graph and resource formats. ABI codecs preserve
logical scalar words while adapting required physical layouts, including WebGL2
uniforms and read-only word textures. Capability checks and authored fallbacks do
not prove a pass/format/precision change correct or profitable. Native shader
numerics differ from ordinary exact CPU arithmetic; conversion between them is
not an implicit rewrite. General quality/refinement proofs, automatic joint
CPU/GPU/layout/boundary selection and rendering/learning integration remain open.
A passing frame fixture is not complete application or performance acceptance.

## Optional native drawing paths

A typed native build recognises a pair of additional graphics entries for
a vertex function `blade`. Their names are `prepare_blade` (compute) and
`prepared_blade` (vertex). The original entry stays in the render graph.
Both vertices must return the same type. Provide both entries together.

* Give the compute entry a fixed, one-dimensional workgroup of 1 to 256
  invocations. The host rounds the active instance count up to whole
  workgroups. Guard excess invocations. Write every field the vertex entry
  reads for each active instance, including hidden instances.
* Use the existing pass inputs and one fixed-size scratch array in group
  zero. Declare a read-write binding for the compute entry and a separate
  read-only binding of the identical array type for the vertex entry.
  The host binds the same allocation at those two slots.
* Storage is limited to 128 MiB per pass and 256 MiB per frame and must fit
  the device and dispatch limits. The ordinary draw handles larger instance
  counts and devices without the required resources. WebGL2 applications
  must use graphics source without writable storage.

Compilation checks resource interfaces. The author must check that both
paths produce the same image and that the saved work exceeds the cost of
the dispatch, scratch storage and repeated vertex reads.

For four-vertex triangle strips, `banked_blade` lets one indexed draw cover
16,384 ordered quads per instance. Its arguments are the vertex index and
the bank index. The corner is `i & 3u` and the original instance is
`(bank << 14u) + (i >> 2u)`. The host issues a shorter draw for a partial
bank. If the vertex also uses instance preparation, supply
`banked_prepared_blade` with the same resources as `prepared_blade`.

For an opaque terrain pass that clears depth, use `backdrop_land` in
place of `banked_land` to let native renderers paint visible ground last.
The entry uses the same corner and bank arguments. Keep the source
`land` vertex for other targets. Every visible terrain fragment must
have a stored depth strictly below the far clear value of 1. The host
uses strict depth comparison and reverses triangle submission, including
both triangles in each strip. This preserves the winner at equal depth.
It moves the terrain only past consecutive opaque depth writers that
load the same attachments. Fragment caches are compatible. Vertex,
visibility and index preparation require the ordinary banked entry.

A triangle list can use an `index_model` compute entry and an
`indexed_model` vertex in place of the `model` vertex. Write a fixed
array of u32 indices, one row of the original vertex count per instance.
The invocation's x coordinate is the corner and y is the instance number.
Guard excess x lanes when the row width does not divide evenly into
workgroups. The vertex index must encode everything needed to reconstruct
the vertex, including its original instance. Share a vertex only where all
attributes agree. The host reads this array directly as an index buffer.

For a fragment named `grass`, `bake_grass` and `cached_grass` can prepare
a lookup table with the same two-binding convention as instance preparation.
The compute entry runs across the entire fixed array, independent of the
instance count. It may read uploaded buffers. Render textures are excluded.
The application host rebuilds the table on first use, after a write to any
of those buffers, and after recovery. Other wgpu hosts can opt into reuse
by calling `track_writes()` on the bindings and `invalidate(name)` after
each write, including updates between presentations. Without tracking,
each draw computes the table. A pass may select one compute entry pair.

### Selecting a prepared fragment

An application can supply a second fragment when some work is unnecessary
for specific input values. For `cached_grass`, declare `fast_cached_grass`
with the same arguments and result, and declare its condition in the
graphics block. For an indexed or prepared vertex, use the original
fragment name after `fast_`. For example, a scene with one camera and no
cutout mask could use the following condition.

```ink
fn when_fast_cached_grass()->Bool {
    return (view.screen.x==1.0) & ((flags[0u] & 1u)==0u);
}
```

Use one return expression with up to eight equality tests joined by
eager `&`. On the left, use a field or constant element of a uniform or
read-only storage buffer in the pass. An unsigned word can have a literal
bit mask. On the right, use a u32 or f32 literal. The compiler derives
offsets from the checked shader layout. Textures, expanded tables,
dynamic indices and shader calls cannot drive selection.

The native host checks the current uploaded words before each draw.
Missing values, different float bits and count-only hosts use the
ordinary prepared fragment. Both entries share the same geometry, tables
and draw order. The author is responsible for image equivalence whenever
the condition holds. Test entering and leaving the condition.

### Specializing contiguous indexed draws

A prepared indexed draw can further specialize the fast fragment for
groups of adjacent instances. For a fragment named `finish`, declare
`span_finish` with the original fragment signature, in addition to
`fast_finish` and its fixed condition. Supply the per-instance test in
the same graphics block.

```ink
fn when_span_finish(j:u32)->Bool {
    return (jobs[2u+j] & 512u)==512u;
}
```

The native host first tests `when_fast_finish`. If it passes, the host
checks one uploaded word per instance. Use a bound, read-only runtime
array of u32 words. Index it by the zero-based instance number, with an
optional unsigned constant offset. An optional mask and the comparison
value must also be unsigned literals. The compiler rejects other
expressions. A missing word or an overflowing offset uses `fast_finish`.

Adjacent instances with the same result form one draw. The host changes
only the fragment pipeline and the range in the existing index buffer.
Instance order, triangle order and index values are unchanged. This works
best with long runs. Ensure the indexed geometry actually corresponds
to the tested words for every view covered by the fixed condition.

### Ordered visible quads

When a prepared, banked strip has many hidden instances, its compute
entry can also write a visibility mask. For `prepare_blade`, name this
binding `visible_blade`. Use a group-zero read-write storage array of
atomic u32 words, one word per 32 instances rounded up. Its capacity is
determined by the scratch array. Guard all rounded lanes before setting
bits. The host clears the mask before each dispatch.

```ink
atomicOr(&visible_blade[j>>5u],1u<<(j&31u));
```

Set the bit for each instance that produces a quad. Hidden instances
can now skip writing their other fields. The device counts the set bits
and emits indices in ascending instance order, preserving strip winding
and transparent blending. The banked prepared vertex receives the full
corner address and bank zero for this indirect draw. Keep the unprepared
path available for devices with fewer storage slots.

### Expanding uploaded tables

For a read-only runtime-sized storage array named `colors`, an optional
compute entry named `expand_colors` can extend the array once per upload.
Read `colors` and any other required read-only storage arrays from the
checked render passes. Each input must identify one application buffer.
Write one fixed-size array of the same element type and stride at a
different group-zero binding. Use a fixed one-dimensional workgroup
of at most 256 invocations. Each index must be safe to compute without
reading another invocation's result.

The original and prepared passes share the expanded binding. Retain the
original elements in the prefix and test `arrayLength(&colors)` before
using the extra data. On an unsupported device, or when the original
allocation already fills the requested capacity, the original buffer
stays bound. Packed draw counters cannot be expanded.

Expansion kernels always read the original buffers. An update to any
input invalidates the expansion and dependent fragment tables. Device
recovery starts with a new set of bindings. Expanded tables, instance
arrays, masks and indirect index buffers share the frame storage budget.

### Reusing prepared data

With write tracking enabled, vertex and index preparation can reuse the
previous result if every input comes from a buffer and the instance
count is unchanged. Any write to an input, including an input of an
expanded table, forces recomputation before the next draw. Texture
inputs always require fresh preparation. Distinct passes may share one
index buffer only when their kernel, input bindings, vertex and instance
counts, and packed count source match. Each pass still uses its own
vertex shader inputs, so a moving light can reuse an unchanged mesh
index buffer while generating new shadow coordinates.

To use one prepared vertex table for multiple views, name the compute
entry `prepare_body` and the vertex entries `prepared_silhouette_using_body`
and `prepared_clothing_using_body`. Here `silhouette` and `clothing` are
the original vertex entries. The compiler checks each view independently.
The prepared result has to match the original result for that view. Use
either the shared name or the ordinary per-entry name, never both.

With tracking, views using the same kernel, uploaded input bindings,
table size and draw counts share one allocation and one dispatch until
an input changes. A different packed count source, texture inputs or a
visibility mask keep the tables separate. Each view still counts towards
the frame storage budget, including on devices without sharing.

### Retaining offscreen passes

The native typed build records where an offscreen prefix can end. Its
color targets must survive all later writes. For every depth extent, the
first later use must clear depth. The surface always draws. A light map
can therefore survive a camera move without relying on a declaration by
the application.

Each uploaded input names its earliest affected pass. This includes
packed draw counts, expanded tables, preparation kernels, alternate
entries and fragment selection tests. For direct uniform field reads the
compiler follows calls and checks the field ranges against WGSL layout.
The host compares the uploaded bits of those words. A whole-structure
load or unresolved selection makes the entire buffer a dependency.
Unavailable words force the dependent passes to run.

Only callers using both `track_writes` and `draw_with_inputs` reuse
offscreen passes. Invalidate after every write, including updates on
steps with no presentation. Submit every recorded draw in order.
Switching bindings, a count-only draw, resize or device recovery forces
a new full draw. Reuse requires no extra color or depth allocation.
