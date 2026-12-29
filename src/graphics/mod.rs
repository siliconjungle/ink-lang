//! Trusted graphics source. The CPU graph and the shader graph have separate
//! type systems. Naga checks the complete generated WGSL before any target runs.
use crate::{
    development::maps::ShaderMaps,
    modules::{tokens, Token},
    LangResult,
};
use naga::{
    valid::{Capabilities, ModuleInfo, ValidationFlags, Validator},
    Module,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    ops::Range,
    path::Path,
};
#[cfg(test)]
mod tests;
mod words;
/// A WGSL file supplied directly to either render entry point. Generated
/// shaders can include many passes, even when each source module is small.
pub const MAX_EXTERNAL_WGSL_BYTES: usize = 16_000_000;

pub(crate) struct Unit<'a> {
    pub path: &'a Path,
    pub source: &'a str,
    pub regions: &'a [Range<usize>],
    pub aliases: BTreeMap<&'a str, &'a str>,
    pub module: &'a str,
}
pub struct Program {
    pub wgsl: String,
    pub module: Module,
    pub info: ModuleInfo,
    pub origins: Vec<Value>,
}

fn name<'a>(words: &'a [Token], at: usize) -> &'a str {
    words.get(at).map(|t| t.text.as_str()).unwrap_or("")
}

// WGSL reserves words such as "move" and "active" for future use. They
// are ordinary Ink identifiers. Escape private bindings at the token
// boundary, without changing public entry points, attributes or members.
fn private_spellings(
    words: &[Token],
    imports: &BTreeMap<&str, BTreeSet<String>>,
) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    let mut braces = 0usize;
    let mut signature = false;
    for (i, token) in words.iter().enumerate().skip(2) {
        let id = token.text.as_str();
        match id {
            "fn" if braces == 0 => signature = true,
            "{" => {
                braces += 1;
                signature = false;
            }
            "}" => braces = braces.saturating_sub(1),
            _ => {}
        }
        let declaration = match name(words, i - 1) {
            "let" | "var" | "const" => braces > 0,
            ">" if braces > 0 && i >= 4 => name(words, i - 4) == "var"
                && name(words, i - 3) == "<" && name(words, i - 2) == "function",
            _ => signature && name(words, i + 1) == ":",
        };
        if !declaration || !naga::keywords::wgsl::RESERVED_SET.contains(id)
            || result.contains_key(id)
        {
            continue;
        }
        // Keep actual language keywords as syntax, including booleans.
        if matches!(id, "alias" | "break" | "case" | "const" | "const_assert"
            | "continue" | "continuing" | "default" | "diagnostic" | "discard"
            | "else" | "enable" | "false" | "fn" | "for" | "if" | "let"
            | "loop" | "override" | "requires" | "return" | "struct" | "switch"
            | "true" | "var" | "while")
        {
            continue;
        }
        let mut suffix = 0;
        let escaped = loop {
            let candidate = format!("inkLocal_{id}_{suffix}");
            if !words.iter().any(|t| t.text == candidate)
                && !imports.values().any(|names| names.contains(&candidate))
            {
                break candidate;
            }
            suffix += 1;
        };
        result.insert(id.to_owned(), escaped);
    }
    result
}

