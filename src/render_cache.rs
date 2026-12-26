//! A prefix can stay on the device when its final colors survive the
//! rest of the frame and the next passes need no private depth state.
//! Application input declares neither the cuts nor their dependencies.
use super::super::schema::{Depth, Frame, Pass, Resource, Retention};
use crate::graphics::Program;
use naga::{valid::FunctionInfo, AddressSpace, Expression, Function, Statement, TypeInner};
use std::collections::{BTreeMap, BTreeSet};

fn cuts(frame: &Frame) -> Vec<usize> {
    let extents: BTreeMap<_, _> = frame
        .textures
        .iter()
        .map(|t| (t.name.as_str(), t.extent()))
        .chain([("surface", super::super::schema::Extent::Relative([1, 1]))])
        .collect();
    let mut written = BTreeSet::new();
    let mut cuts = Vec::new();
    for (i, pass) in frame.passes.iter().enumerate() {
        written.extend(pass.attachments.iter().map(|a| a.target.as_str()));
        if written.contains("surface") {
            break;
        }
        // Depth storage is shared by extent, even across unrelated colors.
        let mut depth = BTreeSet::new();
        if frame.passes[i + 1..].iter().all(|p| {
            !p.attachments
                .iter()
                .any(|a| written.contains(a.target.as_str()))
                && (p.depth.disabled()
                    || !depth.insert(extents[p.attachments[0].target.as_str()])
                    || p.depth == Depth::Clear)
        }) {
            cuts.push(i + 1);
        }
    }
    cuts
}

// A missing entry means no read. None means an unsliced binding. Keep
// intervals until the final plan to avoid expanding arrays in each helper.
type Reads = BTreeMap<u32, Option<BTreeSet<(u32, u32)>>>;

fn include(out: &mut Reads, other: &Reads) {
    for (&slot, read) in other {
        let entry = out.entry(slot).or_insert_with(|| Some(BTreeSet::new()));
        if let Some(fields) = read {
            if let Some(current) = entry {
                current.extend(fields);
            }
        } else {
            *entry = None;
        }
    }
}

fn reads(module: &naga::Module, f: &Function, info: &FunctionInfo, helpers: &[Reads]) -> Reads {
    let mut result = Reads::new();
    let mut accesses = BTreeMap::<_, Vec<_>>::new();
    for (_, expression) in f.expressions.iter() {
        if let &Expression::AccessIndex { base, index } = expression {
            accesses.entry(base).or_default().push(index as usize);
        }
    }
    for (handle, expression) in f.expressions.iter() {
        let &Expression::GlobalVariable(global) = expression else {
            continue;
        };
        let uniform = &module.global_variables[global];
        if uniform.space != AddressSpace::Uniform {
            continue;
        }
        let Some(binding) = &uniform.binding else {
            continue;
        };
        let entry = result
            .entry(binding.binding)
            .or_insert_with(|| Some(BTreeSet::new()));
        let TypeInner::Struct { ref members, span } = module.types[uniform.ty].inner else {
            *entry = None;
            continue;
        };
        let fields = accesses.get(&handle).map_or(&[][..], Vec::as_slice);
        // Only narrow a uniform if *every* reference is a direct field
        // selection. Loading a whole struct or passing a pointer escapes.
        if fields.is_empty() || fields.len() != info[handle].ref_count || span > 16384 {
            *entry = None;
            continue;
        }
        if let Some(ranges) = entry {
            for &field in fields {
                let start = members[field].offset;
                let end = members.get(field + 1).map_or(span, |m| m.offset);
                ranges.insert((start / 4, end.div_ceil(4)));
            }
        }
    }
    // Functions are validated in dependency order. Include calls inside
    // all control flow, also calls with no result expression.
    let mut blocks = vec![&f.body];
    while let Some(block) = blocks.pop() {
        for stmt in block.iter() {
            match stmt {
                Statement::Call { function, .. } => {
                    include(&mut result, &helpers[function.index()])
                }
                Statement::Block(body) => blocks.push(body),
                Statement::If { accept, reject, .. } => blocks.extend([accept, reject]),
                Statement::Switch { cases, .. } => blocks.extend(cases.iter().map(|c| &c.body)),
                Statement::Loop {
                    body, continuing, ..
                } => blocks.extend([body, continuing]),
                _ => {}
            }
        }
    }
    result
}

fn pass_reads(entries: &BTreeMap<&str, Reads>, pass: &Pass) -> Reads {
    let mut used = Reads::new();
    let mut add = |name: &str| include(&mut used, &entries[name]);
    add(&pass.vertex);
    add(&pass.fragment);
    if let Some(quad) = &pass.quad_vertex {
        add(quad);
    }
    if let Some(stage) = &pass.prepare {
        add(&stage.kernel);
        add(&stage.entry);
        if let Some(choice) = &stage.variant {
            add(&choice.entry);
            if let Some(span) = &choice.span {
                add(&span.entry);
            }
        }
    }
    used
}

