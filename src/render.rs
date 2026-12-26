//! Build the fixed-function render host interface from checked Ink values and WGSL.
use crate::{core::CheckedModule, eval, LangResult};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[path = "../hosts/render/schema.rs"]
pub(crate) mod schema;
#[path = "render_instances.rs"]
mod instances;
pub(crate) use instances::prepare_instances;
use schema::{Depth, Extent, Frame, Pass, Resource, TextureFormat};

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum FrameDescription {
    Single(Frame),
    WithFallback { primary: Frame, fallback: Frame },
}

pub fn build(module: &CheckedModule, function: &str, shader: &str, output: &Path) -> LangResult<()> {
    let frame=checked_frame(module,function,shader)?;
    emit(&frame,shader,output)
}

pub(crate) fn checked_frame(module:&CheckedModule,function:&str,shader:&str)->LangResult<Frame>{
    let rendered = eval::call_checked(module, function, vec![], &mut 200_000)?.json();
    frame_from_value(rendered, shader)
}

/// Resolve even previously generated frame data against the current shader.
pub(crate) fn frame_from_value(mut rendered:Value,shader:&str)->LangResult<Frame>{
    normalize(&mut rendered);
    let mut frame = match serde_json::from_value(rendered)
        .map_err(|error| format!("expected a std:render frame: {error}"))?
    {
        FrameDescription::Single(frame) => frame,
        FrameDescription::WithFallback { mut primary, fallback } => {
            primary.fallback = Some(Box::new(fallback));
            primary
        }
    };
    for frame in std::iter::once(&mut frame.passes)
        .chain(frame.fallback.iter_mut().map(|fallback| &mut fallback.passes))
    {
        for pass in frame {
            pass.bindings.sort_by_key(|binding| binding.slot);
        }
    }
    check(&mut frame, shader)?;
    Ok(frame)
}

pub(crate) fn emit(frame:&Frame,shader:&str,output:&Path)->LangResult<()>{
    let data = serde_json::to_string(&frame).map_err(|error| error.to_string())?;
    let shader_js = serde_json::to_string(shader).map_err(|error| error.to_string())?;
    // Both render hosts use the same prefix scan and stable quad scatter.
    // Keep the generated native host self-contained for existing packagers.
    let ordered_quads = include_str!("../hosts/render/ordered_quads.wgsl");
    let scan_js = serde_json::to_string(ordered_quads).map_err(|error| error.to_string())?;
    fs::create_dir_all(output).map_err(|error| error.to_string())?;
    for (filename, content) in [
        ("frame.json", data.clone()),
        ("shader.wgsl", shader.to_owned()),
        ("schema.rs", include_str!("../hosts/render/schema.rs").to_owned()),
        ("render.rs", format!("{}\nconst ORDERED_QUADS: &str = {ordered_quads:?};\n",
            include_str!("../hosts/render/wgpu.rs"))),
        ("render.mjs", format!(
            "const frame = {data};\nconst shader = {shader_js};\nconst orderedQuads = {scan_js};\n{}\n{}",
            include_str!("../hosts/render/instances.mjs"),
            include_str!("../hosts/render/webgpu.mjs"),
        )),
    ] {
        fs::write(output.join(filename), content).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn normalize(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(normalize),
        Value::Object(fields) => {
            for (name, value) in fields.iter_mut() {
                match name.as_str() {
                    "format" | "resource" | "topology" | "depth" => {
                        if let Some((_, variant)) = value.as_str().and_then(|text| text.rsplit_once('.')) {
                            *value = Value::String(variant.to_owned());
                        }
                    }
                    "clear_parameter" | "packed_count" | "index16" | "viewport" | "size" if value.as_object().is_some_and(|object| object.len() == 1) => {
                        if let Some(some) = value.get_mut("Some") {
                            *value = some.take();
                        } else if value.get("None").is_some_and(Value::is_null) {
                            *value = Value::Null;
                        }
                    }
                    _ => normalize(value),
                }
            }
        }
        _ => {}
    }
}

fn identifier(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().enumerate().all(|(index, byte)| {
        byte == b'_' || byte.is_ascii_alphabetic() || (index > 0 && byte.is_ascii_digit())
    })
}

fn check(frame: &mut Frame, shader: &str) -> LangResult<()> {
    use naga::valid::{Capabilities, ValidationFlags, Validator};
    let module = naga::front::wgsl::parse_str(shader)
        .map_err(|error| error.emit_to_string(shader))?;
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module).map_err(|error| error.emit_to_string(shader))?;
    check_frame(frame, &module, &info)?;
    if let Some(fallback) = &mut frame.fallback {
        if fallback.fallback.is_some() {
            return Err("render frame fallback must be a single frame".into());
        }
        check_frame(fallback, &module, &info)?;
    }
    Ok(())
}

