module Ink.Depth;
import "std:render" as render;

// Each distinct target extent has its own shared depth attachment.
// Clear starts a layer at 1. Write continues that layer. Test reads without
// writing, e.g. for translucent objects. All three compare less-or-equal.
// Disabled omits the depth attachment, e.g. for a screen-space overlay.
enum Depth { Disabled, Clear, Write, Test, }
record Pass {
    vertex: String, fragment: String, topology: render.Topology, blend: Bool,
    attachments: List<render.Attachment>, bindings: List<render.Binding>, draw: render.Draw, depth: Depth,
}
record Frame { textures: List<render.Texture>, passes: List<Pass>, }

// Fixed-resolution maps, e.g. light-space depth or reflection targets,
// retain their physical size when the presentation surface is resized.
record PixelSize { width: u32, height: u32, }
record SizedTexture { name: String, scale: u32, format: render.TextureFormat, size: Option<PixelSize>, }
record SizedFrame { textures: List<SizedTexture>, passes: List<Pass>, }

fn fixed(name: String, width: u32, height: u32, format: render.TextureFormat) -> SizedTexture {
    return SizedTexture { name: name, scale: 1, format: format, size: Some(PixelSize { width: width, height: height }) };
}

fn relative(texture: render.Texture) -> SizedTexture {
    return SizedTexture { name: texture.name, scale: texture.scale, format: texture.format, size: None };
}

fn layer(pass: render.Pass, depth: Depth) -> Pass {
    return Pass {
        vertex: pass.vertex, fragment: pass.fragment, topology: pass.topology, blend: pass.blend,
        attachments: pass.attachments, bindings: pass.bindings, draw: pass.draw, depth: depth,
    };
}