// Preserve original whitespace and line numbering. Only syntax at known token
// boundaries is translated. No search/replace in comments, literals or substrings.
fn lower(
    unit: &Unit,
    region: &str,
    imports: &BTreeMap<&str, BTreeSet<String>>,
) -> LangResult<String> {
    let words = tokens(region, 8_000_000)?;
    let private = private_spellings(&words, imports);
    let mut edits: BTreeMap<usize, (usize, String)> = BTreeMap::new();
    let mut depth = 0;
    let mut i = 2;
    let end = words.len() - 1;
    let mut return_attributes = Vec::new();
    let mut pending = false;
    while i < end {
        let token = &words[i];
        let text = token.text.as_str();
        let next = name(&words, i + 1);
        let previous = name(&words, i - 1);
        if depth == 0
            && !pending
            && text == "@"
            && matches!(next, "location" | "builtin" | "interpolate" | "invariant")
        {
            let mut last = i + 1;
            if name(&words, i + 2) == "(" {
                last = words[i + 3..]
                    .iter()
                    .position(|t| t.text == ")")
                    .map(|j| j + i + 3)
                    .ok_or("unterminated graphics return attribute")?;
            }
            let end = words[last].end;
            return_attributes.push(region[token.start..end].to_owned());
            edits.insert(token.start, (end, String::new()));
            i = last + 1;
            continue;
        }
        if depth == 0 && text == "fn" {
            pending = true;
        }
        if depth == 0 && pending && text == ">" && previous == "-" && !return_attributes.is_empty()
        {
            edits.insert(
                token.start,
                (token.end, format!("> {} ", return_attributes.join(" "))),
            );
            return_attributes.clear();
        }
        if text == "{" {
            if depth == 0 && !return_attributes.is_empty() {
                return Err("graphics return attributes require a result".into());
            }
            depth += 1;
            pending = false;
        } else if text == "}" {
            depth -= 1;
        }
        if next == "." && previous != "." {
            if let Some(module) = unit.aliases.get(text) {
                let item = name(&words, i + 2);
                if !imports[*module].contains(item) {
                    return Err(format!("unknown graphics member {text}.{item}"));
                }
                edits.insert(token.start, (words[i + 1].end, String::new()));
                i += 2;
                continue;
            }
        }
        let replace = match text {
            _ if (depth > 0 || pending) && previous != "." && previous != "@"
                && previous != "fn" && private.contains_key(text) => private[text].as_str(),
            "record" if depth == 0 => "struct",
            "texture" if depth == 0 && previous != "<" => "var",
            "uniform" if depth == 0 && previous != "<" => "var<uniform>",
            "storage" if depth == 0 && previous != "<" => "var<storage,read>",
            "sampler" if depth == 0 && previous != ":" => "var",
            "Vec2" => "vec2",
            "Vec3" => "vec3",
            "Vec4" => "vec4",
            "Mat2" => "mat2x2",
            "Mat3" => "mat3x3",
            "Mat4" => "mat4x4",
            "Array" => "array",
            "Texture2D" => "texture_2d",
            "Sampler" => "sampler",
            "Bool" => "bool",
            "reinterpret" => "bitcast",
            _ => "",
        };
        if !replace.is_empty() {
            edits.insert(token.start, (token.end, replace.into()));
        }
        i += 1;
    }
    if !return_attributes.is_empty() {
        return Err("unattached graphics attribute".into());
    }
    let mut out = String::new();
    let mut from = words[1].end;
    for (start, (end, sub)) in edits {
        if start < from {
            return Err("overlapping graphics syntax".into());
        }
        out.push_str(&region[from..start]);
        out.push_str(&sub);
        from = end;
    }
    out.push_str(&region[from..words[end].start]);
    Ok(out)
}

