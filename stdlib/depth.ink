module Ink.Depth;
import "std:render" as render;

// One depth attachment per frame, shared by all unit-scale depth passes.
// Clear starts a layer at 1. Write continues that layer. Test reads without
// writing, e.g. for translucent objects. All three compare less-or-equal.
// Disabled omits the depth attachment, e.g. for a screen-space overlay.
enum Depth { Disabled, Clear, Write, Test, }
record Pass {
    vertex: String, fragment: String, topology: render.Topology, blend: Bool,
    attachments: List<render.Attachment>, bindings: List<render.Binding>, draw: render.Draw, depth: Depth,
}
record Frame { textures: List<render.Texture>, passes: List<Pass>, }
fn layer(pass: render.Pass, depth: Depth) -> Pass {
    return Pass {
        vertex: pass.vertex, fragment: pass.fragment, topology: pass.topology, blend: pass.blend,
        attachments: pass.attachments, bindings: pass.bindings, draw: pass.draw, depth: depth,
    };
}