// Ink shader modules can contain many disjoint passes. Bindings are
// sparse identifiers in group zero. The portable WebGPU limit applies
// to the identifier, while actual per-pass resources are bounded below.
const RENDER_BINDING_LIMIT: u32 = 1000;
// A sequence of passes may reuse the same targets and bindings. Bound
// its length independently from the number of allocated render textures.
const RENDER_PASS_LIMIT: usize = 128;

// The checked scalar output is an explicit request for a packed RGBA8
// word. Resolve the physical format here, before binding validation, so
// the model and its snapshot identity are independent of the texture ABI.
fn resolve_colors(frame: &mut Frame, module: &naga::Module) -> LangResult<()> {
    use naga::{ScalarKind, TypeInner};
    let mut outputs = BTreeMap::new();
    for pass in &frame.passes {
        let name = &pass.fragment;
        let ep = module.entry_points.iter()
            .find(|ep| ep.stage == naga::ShaderStage::Fragment && ep.name == *name)
            .ok_or_else(|| format!("missing Fragment shader entry {name}"))?;
        let result = ep.function.result.as_ref().ok_or("fragment requires color outputs")?;
        let mut locations = BTreeMap::new();
        let mut insert = |binding: &Option<naga::Binding>, ty| {
            if let Some(naga::Binding::Location { location, .. }) = binding {
                locations.insert(*location, ty);
            }
        };
        insert(&result.binding, result.ty);
        if let TypeInner::Struct { members, .. } = &module.types[result.ty].inner {
            for member in members {
                insert(&member.binding, member.ty);
            }
        }
        if !locations.keys().copied().eq(0..pass.attachments.len() as u32) {
            return Err(format!("fragment {name} must write one color per declared attachment"));
        }
        for (attachment, ty) in pass.attachments.iter().zip(locations.values()) {
            let target = &attachment.target;
            let word = match &module.types[*ty].inner {
                TypeInner::Scalar(s) if *s == naga::Scalar::U32 => true,
                TypeInner::Scalar(s) | TypeInner::Vector { scalar: s, .. }
                    if s.kind == ScalarKind::Float => false,
                _ => return Err(format!("fragment {name} has incompatible output for {target}")),
            };
            if (word && target == "surface")
                || outputs.insert(target.clone(), word).is_some_and(|previous| previous != word)
            {
                return Err(format!("inconsistent render output for {target}"));
            }
        }
    }
    let mut packed = BTreeSet::new();
    for texture in &mut frame.textures {
        if outputs.get(&texture.name) == Some(&true) {
            match texture.format {
                TextureFormat::Rgba8Unorm => {
                    packed.insert(texture.name.as_str());
                    texture.format = TextureFormat::R32Uint;
                }
                TextureFormat::R32Uint => (),
                _ => return Err(format!("packed output requires RGBA8 for {}", texture.name)),
            }
        } else if matches!(texture.format, TextureFormat::R32Uint) {
            return Err(format!("expected a u32 output for {}", texture.name));
        }
    }
    for pass in &mut frame.passes {
        for attachment in &mut pass.attachments {
            if packed.contains(attachment.target.as_str()) {
                // render.clear writes 0xRRGGBBAA. Packed shader words put R in the low byte.
                attachment.rgba = attachment.rgba.swap_bytes();
            }
        }
        for binding in &mut pass.bindings {
            if packed.contains(binding.source.as_str()) && binding.resource == Resource::FloatTexture {
                binding.resource = Resource::UintTexture;
            }
        }
    }
    Ok(())
}

