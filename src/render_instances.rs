//! Optional instance kernels belong to trusted application graphics only.
//! They can read existing draw inputs and write one bounded scratch array.
//! The original vertex entry remains usable on devices without compute.
use super::schema::{Frame, InstanceStage, Pass};
use crate::{graphics::Program, LangResult};
use naga::{AddressSpace, ArraySize, ShaderStage, StorageAccess, TypeInner};
use std::collections::BTreeSet;

#[path = "render_cache.rs"]
mod cache;
#[path = "render_variants.rs"]
mod variants;

fn find(shader: &Program, name: &str, stage: ShaderStage) -> Option<usize> {
    shader
        .module
        .entry_points
        .iter()
        .position(|e| e.name == name && e.stage == stage)
}

// A banked vertex receives a corner address in a 16-bit index buffer
// and a bank number. It must expose the original render interface.
fn quad(shader: &Program, original: &str, allow_backdrop: bool) -> LangResult<Option<String>> {
    let mut name = format!("banked_{original}");
    if allow_backdrop {
        let backdrop = format!("backdrop_{original}");
        if find(shader, &backdrop, ShaderStage::Vertex).is_some() {
            if find(shader, &name, ShaderStage::Vertex).is_some() {
                return Err(format!("{original} has both banked and backdrop vertices"));
            }
            name = backdrop;
        }
    }
    let Some(index) = find(shader, &name, ShaderStage::Vertex) else {
        return Ok(None);
    };
    let before = find(shader, original, ShaderStage::Vertex).ok_or("missing vertex")?;
    let entry = |i: usize| &shader.module.entry_points[i].function;
    let output = |i: usize| entry(i).result.as_ref().map(|v| (&v.ty, &v.binding));
    let args = &entry(index).arguments;
    let builtin = |i: usize| args.get(i).and_then(|arg| arg.binding.as_ref());
    if output(index) != output(before)
        || args.len() != 2
        || !matches!(
            builtin(0),
            Some(naga::Binding::BuiltIn(naga::BuiltIn::VertexIndex))
        )
        || !matches!(
            builtin(1),
            Some(naga::Binding::BuiltIn(naga::BuiltIn::InstanceIndex))
        )
    {
        return Err(format!(
            "{name} requires a vertex index, a bank index and the original result type"
        ));
    }
    for (h, v) in shader.module.global_variables.iter() {
        if v.binding.is_some()
            && !shader.info.get_entry_point(index)[h].is_empty()
            && shader.info.get_entry_point(before)[h].is_empty()
        {
            return Err(format!("{name} adds a vertex resource"));
        }
    }
    Ok(Some(name))
}