pub(super) fn plan(frame: &Frame, shader: &Program) -> Option<Retention> {
    let cuts = cuts(frame);
    let limit = *cuts.last()?;
    let mut helpers = Vec::new();
    for (h, f) in shader.module.functions.iter() {
        helpers.push(reads(&shader.module, f, &shader.info[h], &helpers));
    }
    let entries = shader
        .module
        .entry_points
        .iter()
        .enumerate()
        .map(|(i, e)| {
            (
                e.name.as_str(),
                reads(
                    &shader.module,
                    &e.function,
                    shader.info.get_entry_point(i),
                    &helpers,
                ),
            )
        })
        .collect();

    let mut inputs = BTreeMap::new();
    let mut uniforms = BTreeMap::<String, BTreeMap<u32, usize>>::new();
    for (index, pass) in frame.passes[..limit].iter().enumerate() {
        let mut dirty = |name: &str| {
            inputs.entry(name.to_owned()).or_insert(index);
        };
        if let Some(name) = &pass.draw.packed_count {
            dirty(name);
        }
        if let Some(name) = &pass.draw.index16 {
            dirty(name);
        }
        let used = pass_reads(&entries, pass);
        for b in &pass.bindings {
            match b.resource {
                Resource::Uniform => {
                    if let Some(Some(ranges)) = used.get(&b.slot) {
                        let fields = uniforms.entry(b.source.clone()).or_default();
                        for &(start, end) in ranges {
                            for word in start..end {
                                fields.entry(word).or_insert(index);
                            }
                        }
                    } else {
                        dirty(&b.source);
                    }
                }
                Resource::ReadOnlyStorage => {
                    dirty(&b.source);
                    for table in frame.expansions.iter().filter(|e| e.source == b.source) {
                        for (_, name) in &table.inputs {
                            dirty(name);
                        }
                    }
                }
                // A sampled color can only come from an earlier pass.
                Resource::FloatTexture | Resource::UintTexture => {}
            }
        }
        if let Some(choice) = pass.prepare.as_ref().and_then(|p| p.variant.as_ref()) {
            // Selection can depend on a word never read by either entry.
            for test in &choice.tests {
                dirty(&test.source);
            }
            if let Some(span) = &choice.span {
                dirty(&span.test.source);
            }
        }
    }
    Some(Retention {
        cuts,
        inputs: inputs.into_iter().collect(),
        uniforms: uniforms
            .into_iter()
            .map(|(n, w)| (n, w.into_iter().collect()))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_independent_texture_and_depth_boundaries_survive() {
        let pass = |color: &str, depth: &str| {
            json!({
                "vertex":"v", "fragment":"f", "topology":"Triangles", "blend":false, "depth":depth,
                "attachments":[{"target":color, "rgba":0, "load":false}], "bindings":[],
                "draw":{"vertices":3,"instances":1}
            })
        };
        let mut frame: Frame = serde_json::from_value(json!({
            "textures":[{"name":"first","scale":1,"format":"Rgba8Unorm"},
                        {"name":"last","scale":1,"format":"Rgba8Unorm"}],
            "passes":[pass("first","Clear"),pass("first","Write"),pass("last","Test"),
                      pass("surface","Clear"),pass("surface","Write")]
        }))
        .unwrap();
        assert_eq!(cuts(&frame), [3]);
        frame.passes[2].depth = Depth::Clear;
        assert_eq!(cuts(&frame), [2, 3]);
        frame.passes[3].depth = Depth::Write;
        assert_eq!(cuts(&frame), [2]);
        frame.passes[3].depth = Depth::Clear;
        frame.passes[4].attachments[0].target = "first".to_owned();
        assert!(cuts(&frame).is_empty());
    }

    #[test]
    fn nested_helpers_include_all_fields_and_whole_struct_loads_escape() {
        let module = naga::front::wgsl::parse_str(
            r#"
            struct U { color:vec4<f32>, light:vec4<f32>, eye:vec4<f32> }
            @group(0) @binding(7) var<uniform> params:U;
            var<private> tmp:f32;
            fn get_light() { tmp = params.light.x; }
            fn read_fields(x:u32) -> f32 {
                if x>1u { loop { switch x { default: { get_light(); } } break; } }
                return params.eye.y+tmp;
            }
            fn escape() -> f32 {
                let v = params;
                return v.color.x + params.eye.y;
            }
        "#,
        )
        .unwrap();
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
        let mut summaries = vec![];
        for (h, f) in module.functions.iter() {
            let uses = reads(&module, f, &info[h], &summaries);
            match f.name.as_deref().unwrap() {
                "get_light" => assert_eq!(uses[&7], Some(BTreeSet::from([(4, 8)]))),
                "read_fields" => assert_eq!(uses[&7], Some(BTreeSet::from([(4, 8), (8, 12)]))),
                "escape" => assert!(uses[&7].is_none()),
                _ => unreachable!(),
            }
            summaries.push(uses);
        }
    }

    #[test]
    fn exact_words_and_earliest_write_limit_the_reusable_passes() {
        let plan = Retention {
            cuts: vec![2, 4, 6],
            inputs: vec![],
            uniforms: vec![("view".into(), vec![(0, 0), (2, 3)])],
        };
        let mut previous = vec![];
        let mut step =
            |dirty, v| plan.prefix(dirty, &mut previous, &BTreeMap::from([("view".into(), v)]));
        assert_eq!(step(0, vec![0, 1, 2]), 0);
        assert_eq!(step(usize::MAX, vec![0, 2, 2]), 6);
        assert_eq!(step(4, vec![0, 2, 2]), 4);
        assert_eq!(step(4, vec![0, 2, 3]), 2);
        assert_eq!(step(usize::MAX, vec![0, 2]), 2);
        assert_eq!(step(usize::MAX, vec![0, 2]), 2);
        assert_eq!(step(usize::MAX, vec![0, 2, 3]), 2);
        assert_eq!(step(usize::MAX, vec![0x8000_0000, 2, 3]), 0);
    }
}