fn check_frame(frame: &mut Frame, module: &naga::Module, info: &naga::valid::ModuleInfo) -> LangResult<()> {
    if frame.retention.is_some() {
        return Err("pass retention must come from checked graphics entries".into());
    }
    if !frame.expansions.is_empty() {
        return Err("buffer expansions must come from checked graphics entries".into());
    }
    if frame.textures.len() > 32 || !(1..=RENDER_PASS_LIMIT).contains(&frame.passes.len()) {
        return Err(format!("render frame requires 1 to {RENDER_PASS_LIMIT} passes and at most 32 textures"));
    }
    resolve_colors(frame, module)?;
    let mut extents = BTreeMap::from([("surface", Extent::Relative([1, 1]))]);
    let mut words = BTreeSet::new();
    for texture in &frame.textures {
        if matches!(texture.format, TextureFormat::R32Uint) {
            words.insert(texture.name.as_str());
        }
        let extent = texture.extent();
        let valid = match extent {
            Extent::Relative(scales) => scales.into_iter().all(|n| (1..=4).contains(&n)),
            Extent::Fixed(pixels) => texture.scale == 1 && texture.height_scale.is_none()
                && pixels.into_iter().all(|n| (1..=16384).contains(&n)),
        };
        if !identifier(&texture.name) || !valid
            || extents.insert(&texture.name, extent).is_some()
        {
            return Err(format!("invalid or duplicate render texture {}", texture.name));
        }
    }
    let mut written = BTreeSet::new();
    let mut buffer_kinds = BTreeMap::new();
    let mut depth_ready = BTreeSet::new();
    for pass in &frame.passes {
        if pass.prepare.is_some() || pass.quad_vertex.is_some() {
            return Err("instance stages must come from checked graphics entries".into());
        }
        check_shader(pass, module, info)?;
        let mut targets = BTreeSet::new();
        if pass.attachments.is_empty() || pass.attachments.len() > 4 || pass.bindings.len() > 16 {
            return Err("render pass requires one to four color attachments and at most sixteen bindings".into());
        }
        let mut target_extent = None;
        for attachment in &pass.attachments {
            let target = attachment.target.as_str();
            let extent = extents.get(target).ok_or_else(|| format!("unknown render target {target}"))?;
            if words.contains(target) && (pass.blend || attachment.clear_parameter.is_some()) {
                return Err(format!("R32Uint target {target} requires an unblended pass and a constant clear word"));
            }
            if !targets.insert(target) || target_extent.is_some_and(|previous| previous != extent)
                || attachment.clear_parameter.as_deref().is_some_and(|name| !identifier(name))
                || (attachment.load && (attachment.clear_parameter.is_some() || !written.contains(target)))
            {
                return Err(format!("invalid attachment {target} in {}", pass.fragment));
            }
            target_extent = Some(extent);
        }
        let extent = *target_extent.expect("at least one checked attachment");
        if pass.depth == Depth::Clear {
            depth_ready.insert(extent);
        } else if !pass.depth.disabled() && !depth_ready.contains(&extent) {
            return Err(format!("depth requires a prior Clear pass of the same extent in {}", pass.fragment));
        }
        if let Some(viewport) = pass.viewport {
            let Extent::Relative([width, height]) = extent else {
                return Err(format!("relative viewport on fixed render target in {}", pass.fragment));
            };
            if viewport.width == 0 || viewport.height == 0
                || viewport.x.checked_add(viewport.width).is_none_or(|end| end > width)
                || viewport.y.checked_add(viewport.height).is_none_or(|end| end > height)
            {
                return Err(format!("viewport exceeds render target in {}", pass.fragment));
            }
        }
        let mut slots = BTreeSet::new();
        for binding in &pass.bindings {
            let source = binding.source.as_str();
            if !identifier(source) || binding.slot >= RENDER_BINDING_LIMIT || !slots.insert(binding.slot)
                || !(binding.vertex || binding.fragment)
            {
                return Err(format!("invalid render binding {} in {}", binding.slot, pass.fragment));
            }
            if binding.resource.is_texture() {
                if source == "surface" || !written.contains(source) || targets.contains(source) {
                    return Err(format!("texture {source} must come from a prior pass and cannot be its own target"));
                }
                if words.contains(source) != (binding.resource == Resource::UintTexture) {
                    return Err(format!("texture {source} has an incompatible sample type"));
                }
            } else if extents.contains_key(source)
                || buffer_kinds.insert(source, binding.resource).is_some_and(|previous| previous != binding.resource)
            {
                return Err(format!("inconsistent render buffer {source}"));
            }
        }
        if let Some(indices) = &pass.draw.index16 {
            let source = pass.draw.packed_count.as_ref().ok_or("missing indexed draw packet")?;
            if pass.draw.vertices != 0 || pass.draw.instances != 0
                || !matches!(pass.topology, schema::Topology::Triangles)
            {
                return Err(format!("indexed draws require triangle lists in {}", pass.fragment));
            }
            // The index stream and command packet are used by the renderer
            // itself. Neither has to be declared as a shader binding.
            for name in [indices, source] {
                if !identifier(name) || extents.contains_key(name.as_str())
                    || buffer_kinds.insert(name.as_str(), Resource::ReadOnlyStorage)
                        .is_some_and(|kind| kind != Resource::ReadOnlyStorage)
                {
                    return Err(format!("invalid indexed draw buffer {name}"));
                }
            }
        } else if pass.draw.vertices == 0
            || match &pass.draw.packed_count {
                Some(source) => pass.draw.instances != 0 || buffer_kinds.get(source.as_str()) != Some(&Resource::ReadOnlyStorage),
                None => pass.draw.instances == 0,
            }
        {
            return Err(format!("invalid draw in {}", pass.fragment));
        }
        written.extend(targets);
    }
    if !written.contains("surface") {
        return Err("render frame must write the surface".into());
    }
    Ok(())
}