fn stage(
    shader: &Program,
    pass: &Pass,
    expansions: &[super::schema::Expansion],
) -> LangResult<Option<InstanceStage>> {
    use super::schema::PreparedOutput;
    let pair = |a: &str, b: &str, stage: ShaderStage| -> LangResult<_> {
        let key = if stage == ShaderStage::Vertex {
            &pass.vertex
        } else {
            &pass.fragment
        };
        let mut kernel = format!("{a}_{key}");
        let mut entry = format!("{b}_{key}");
        // Several vertex entries (for example, a shadow and a colour
        // pass) can consume one computation on the same instance stream.
        // Each pass still validates the kernel against its own inputs.
        if a == "prepare" {
            let prefix = format!("{entry}_using_");
            let mut shared = shader.module.entry_points.iter().filter(|e| {
                e.stage == stage && e.name.starts_with(&prefix)
            });
            if let Some(candidate) = shared.next() {
                let suffix = &candidate.name[prefix.len()..];
                if suffix.is_empty()
                    || shared.next().is_some()
                    || find(shader, &entry, stage).is_some()
                    || find(shader, &kernel, ShaderStage::Compute).is_some()
                {
                    return Err(format!("ambiguous shared preparation for {key}"));
                }
                kernel = format!("prepare_{suffix}");
                entry.clone_from(&candidate.name);
            }
        }
        match (
            find(shader, &kernel, ShaderStage::Compute),
            find(shader, &entry, stage),
        ) {
            (None, None) => Ok(None),
            (Some(c), Some(v)) => Ok(Some((kernel, entry, c, v))),
            _ => Err(format!("expected both {kernel} and {entry}")),
        }
    };
    let (indices, cached, (kernel, vertex, compute, prepared)) = match (
        pair("prepare", "prepared", ShaderStage::Vertex)?,
        pair("index", "indexed", ShaderStage::Vertex)?,
        pair("bake", "cached", ShaderStage::Fragment)?,
    ) {
        (None, None, None) => return Ok(None),
        (Some(p), None, None) => (false, false, p),
        (None, None, Some(p)) => (false, true, p),
        (None, Some(p), None)
            if matches!(pass.topology, super::schema::Topology::Triangles)
                && pass.draw.vertices > 0 =>
        {
            (true, false, p)
        }
        (None, Some(_), None) => {
            return Err("indexed instance preparation requires a nonempty triangle list".into())
        }
        _ => return Err("one preparation stage per pass is allowed".into()),
    };
    let vs = find(shader, &pass.vertex, ShaderStage::Vertex).ok_or("missing original vertex")?;
    let fs = find(shader, &pass.fragment, ShaderStage::Fragment).ok_or("missing fragment")?;
    let (original, other) = if cached { (fs, vs) } else { (vs, fs) };
    let entries = &shader.module.entry_points;
    let original_result = entries[original]
        .function
        .result
        .as_ref()
        .map(|v| (&v.ty, &v.binding));
    let prepared_result = entries[prepared]
        .function
        .result
        .as_ref()
        .map(|v| (&v.ty, &v.binding));
    if prepared_result != original_result {
        return Err(format!(
            "{vertex} must preserve the result of {}",
            if cached { &pass.fragment } else { &pass.vertex }
        ));
    }
    let [workgroup, y, z] = entries[compute].workgroup_size;
    if !(1..=256).contains(&workgroup)
        || y != 1
        || z != 1
        || entries[compute].workgroup_size_overrides.is_some()
    {
        return Err(format!("{kernel} requires a fixed 1D workgroup"));
    }
    let mut inputs = BTreeSet::new();
    let mut draw_inputs = BTreeSet::new();
    let mut reads = [0u32; 2];
    let mask_name = format!("visible_{}", pass.vertex);
    let mut visibility = None;
    let mut write = None;
    let mut read = None;
    let active = |i: usize, handle: naga::Handle<naga::GlobalVariable>| {
        !shader.info.get_entry_point(i)[handle].is_empty()
    };
    for (handle, g) in shader.module.global_variables.iter() {
        let Some(b) = &g.binding else { continue };
        let in_kernel = active(compute, handle);
        let in_replacement = active(prepared, handle);
        let in_other = active(other, handle);
        if !in_kernel && !in_replacement && !in_other {
            continue;
        }
        let slot = b.binding;
        if b.group != 0 || slot >= super::RENDER_BINDING_LIMIT {
            return Err(format!("invalid instance resource in {kernel} or {vertex}"));
        }
        if matches!(g.space, AddressSpace::Storage { .. }) {
            reads[0] += u32::from(in_replacement);
            reads[1] += u32::from(in_other);
        }
        if active(original, handle) || in_other {
            if indices && in_replacement && !active(original, handle) {
                return Err(format!("{vertex} adds a vertex resource"));
            }
            if in_kernel {
                if cached
                    && !matches!(
                        g.space,
                        AddressSpace::Storage { .. } | AddressSpace::Uniform
                    )
                {
                    return Err(format!("{kernel} must depend only on uploaded buffers"));
                }
                inputs.insert(slot);
            }
            if in_replacement || in_other {
                draw_inputs.insert(slot);
            }
            continue;
        }
        if pass.bindings.iter().any(|v| v.slot == slot) {
            return Err(format!("instance resource aliases render input {slot}"));
        }
        let AddressSpace::Storage { access } = g.space else {
            return Err(format!(
                "instance stage for {} declares a new input",
                pass.vertex
            ));
        };
        if in_kernel
            && !in_replacement
            && access == (StorageAccess::STORE | StorageAccess::LOAD)
            && shader.info.get_entry_point(compute)[handle].contains(naga::valid::GlobalUse::WRITE)
        {
            if g.name.as_ref() == Some(&mask_name) {
                if cached || indices || pass.quad_vertex.is_none() || visibility.is_some() {
                    return Err(format!("{mask_name} is reserved for prepared banked quads"));
                }
                visibility = Some((slot, g.ty));
            } else if write.replace((slot, g.ty)).is_some() {
                return Err(format!("{kernel} must write only one instance array"));
            }
        } else if in_replacement && !in_kernel && access == StorageAccess::LOAD && read.is_none() {
            read = Some((slot, g.ty));
        } else {
            return Err(format!(
                "instance stage for {} must use one scratch array",
                pass.vertex
            ));
        }
    }
    let (write, out) = write.ok_or_else(|| format!("{kernel} must write an instance array"))?;
    let TypeInner::Array {
        size: ArraySize::Constant(count),
        stride,
        base,
    } = shader.module.types[out].inner
    else {
        return Err("instance storage requires a fixed-size array".into());
    };
    let elements = count.get();
    let visibility = if let Some((slot, ty)) = visibility {
        let TypeInner::Array {
            size: ArraySize::Constant(words),
            base,
            stride: 4,
        } = shader.module.types[ty].inner
        else {
            return Err(format!(
                "{mask_name} requires a fixed atomic bit per instance"
            ));
        };
        if !matches!(
            shader.module.types[base].inner,
            TypeInner::Atomic(naga::Scalar::U32)
        ) || words.get() != elements.div_ceil(32)
            || slot == write
            || read.is_some_and(|(s, _)| s == slot)
            || elements.div_ceil(128) > 65_535
            || 20 + u64::from(words.get()) * 768 > 128 * 1024 * 1024
        {
            return Err(format!(
                "{mask_name} requires one atomic u32 per 32 instances within the index budget"
            ));
        }
        Some(slot)
    } else {
        None
    };
    let (output, capacity, stride, entry) = if indices {
        if !matches!(
            shader.module.types[base].inner,
            TypeInner::Scalar(naga::Scalar::U32)
        ) || read.is_some()
            || elements % pass.draw.vertices != 0
            || elements / pass.draw.vertices > 65_535
            || pass.draw.vertices.div_ceil(workgroup) > 65_535
        {
            return Err(
                "indexed preparation requires one fixed array of u32 triangle indices".into(),
            );
        }
        let row = pass
            .draw
            .vertices
            .checked_mul(4)
            .ok_or("index stride overflow")?;
        (
            PreparedOutput::Indices,
            elements / pass.draw.vertices,
            row,
            vertex,
        )
    } else {
        let (read, input) = read.ok_or_else(|| format!("{vertex} must read an instance array"))?;
        if input != out || write == read {
            return Err(
                "prepared shaders require the same instance array type at a distinct binding"
                    .into(),
            );
        }
        let vertex = if !cached && pass.quad_vertex.is_some() {
            let name = quad(shader, &vertex, false)?
                .ok_or("banked instance preparation needs a banked prepared vertex")?;
            // Automatic bind group layouts must stay identical.
            let bank = find(shader, &name, ShaderStage::Vertex).unwrap();
            for (h, v) in shader.module.global_variables.iter() {
                if v.binding.is_some()
                    && !shader.info.get_entry_point(prepared)[h].is_empty()
                    && shader.info.get_entry_point(bank)[h].is_empty()
                {
                    return Err(format!("{name} drops a prepared vertex resource"));
                }
            }
            name
        } else {
            vertex
        };
        let output = if cached {
            PreparedOutput::Fragment(read)
        } else {
            PreparedOutput::Vertex(read)
        };
        (output, elements, stride, vertex)
    };
    if u64::from(stride) * u64::from(capacity) > 128 * 1024 * 1024
        || capacity.div_ceil(workgroup) > 65_535
    {
        return Err("instance array exceeds portable dispatch or storage limits".into());
    }
    let fragment = if cached { prepared } else { fs };
    let variant = variants::fragment(
        shader, pass, fragment, if cached { vs } else { prepared }, expansions, indices,
    )?;
    Ok(Some(InstanceStage {
        kernel,
        entry,
        variant,
        workgroup,
        capacity,
        stride,
        output,
        visibility,
        raster_storage: reads[0].max(reads[1]),
        write,
        inputs: inputs.into_iter().collect(),
        draw_inputs: draw_inputs.into_iter().collect(),
    }))
}

