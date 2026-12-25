//! Optional instance kernels belong to trusted application graphics only.
//! They can read existing draw inputs and write one bounded scratch array.
//! The original vertex entry remains usable on devices without compute.
use super::schema::{Frame, InstanceStage, Pass};
use crate::{graphics::Program, LangResult};
use naga::{AddressSpace, ArraySize, ShaderStage, StorageAccess, TypeInner};
use std::collections::BTreeSet;

fn find(shader: &Program, name: &str, stage: ShaderStage) -> Option<usize> {
    shader
        .module
        .entry_points
        .iter()
        .position(|e| e.name == name && e.stage == stage)
}

// A banked vertex receives a corner address in a 16-bit index buffer
// and a bank number. It must expose the original render interface.
fn quad(shader: &Program, original: &str) -> LangResult<Option<String>> {
    let name = format!("banked_{original}");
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

fn stage(shader: &Program, pass: &Pass) -> LangResult<Option<InstanceStage>> {
    use super::schema::PreparedOutput;
    let pair = |a: &str, b: &str, stage: ShaderStage| -> LangResult<_> {
        let key = if stage == ShaderStage::Vertex {
            &pass.vertex
        } else {
            &pass.fragment
        };
        let kernel = format!("{a}_{key}");
        let entry = format!("{b}_{key}");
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
            && write.is_none()
        {
            write = Some((slot, g.ty));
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
            let name = quad(shader, &vertex)?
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
    Ok(Some(InstanceStage {
        kernel,
        entry,
        workgroup,
        capacity,
        stride,
        output,
        raster_storage: reads[0].max(reads[1]),
        write,
        inputs: inputs.into_iter().collect(),
        draw_inputs: draw_inputs.into_iter().collect(),
    }))
}

pub(crate) fn prepare_instances(frame: &mut Frame, shader: &Program) -> LangResult<()> {
    let mut used = 0u64;
    for pass in &mut frame.passes {
        pass.quad_vertex = quad(shader, &pass.vertex)?;
        if pass.quad_vertex.is_some()
            && (pass.draw.vertices != 4
                || !matches!(pass.topology, super::schema::Topology::TriangleStrip))
        {
            return Err("banked vertices require a four-vertex triangle strip".into());
        }
        let info = stage(shader, pass)?;
        if let Some(s) = &info {
            used += u64::from(s.capacity) * u64::from(s.stride);
            if used > 256 * 1024 * 1024 {
                return Err("frame instance storage budget exceeded".into());
            }
        }
        pass.prepare = info;
    }
    if let Some(f) = frame.fallback.as_mut() {
        prepare_instances(f, shader)?;
    }
    Ok(())
}
