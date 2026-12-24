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