// A storage expansion reads the uploaded arrays and fills a larger
// array of the same element type. The original binding, including its
// length, remains available to callers when no compute path is available.
fn expansions(frame: &Frame, shader: &Program) -> LangResult<Vec<super::schema::Expansion>> {
    use super::schema::{Expansion, Resource};
    use std::collections::BTreeMap;

    let mut result = Vec::new();
    let mut targets = BTreeSet::new();
    let globals = &shader.module.global_variables;
    let entries = &shader.module.entry_points;
    for (index, entry) in entries.iter().enumerate() {
        let name = &entry.name;
        let Some(target) = name.strip_prefix("expand_") else {
            continue;
        };
        if entry.stage != ShaderStage::Compute {
            continue;
        }
        let Some((key, source)) = globals
            .iter()
            .find(|(_, g)| g.name.as_deref() == Some(target))
        else {
            return Err(format!("{name} must name a read-only storage array"));
        };
        // Resolve the global itself, not the number alone. A different
        // shader may reuse that slot for an unrelated resource.
        let mut inputs = BTreeMap::new();
        let mut output = None;
        let mut destination = None;
        for (handle, g) in globals.iter() {
            let Some(binding) = &g.binding else { continue };
            let usage = shader.info.get_entry_point(index)[handle];
            if usage.is_empty() {
                continue;
            }
            let slot = binding.binding;
            if binding.group != 0 || slot >= super::RENDER_BINDING_LIMIT {
                return Err(format!("invalid expansion resource in {name}"));
            }
            let AddressSpace::Storage { access } = g.space else {
                return Err(format!("{name} may only access storage buffers"));
            };
            if access == (StorageAccess::LOAD | StorageAccess::STORE)
                && usage.contains(naga::valid::GlobalUse::WRITE)
                && output.is_none()
                && handle != key
            {
                output = Some((slot, g.ty));
                continue;
            }
            if access != StorageAccess::LOAD {
                return Err(format!("{name} must write exactly one scratch array"));
            }
            let mut sources = BTreeSet::new();
            for pass in &frame.passes {
                let Some(b) = pass
                    .bindings
                    .iter()
                    .find(|b| b.slot == slot && b.resource == Resource::ReadOnlyStorage)
                else {
                    continue;
                };
                if [
                    (&pass.vertex, ShaderStage::Vertex),
                    (&pass.fragment, ShaderStage::Fragment),
                ]
                .iter()
                .any(|(s, k)| {
                    find(shader, s, *k)
                        .is_some_and(|i| !shader.info.get_entry_point(i)[handle].is_empty())
                }) {
                    sources.insert(b.source.as_str());
                }
            }
            if sources.len() != 1 {
                return Err(format!(
                    "{name} needs one unambiguous draw input for binding {slot}"
                ));
            }
            let buffer = sources.pop_first().unwrap();
            if handle == key {
                destination = Some(buffer.to_owned());
            }
            if inputs.insert(slot, buffer.to_owned()).is_some() {
                return Err(format!("duplicate expansion binding {slot}"));
            }
        }
        let (write, ty) = output.ok_or_else(|| format!("{name} must write one scratch array"))?;
        let buffer = destination.ok_or_else(|| format!("{name} must read the array it expands"))?;
        if inputs.contains_key(&write)
            || !targets.insert(buffer.clone())
            || frame
                .passes
                .iter()
                .any(|p| p.draw.packed_count.as_ref() == Some(&buffer))
        {
            return Err(format!(
                "{name} has an overlapping output or packed draw counter"
            ));
        }
        let TypeInner::Array {
            size: ArraySize::Dynamic,
            base,
            stride,
        } = shader.module.types[source.ty].inner
        else {
            return Err(format!("{name} requires a runtime-sized input array"));
        };
        let TypeInner::Array {
            size: ArraySize::Constant(count),
            base: out,
            stride: step,
        } = shader.module.types[ty].inner
        else {
            return Err(format!("{name} requires a fixed output array"));
        };
        let [workgroup, y, z] = entry.workgroup_size;
        let capacity = count.get();
        if base != out
            || stride != step
            || !(1..=256).contains(&workgroup)
            || y != 1
            || z != 1
            || entry.workgroup_size_overrides.is_some()
            || capacity.div_ceil(workgroup) > 65_535
            || u64::from(capacity) * u64::from(stride) > 128 * 1024 * 1024
        {
            return Err(format!(
                "{name} needs matching element types and a bounded 1D dispatch"
            ));
        }
        result.push(Expansion {
            kernel: name.clone(),
            source: buffer,
            capacity,
            stride,
            workgroup,
            write,
            inputs: inputs.into_iter().collect(),
        });
    }
    Ok(result)
}