pub(crate) fn compile<'a>(units: impl Iterator<Item = Unit<'a>>) -> LangResult<Option<Program>> {
    let units: Vec<_> = units.collect();
    if units.is_empty() {
        return Ok(None);
    }
    let mut symbols = BTreeMap::new();
    for unit in &units {
        let mut names = BTreeSet::new();
        for region in unit.regions {
            let words = tokens(&unit.source[region.clone()], 8_000_000)?;
            // Only declarations at the top of a graphics block are members.
            // An imported texture or buffer resolves just like a function.
            // Do not expose a field, parameter or function-local variable.
            let mut depth = 0usize;
            for (i, token) in words.iter().enumerate() {
                let first = match token.text.as_str() {
                    "{" => {
                        depth += 1;
                        continue;
                    }
                    "}" => {
                        depth = depth.saturating_sub(1);
                        continue;
                    }
                    _ if depth != 1 => continue,
                    "fn" | "record" | "struct" | "const" | "alias" | "override" => i + 1,
                    "var" if name(&words, i + 1) == "<" => {
                        // WGSL var<address_space[, access_mode]> identifier.
                        let Some(end) =
                            (i + 2..words.len().min(i + 6)).find(|&j| name(&words, j) == ">")
                        else {
                            continue;
                        };
                        end + 1
                    }
                    "var" | "uniform" | "storage" | "texture" | "sampler"
                        if name(&words, i + 2) == ":" =>
                    {
                        i + 1
                    }
                    _ => continue,
                };
                if let Some(member) = words.get(first) {
                    names.insert(member.text.clone());
                }
            }
        }
        symbols.insert(unit.module, names);
    }
    let mut wgsl = String::new();
    let mut origins = vec![];
    let mut lines = 0;
    for unit in &units {
        let mut prev = 0;
        let mut line = 0;
        for region in unit.regions {
            let shader = lower(unit, &unit.source[region.clone()], &symbols)
                .map_err(|e| format!("{}: {e}", unit.path.display()))?;
            line += unit.source[prev..region.start]
                .bytes()
                .filter(|b| *b == 10)
                .count();
            prev = region.start;
            origins.push(json!({"module":unit.module,"source_line":line,"generated_line":lines}));
            lines += shader.bytes().filter(|b| *b == 10).count() + 1;
            wgsl.push_str(&shader);
            wgsl.push('\n');
        }
    }
    validate(wgsl, origins).map(Some).map_err(|error| {
        format!(
            "graphics in {}: {error}",
            units
                .iter()
                .map(|u| u.path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}
pub fn validate(wgsl: String, origins: Vec<Value>) -> LangResult<Program> {
    let module = naga::front::wgsl::parse_str(&wgsl).map_err(|e| e.emit_to_string(&wgsl))?;
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .map_err(|e| e.emit_to_string(&wgsl))?;
    Ok(Program {
        wgsl,
        module,
        info,
        origins,
    })
}
impl Program {
    pub fn identity(&self) -> String {
        format!("{:x}", Sha256::digest(self.wgsl.as_bytes()))
    }
    pub fn glsl(&self, selected: Option<&BTreeSet<String>>) -> LangResult<Value> {
        let Some(names) = selected else {
            let portable = words::for_gl(self, None)?;
            let shader = portable.as_ref().unwrap_or(self);
            return Self::gl_entries(&shader.module, &shader.info, None, self.identity());
        };
        // Derive reachability from the complete, validated shader graph.
        // Compute preparation can share a source file with portable stages,
        // but only the latter's dependencies are part of a WebGL2 pipeline.
        let mut module = self.module.clone();
        module
            .entry_points
            .retain(|entry| names.contains(&entry.name));
        if names.is_empty() || module.entry_points.len() != names.len() {
            return Err("missing WebGL2 entry points".into());
        }
        naga::compact::compact(&mut module, naga::compact::KeepUnused::No);
        let lowered;
        let text = if let Some(shader) = words::for_gl(self, Some(&module))? {
            // Translation adds texture helpers. Recompute the closure
            // from these same roots before generating the GLSL stages.
            module = shader.module;
            module
                .entry_points
                .retain(|entry| names.contains(&entry.name));
            naga::compact::compact(&mut module, naga::compact::KeepUnused::No);
            lowered = shader.wgsl;
            &lowered
        } else {
            &self.wgsl
        };
        let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .map_err(|e| e.emit_to_string(text))?;
        Self::gl_entries(&module, &info, selected, self.identity())
    }
    fn gl_entries(
        module: &Module,
        info: &ModuleInfo,
        selected: Option<&BTreeSet<String>>,
        identity: String,
    ) -> LangResult<Value> {
        use naga::back::glsl::*;
        let options = Options {
            version: Version::Embedded {
                version: 300,
                is_webgl: true,
            },
            ..Default::default()
        };
        let mut stages = BTreeMap::new();
        for entry in &module.entry_points {
            if selected.is_some_and(|s| !s.contains(&entry.name)) {
                continue;
            }
            if !matches!(
                entry.stage,
                naga::ShaderStage::Vertex | naga::ShaderStage::Fragment
            ) {
                return Err(format!(
                    "WebGL2 does not support {:?} entry {}",
                    entry.stage, entry.name
                ));
            }
            let pipeline = PipelineOptions {
                shader_stage: entry.stage,
                entry_point: entry.name.clone(),
                multiview: None,
            };
            // The GLSL writer filters globals per stage, but can still emit
            // helpers for unrelated roots that use a subset of these globals.
            // Link each stage from its own entry before writing and reflecting:
            // compaction remaps resource handles as well as function handles.
            let mut stage;
            let stage_info;
            let (module, info) = if module.entry_points.len() > 1 {
                stage = module.clone();
                stage
                    .entry_points
                    .retain(|root| root.name == entry.name && root.stage == entry.stage);
                naga::compact::compact(&mut stage, naga::compact::KeepUnused::No);
                stage_info = Validator::new(ValidationFlags::all(), Capabilities::empty())
                    .validate(&stage)
                    .map_err(|e| format!("WebGL2 entry {}: {e}", entry.name))?;
                (&stage, &stage_info)
            } else {
                (module, info)
            };
            let mut source = String::new();
            let meta = Writer::new(
                &mut source,
                module,
                info,
                &options,
                &pipeline,
                Default::default(),
            )
            .and_then(|mut writer| writer.write())
            .map_err(|e| format!("WebGL2 entry {}: {e}", entry.name))?;
            let mut resources = BTreeMap::new();
            let mut register = |handle, kind: &str, name: String| -> LangResult<()> {
                let var: &naga::GlobalVariable = &module.global_variables[handle];
                let bind = var
                    .binding
                    .as_ref()
                    .ok_or("missing shader resource binding")?;
                let key = format!("{}:{}", bind.group, bind.binding);
                resources.insert(
                    key,
                    json!({"group":bind.group,"slot":bind.binding,"kind":kind,"name":name}),
                );
                Ok(())
            };
            for (handle, name) in meta.uniforms {
                register(handle, "uniform", name)?;
            }
            for (name, mapping) in meta.texture_mapping {
                register(mapping.texture, "texture", name)?;
            }
            stages.insert(&entry.name,json!({"stage":format!("{:?}",entry.stage),"source":source,"resources":resources.into_values().collect::<Vec<_>>()}));
        }
        if stages.is_empty() || selected.is_some_and(|s| s.len() != stages.len()) {
            return Err("missing WebGL2 entry points".into());
        }
        Ok(json!({"schema":1,"wgsl_sha256":identity,"stages":stages}))
    }
    pub fn emit(&self, target: &str, out: &Path) -> LangResult<()> {
        self.emit_mapped(target, out, None)
    }
    fn emit_mapped(
        &self,
        target: &str,
        out: &Path,
        maps: Option<&ShaderMaps<'_>>,
    ) -> LangResult<()> {
        let mut receipt = json!({"schema":1,"wgsl_sha256":self.identity(),"origins":self.origins,"target":target,
            "entries":self.module.entry_points.iter().map(|e|json!({"name":e.name,"stage":format!("{:?}",e.stage),"workgroup_size":e.workgroup_size})).collect::<Vec<_>>()});
        let mut files = Vec::new();
        let mut webgl = None;
        match target {
            "wgsl" | "wgpu" | "webgpu" => {
                files.push(("shader.wgsl", self.wgsl.as_bytes().to_vec()))
            }
            "webgl2" => {
                let glsl = self.glsl(None)?;
                let bytes = serde_json::to_string(&glsl).map_err(|e| e.to_string())?;
                webgl = Some(glsl);
                files.push(("shader-webgl2.json", bytes.as_bytes().to_vec()));
                files.push((
                    "shader-webgl2.mjs",
                    format!("export default {bytes};\n").into_bytes(),
                ));
            }
            "spirv" | "vulkan" => {
                let words =
                    naga::back::spv::write_vec(&self.module, &self.info, &Default::default(), None)
                        .map_err(|e| e.to_string())?;
                files.push((
                    "shader.spv",
                    words.into_iter().flat_map(u32::to_le_bytes).collect(),
                ));
            }
            "hlsl" | "dx12" => {
                use naga::back::hlsl::*;
                let mut options = Options {
                    fake_missing_bindings: false,
                    ..Default::default()
                };
                for (_, var) in self.module.global_variables.iter() {
                    if let Some(b) = var.binding.as_ref() {
                        options.binding_map.insert(
                            b.clone(),
                            BindTarget {
                                space: u8::try_from(b.group).map_err(|_| "HLSL group limit")?,
                                register: b.binding,
                                ..Default::default()
                            },
                        );
                    }
                }
                let mut source = String::new();
                let pipeline = PipelineOptions::default();
                let meta = Writer::new(&mut source, &options, &pipeline)
                    .write(&self.module, &self.info, None)
                    .map_err(|e| e.to_string())?;
                receipt["translated_entries"] = json!(meta
                    .entry_point_names
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| format!("{e:?}"))?);
                files.push(("shader.hlsl", source.into_bytes()));
            }
            "msl" | "metal" => {
                use naga::back::msl::*;
                let mut options = Options {
                    lang_version: (2, 3),
                    fake_missing_bindings: false,
                    ..Default::default()
                };
                let mut layouts = BTreeMap::new();
                for (index, entry) in self.module.entry_points.iter().enumerate() {
                    let mut resources = EntryPointResources {
                        sizes_buffer: Some(30),
                        ..Default::default()
                    };
                    // Bindings are logical IDs shared by the entire Ink module.
                    // Metal has separate, per-entry resource tables. Preserve
                    // existing low indices and fill their holes in ID order.
                    // Naga reserves buffer 30 for runtime array sizes.
                    let mut active = Vec::new();
                    for (handle, var) in self.module.global_variables.iter() {
                        if self.info.get_entry_point(index)[handle].is_empty() {
                            continue;
                        }
                        if let Some(binding) = var.binding.as_ref() {
                            if binding.group != 0 {
                                return Err("MSL binding requires group zero".into());
                            }
                            active.push((binding, var));
                        }
                    }
                    active.sort_by_key(|(binding, _)| binding.binding);
                    let mut used = BTreeSet::new();
                    let mut layout = Vec::new();
                    for (binding, var) in active {
                        let (kind, limit) = match self.module.types[var.ty].inner {
                            naga::TypeInner::Image { .. } => ("texture", 30u8),
                            naga::TypeInner::Sampler { .. } => ("sampler", 16u8),
                            _ => ("buffer", 30u8),
                        };
                        let slot = if binding.binding < u32::from(limit) {
                            binding.binding as u8
                        } else {
                            (0..limit)
                                .find(|&i| !used.contains(&(kind, i)))
                                .ok_or_else(|| {
                                    format!("MSL {} exceeds {limit} {kind} slots", entry.name)
                                })?
                        };
                        if !used.insert((kind, slot)) {
                            return Err(format!(
                                "duplicate MSL {kind} slot {slot} in {}",
                                entry.name
                            ));
                        }
                        let mut target = BindTarget::default();
                        match self.module.types[var.ty].inner {
                            naga::TypeInner::Image { .. } => target.texture = Some(slot),
                            naga::TypeInner::Sampler { .. } => {
                                target.sampler = Some(BindSamplerTarget::Resource(slot))
                            }
                            _ => target.buffer = Some(slot),
                        }
                        target.mutable = matches!(var.space,naga::AddressSpace::Storage{access} if access.contains(naga::StorageAccess::STORE));
                        resources.resources.insert(binding.clone(), target);
                        layout.push(json!({
                            "group": binding.group, "binding": binding.binding,
                            "kind": kind, "index": slot,
                        }));
                    }
                    layouts.insert(entry.name.clone(), layout);
                    options
                        .per_entry_point_map
                        .insert(entry.name.clone(), resources);
                }
                receipt["metal_bindings"] = json!(layouts);
                let (source, meta) =
                    write_string(&self.module, &self.info, &options, &Default::default())
                        .map_err(|e| e.to_string())?;
                receipt["translated_entries"] = json!(meta
                    .entry_point_names
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| format!("{e:?}"))?);
                files.push(("shader.metal", source.into_bytes()));
            }
            _ => return Err(format!("unknown graphics target {target}")),
        }
        receipt["files"] = json!(files.iter().map(|(n, _)| n).collect::<Vec<_>>());
        files.push((
            "shader.json",
            serde_json::to_vec_pretty(&receipt).map_err(|e| e.to_string())?,
        ));
        fs::create_dir_all(out).map_err(|e| e.to_string())?;
        for (name, bytes) in files {
            fs::write(out.join(name), bytes).map_err(|e| e.to_string())?;
        }
        if let Some(maps) = maps {
            let entries = &self.module.entry_points;
            match target {
                "wgsl" | "wgpu" | "webgpu" => maps.wgsl(&out.join("shader.wgsl"))?,
                "webgl2" => maps.glsl(out, webgl.as_ref().ok_or("missing GLSL compilation")?)?,
                "spirv" | "vulkan" => maps.spirv(&out.join("shader.spv"), entries)?,
                "msl" | "metal" | "hlsl" | "dx12" => {
                    let (name, kind) = if matches!(target, "msl" | "metal") {
                        ("shader.metal", "msl")
                    } else {
                        ("shader.hlsl", "hlsl")
                    };
                    let labels: Vec<String> =
                        serde_json::from_value(receipt["translated_entries"].take())
                            .map_err(|e| e.to_string())?;
                    maps.translated(&out.join(name), kind, entries, &labels)?;
                }
                _ => return Err("unmapped graphics target".into()),
            }
        }
        Ok(())
    }
}

pub fn command(args: &[String]) -> LangResult<()> {
    let usage =
        "ink emit-shader SOURCE [--target wgsl|webgl2|spirv|msl|hlsl] [--source-map] -o DIRECTORY";
    let mut output = None;
    let mut target = None;
    let source = args.first().ok_or(usage)?;
    let mut source_map = false;
    let mut options = args[1..].iter();
    while let Some(flag) = options.next() {
        match flag.as_str() {
            "-o" if output.is_none() => output = Some(Path::new(options.next().ok_or(usage)?)),
            "--target" if target.is_none() => target = Some(options.next().ok_or(usage)?.as_str()),
            "--source-map" if !source_map => source_map = true,
            _ => return Err(usage.into()),
        }
    }
    let output = output.ok_or(usage)?;
    let loaded = crate::modules::load(source)?;
    let checked = crate::core::CheckedModule::from_source(loaded.program)?;
    let graphics = loaded
        .graphics
        .ok_or("source has no graphics declarations")?;
    if graphics.module.entry_points.is_empty() {
        return Err("source contains no shader entries".into());
    }
    let maps = source_map
        .then(|| ShaderMaps::new(&loaded.files, checked.identity()?))
        .transpose()?;
    graphics.emit_mapped(target.unwrap_or("wgsl"), output, maps.as_ref())?;
    println!("wrote checked shaders to {}", output.display());
    Ok(())
}