fn check_shader(pass: &Pass, module: &naga::Module, info: &naga::valid::ModuleInfo) -> LangResult<()> {
    use naga::{AddressSpace, ImageClass, ImageDimension, ScalarKind, ShaderStage, StorageAccess, TypeInner};
    let mut active = BTreeSet::new();
    for (name, stage) in [(&pass.vertex, ShaderStage::Vertex), (&pass.fragment, ShaderStage::Fragment)] {
        let index = module.entry_points.iter().position(|entry| entry.name == *name && entry.stage == stage)
            .ok_or_else(|| format!("missing {stage:?} shader entry {name}"))?;
        let entry = info.get_entry_point(index);
        for (handle, global) in module.global_variables.iter() {
            if entry[handle].is_empty() {
                continue;
            }
            let Some(binding) = &global.binding else { continue };
            let valid = binding.group == 0 && pass.bindings.iter().any(|declared| {
                declared.slot == binding.binding
                    && (if stage == ShaderStage::Vertex { declared.vertex } else { declared.fragment })
                    && match declared.resource {
                        Resource::Uniform => global.space == AddressSpace::Uniform,
                        Resource::ReadOnlyStorage => global.space == (AddressSpace::Storage { access: StorageAccess::LOAD }),
                        Resource::FloatTexture => matches!(module.types[global.ty].inner,
                            TypeInner::Image { dim: ImageDimension::D2, arrayed: false,
                                class: ImageClass::Sampled { kind: ScalarKind::Float, multi: false } }),
                        Resource::UintTexture => matches!(module.types[global.ty].inner,
                            TypeInner::Image { dim: ImageDimension::D2, arrayed: false,
                                class: ImageClass::Sampled { kind: ScalarKind::Uint, multi: false } }),
                    }
            });
            if !valid {
                return Err(format!("shader entry {name} has no compatible render binding at group {} slot {}", binding.group, binding.binding));
            }
            active.insert(binding.binding);
        }
    }
    if pass.bindings.iter().any(|binding| !active.contains(&binding.slot)) {
        return Err(format!("render pass {} declares unused bindings", pass.fragment));
    }
    Ok(())
}