pub(crate) fn prepare_instances(frame: &mut Frame, shader: &Program) -> LangResult<()> {
    frame.expansions = expansions(frame, shader)?;
    let mut used = frame
        .expansions
        .iter()
        .map(|s| u64::from(s.capacity) * u64::from(s.stride))
        .sum::<u64>();
    if used > 256 * 1024 * 1024 {
        return Err("frame expansion storage budget exceeded".into());
    }
    for pass in &mut frame.passes {
        // Direct index ranges already specify exactly which vertices run.
        if pass.draw.index16.is_some() { continue; }
        pass.quad_vertex = quad(shader, &pass.vertex, true)?;
        if pass.quad_vertex.is_some()
            && (pass.draw.vertices != 4
                || !matches!(pass.topology, super::schema::Topology::TriangleStrip))
        {
            return Err("banked vertices require a four-vertex triangle strip".into());
        }
        if pass.backdrop() && (pass.blend || pass.depth != super::schema::Depth::Clear) {
            return Err("a backdrop requires an opaque depth clear".into());
        }
        let info = stage(shader, pass, &frame.expansions)?;
        if let Some(s) = &info {
            if pass.backdrop() && !matches!(s.output, super::schema::PreparedOutput::Fragment(_)) {
                return Err("a backdrop requires the original quad stream".into());
            }
            used += u64::from(s.capacity) * u64::from(s.stride);
            if s.visibility.is_some() {
                // Two bit/offset arrays and room for a padded quad stream.
                used += 20 + u64::from(s.capacity.div_ceil(32)) * (8 + 32 * 24);
            }
            if used > 256 * 1024 * 1024 {
                return Err("frame instance storage budget exceeded".into());
            }
        }
        pass.prepare = info;
    }
    frame.retention = cache::plan(frame, shader);
    if let Some(f) = frame.fallback.as_mut() {
        prepare_instances(f, shader)?;
    }
    Ok(())
}
