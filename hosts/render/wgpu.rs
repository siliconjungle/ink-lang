//! Ink render host for wgpu.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use wgpu::util::DeviceExt;

#[path = "schema.rs"]
mod schema;
use schema::{Depth, Extent, Frame, PreparedOutput, Resource, TextureFormat, Topology};

fn dimensions(extent: Extent, size: [u32; 2]) -> [u32; 2] {
    match extent {
        Extent::Relative([x, y]) => [size[0].saturating_mul(x), size[1].saturating_mul(y)],
        Extent::Fixed(pixels) => pixels,
    }
}

pub struct RenderFrame {
    textures: BTreeMap<String, wgpu::TextureView>,
    passes: Vec<Pass>,
    layouts: Vec<BindingLayout>,
    packed: Vec<Packed>,
    quads: Option<wgpu::Buffer>,
}

pub struct RenderBindings {
    groups: Vec<wgpu::BindGroup>,
    packed_sources: Vec<wgpu::Buffer>,
    prepared: Vec<Option<InstanceBindings>>,
    dependencies: Vec<(String, usize)>,
    tracked: bool,
}

impl RenderBindings {
    /// Enable reuse of computed tables. Call invalidate before recording the
    /// next draw after changing any buffer, including non-presented steps.
    pub fn track_writes(&mut self) {
        self.tracked = true;
    }

    pub fn invalidate(&self, source: &str) {
        for (name, index) in &self.dependencies {
            if name == source {
                self.prepared[*index].as_ref().unwrap().valid.store(false, Ordering::Relaxed);
            }
        }
    }
}

struct InstanceBindings {
    compute: wgpu::BindGroup,
    draw: Option<wgpu::BindGroup>,
    scratch: wgpu::Buffer,
    valid: AtomicBool,
}

// Preserve winding and primitive order. The last index fits in a u16.
const QUADS: u32 = 1 << 14;

fn quad_indices() -> Vec<u8> {
    let mut bytes = Vec::with_capacity(QUADS as usize * 12);
    for quad in 0..QUADS {
        let n = (4 * quad) as u16;
        for corner in [n, n + 1, n + 2, n + 2, n + 1, n + 3] {
            bytes.extend_from_slice(&corner.to_le_bytes());
        }
    }
    bytes
}

fn draw_quads(raster: &mut wgpu::RenderPass<'_>, indices: &wgpu::Buffer, n: u32) {
    if n == 0 { return; }
    raster.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
    let banks = n / QUADS;
    if banks > 0 { raster.draw_indexed(0..6 * QUADS, 0, 0..banks); }
    let tail = n % QUADS;
    if tail > 0 { raster.draw_indexed(0..6 * tail, 0, banks..banks + 1); }
}

struct InstanceStage {
    plan: schema::InstanceStage,
    compute: wgpu::ComputePipeline,
    raster: wgpu::RenderPipeline,
}

impl InstanceStage {
    fn create(
        device: &wgpu::Device, shader: &wgpu::ShaderModule,
        plan: schema::InstanceStage, resources: &[schema::Binding],
        mut descriptor: wgpu::RenderPipelineDescriptor<'_>,
    ) -> Option<Self> {
        let limits = device.limits();
        let bytes = u64::from(plan.capacity) * u64::from(plan.stride);
        let indexed = matches!(plan.output, PreparedOutput::Indices);
        let dispatch_limit = limits.max_compute_workgroups_per_dimension;
        let storage = |slots: &[u32]| 1 + resources.iter().filter(|b|
            b.resource == Resource::ReadOnlyStorage && slots.contains(&b.slot)).count() as u32;
        if !matches!(device.adapter_info().backend,
            wgpu::Backend::Metal | wgpu::Backend::Vulkan | wgpu::Backend::Dx12)
            || bytes > limits.max_buffer_size
            || bytes > u64::from(limits.max_storage_buffer_binding_size)
            || plan.workgroup > limits.max_compute_workgroup_size_x
            || plan.workgroup > limits.max_compute_invocations_per_workgroup
            || (indexed && (plan.capacity > dispatch_limit || (plan.stride / 4).div_ceil(plan.workgroup) > dispatch_limit))
            || (!indexed && plan.capacity.div_ceil(plan.workgroup) > dispatch_limit)
            || storage(&plan.inputs) > limits.max_storage_buffers_per_shader_stage
            || plan.raster_storage > limits.max_storage_buffers_per_shader_stage {
            return None;
        }
        let compute = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(&plan.kernel), layout: None, module: shader,
            entry_point: Some(&plan.kernel), compilation_options: Default::default(), cache: None,
        });
        if !indexed { descriptor.layout = None; }
        let raster = if matches!(plan.output, PreparedOutput::Fragment(_)) {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                fragment: Some(wgpu::FragmentState {
                    entry_point: Some(&plan.entry), ..descriptor.fragment?
                }),
                ..descriptor
            })
        } else {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                vertex: wgpu::VertexState { entry_point: Some(&plan.entry), ..descriptor.vertex },
                ..descriptor
            })
        };
        Some(Self {plan,compute,raster})
    }
}

struct Pass {
    pipeline: wgpu::RenderPipeline,
    prepare: Option<InstanceStage>,
    banked: bool,
    depth: Depth,
    depth_view: Option<wgpu::TextureView>,
    bindings: usize,
    attachments: Vec<Attachment>,
    targets: Vec<String>,
    viewport: [u32; 4],
    draw: schema::Draw,
    packed: Option<usize>,
}

struct BindingLayout {
    layout: wgpu::BindGroupLayout,
    resources: Vec<schema::Binding>,
}

struct Attachment {
    view: Option<wgpu::TextureView>,
    load: wgpu::LoadOp<wgpu::Color>,
}

struct Packed {
    source: String,
    args: Option<wgpu::Buffer>,
}

impl RenderFrame {
    /// Request only storage slots used by optional stages. A device with
    /// fewer slots can always run the original pass.
    pub fn storage_slots() -> Result<u32, String> {
        let frame: Frame = serde_json::from_str(include_str!("frame.json")).map_err(|e| e.to_string())?;
        let mut slots = 0;
        let mut current = Some(&frame);
        while let Some(frame) = current {
            for pass in &frame.passes {
                if let Some(plan) = &pass.prepare {
                    let reads = pass.bindings.iter().filter(|b|
                        b.resource == Resource::ReadOnlyStorage && plan.inputs.contains(&b.slot)).count();
                    slots = slots.max(plan.raster_storage).max(reads as u32 + 1);
                }
            }
            current = frame.fallback.as_deref();
        }
        Ok(slots)
    }

    pub fn new(
        device: &wgpu::Device,
        surface_format: wgpu::TextureFormat,
        size: [u32; 2],
        clear_parameters: &[(&str, wgpu::Color)],
    ) -> Result<Self, String> {
        let mut frame: Frame = serde_json::from_str(include_str!("frame.json")).map_err(|e| e.to_string())?;
        let limit = device.limits().max_texture_dimension_2d;
        let fits = |frame: &Frame| frame.textures.iter().all(|texture| dimensions(texture.extent(), size)
            .into_iter().all(|dimension| dimension > 0 && dimension <= limit));
        if !fits(&frame) {
            if let Some(fallback) = frame.fallback.take() { frame = *fallback; }
        }
        if size.contains(&0) || size.iter().any(|dimension| *dimension > limit) || !fits(&frame) {
            return Err("render frame textures exceed device limits".into());
        }
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Ink render frame"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let formats: BTreeMap<_, _> = frame.textures.iter()
            .map(|texture| (texture.name.as_str(), match texture.format {
                TextureFormat::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
                TextureFormat::Rgba16Float | TextureFormat::Rgba16FloatOr8Unorm => {
                    wgpu::TextureFormat::Rgba16Float
                }
            })).collect();
        let mut textures = BTreeMap::new();
        let mut extents = BTreeMap::from([("surface".to_owned(), Extent::Relative([1, 1]))]);
        for texture in &frame.textures {
            let [width, height] = dimensions(texture.extent(), size);
            let view = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(&texture.name),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: formats[texture.name.as_str()],
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            }).create_view(&Default::default());
            textures.insert(texture.name.clone(), view);
            extents.insert(texture.name.clone(), texture.extent());
        }
        let mut depths = BTreeMap::new();
        let new_depth = |width, height| device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Ink frame depth"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth24Plus,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            }).create_view(&Default::default());
        let use_indirect = matches!(device.adapter_info().backend,
            wgpu::Backend::Vulkan | wgpu::Backend::Metal | wgpu::Backend::Dx12 | wgpu::Backend::BrowserWebGpu);
        let mut packed = Vec::new();
        let mut packed_slots = BTreeMap::new();
        let mut passes = Vec::new();
        let mut layouts: Vec<BindingLayout> = Vec::new();
        let quads = frame.passes.iter().any(|p| p.quad_vertex.is_some()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Ink quad indices"), contents: &quad_indices(), usage: wgpu::BufferUsages::INDEX,
            })
        });
        for pass in frame.passes {
            let banked = pass.quad_vertex.is_some();
            let bindings = layouts.iter().position(|layout| layout.resources == pass.bindings).unwrap_or_else(|| {
                let entries: Vec<_> = pass.bindings.iter().map(layout_entry).collect();
                let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some(&pass.fragment), entries: &entries,
                });
                let index = layouts.len();
                layouts.push(BindingLayout { layout, resources: pass.bindings });
                index
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(&pass.fragment), bind_group_layouts: &[Some(&layouts[bindings].layout)], immediate_size: 0,
            });
            let targets: Vec<_> = pass.attachments.iter().map(|attachment| {
                Some(wgpu::ColorTargetState {
                    format: formats.get(attachment.target.as_str()).copied().unwrap_or(surface_format),
                    blend: pass.blend.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })
            }).collect();
            let descriptor = wgpu::RenderPipelineDescriptor {
                label: Some(&pass.fragment),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader, entry_point: Some(pass.quad_vertex.as_deref().unwrap_or(&pass.vertex)),
                    compilation_options: Default::default(), buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: match pass.topology {
                        Topology::Triangles => wgpu::PrimitiveTopology::TriangleList,
                        Topology::TriangleStrip if banked => wgpu::PrimitiveTopology::TriangleList,
                        Topology::TriangleStrip => wgpu::PrimitiveTopology::TriangleStrip,
                    },
                    ..Default::default()
                },
                depth_stencil: (!pass.depth.disabled()).then(|| wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth24Plus,
                    depth_write_enabled: Some(pass.depth != Depth::Test),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader, entry_point: Some(&pass.fragment),
                    compilation_options: Default::default(), targets: &targets,
                }),
                multiview_mask: None, cache: None,
            };
            let pipeline = device.create_render_pipeline(&descriptor);
            let prepare = pass.prepare.and_then(|plan| InstanceStage::create(
                device, &shader, plan, &layouts[bindings].resources, descriptor,
            ));
            let attachments = pass.attachments.iter().map(|attachment| {
                let load = if attachment.load {
                    wgpu::LoadOp::Load
                } else {
                    let value = if let Some(name) = &attachment.clear_parameter {
                        clear_parameters.iter().find(|(key, _)| *key == name)
                            .map(|(_, value)| *value).ok_or_else(|| format!("missing render clear value {name}"))?
                    } else {
                        let [r, g, b, a] = attachment.rgba.to_be_bytes().map(|byte| f64::from(byte) / 255.0);
                        wgpu::Color { r, g, b, a }
                    };
                    wgpu::LoadOp::Clear(value)
                };
                Ok(Attachment { view: textures.get(&attachment.target).cloned(), load })
            }).collect::<Result<Vec<_>, String>>()?;
            let slot = pass.draw.packed_count.as_ref().map(|source| {
                *packed_slots.entry((source.clone(), pass.draw.vertices)).or_insert_with(|| {
                    let args = use_indirect.then(|| device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(source),
                        contents: wgpu::util::DrawIndirectArgs { vertex_count: pass.draw.vertices, ..Default::default() }.as_bytes(),
                        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::INDIRECT,
                    }));
                    packed.push(Packed { source: source.clone(), args });
                    packed.len() - 1
                })
            });
            let targets: Vec<_> = pass.attachments.into_iter().map(|attachment| attachment.target).collect();
            let extent = extents[&targets[0]];
            let [width, height] = dimensions(extent, size);
            let viewport = pass.viewport.map_or([0, 0, width, height], |v| {
                [v.x * size[0], v.y * size[1], v.width * size[0], v.height * size[1]]
            });
            let depth_view = (!pass.depth.disabled()).then(|| {
                depths.entry(extent).or_insert_with(|| new_depth(width, height)).clone()
            });
            passes.push(Pass { pipeline, prepare, banked, depth: pass.depth, depth_view, bindings, attachments, targets, viewport, draw: pass.draw, packed: slot });
        }
        Ok(Self { textures, passes, layouts, packed, quads })
    }

    /// Rebind only when the allocations supplying named inputs change.
    pub fn bind(&self, device: &wgpu::Device, buffers: &[(&str, &wgpu::Buffer)]) -> Result<RenderBindings, String> {
        let buffer = |source: &str| buffers.iter().find(|(name, _)| *name == source)
            .map(|(_, buffer)| *buffer).ok_or_else(|| format!("missing render buffer {source}"));
        let packed_sources = self.packed.iter().map(|packed| {
            let source = buffer(&packed.source)?;
            if packed.args.is_some() && (!source.usage().contains(wgpu::BufferUsages::COPY_SRC) || source.size() < 4) {
                return Err(format!("packed count {} needs a four-byte COPY_SRC header", packed.source));
            }
            Ok(source.clone())
        }).collect::<Result<Vec<_>, String>>()?;
        let groups = self.layouts.iter().map(|layout| {
            let entries = layout.resources.iter().map(|binding| {
                let resource = if binding.resource == Resource::FloatTexture {
                    wgpu::BindingResource::TextureView(&self.textures[&binding.source])
                } else {
                    buffer(&binding.source)?.as_entire_binding()
                };
                Ok(wgpu::BindGroupEntry { binding: binding.slot, resource })
            }).collect::<Result<Vec<_>, String>>()?;
            Ok(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Ink frame inputs"), layout: &layout.layout, entries: &entries,
            }))
        }).collect::<Result<Vec<_>, String>>()?;
        let mut dependencies = Vec::new();
        let prepared = self.passes.iter().enumerate().map(|(index, pass)| {
            let Some(stage) = &pass.prepare else { return Ok(None); };
            let plan = &stage.plan;
            let bytes = u64::from(plan.capacity) * u64::from(plan.stride);
            let indexed = matches!(plan.output, PreparedOutput::Indices);
            if matches!(plan.output, PreparedOutput::Fragment(_)) {
                for b in &self.layouts[pass.bindings].resources {
                    if plan.inputs.contains(&b.slot) {
                        dependencies.push((b.source.clone(), index));
                    }
                }
            }
            // A frame may have several sets of application buffers. Each
            // set owns its own computed data and invalidation state.
            let scratch = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&plan.kernel), size: bytes,
                usage: if indexed { wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDEX }
                       else { wgpu::BufferUsages::STORAGE },
                mapped_at_creation: false,
            });
            let group = |layout: wgpu::BindGroupLayout, slots: &[u32], slot: u32| -> Result<_,String> {
                let mut entries = Vec::with_capacity(slots.len()+1);
                for binding in &self.layouts[pass.bindings].resources {
                    if !slots.contains(&binding.slot) {continue;}
                    let resource = if binding.resource == Resource::FloatTexture {
                        wgpu::BindingResource::TextureView(&self.textures[&binding.source])
                    } else {
                        buffer(&binding.source)?.as_entire_binding()
                    };
                    entries.push(wgpu::BindGroupEntry { binding: binding.slot, resource });
                }
                entries.push(wgpu::BindGroupEntry {binding:slot,resource:scratch.as_entire_binding()});
                Ok(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label:Some(&stage.plan.kernel),layout:&layout,entries:&entries,
                }))
            };
            Ok(Some(InstanceBindings {
                compute:group(stage.compute.get_bind_group_layout(0),&stage.plan.inputs,stage.plan.write)?,
                draw: match plan.output {
                    PreparedOutput::Indices => None,
                    PreparedOutput::Vertex(slot) | PreparedOutput::Fragment(slot) => Some(group(
                        stage.raster.get_bind_group_layout(0), &plan.draw_inputs, slot,
                    )?),
                },
                scratch,
                valid: AtomicBool::new(false),
            }))
        }).collect::<Result<Vec<_>,String>>()?;
        Ok(RenderBindings { groups, packed_sources, prepared, dependencies, tracked: false })
    }

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        bindings: &RenderBindings,
        capacity: impl Fn(&str) -> u32,
    ) {
        for (packed, source) in self.packed.iter().zip(&bindings.packed_sources) {
            if let Some(args) = &packed.args {
                encoder.copy_buffer_to_buffer(source, 0, args, 4, 4);
            }
        }
        let mut remaining = self.passes.as_slice();
        let instances = |pass: &Pass| pass.draw.packed_count.as_deref()
            .map(&capacity).unwrap_or(pass.draw.instances);
        while let Some((pass, following)) = remaining.split_first() {
            // Consecutive draws that load the same attachments keep their
            // colors and order within one hardware render pass.
            let count = 1 + following.iter().take_while(|next| {
                next.depth == pass.depth && next.depth != Depth::Clear && next.targets == pass.targets
                    && next.attachments.iter().all(|a| matches!(a.load, wgpu::LoadOp::Load))
            }).count();
            // Every texture read by this group comes from an earlier render
            // pass. Do not reorder any draws, including translucent instances.
            let start = self.passes.len()-remaining.len();
            let prepared = &bindings.prepared[start..start+count];
            for (pass,groups) in remaining[..count].iter().zip(prepared) {
                if let (Some(stage),Some(groups)) = (&pass.prepare,groups) {
                    let n = instances(pass);
                    if n == 0 { continue; }
                    let plan = &stage.plan;
                    let (items, rows) = match plan.output {
                        PreparedOutput::Fragment(_) => {
                            if bindings.tracked && groups.valid.swap(true, Ordering::Relaxed) { continue; }
                            (plan.capacity, 1)
                        }
                        _ if n > plan.capacity => continue,
                        PreparedOutput::Vertex(_) => (n, 1),
                        PreparedOutput::Indices => (pass.draw.vertices, n),
                    };
                    let mut compute = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label:Some(&stage.plan.kernel),timestamp_writes:None,
                    });
                    compute.set_pipeline(&stage.compute);
                    compute.set_bind_group(0,&groups.compute,&[]);
                    compute.dispatch_workgroups(items.div_ceil(plan.workgroup),rows,1);
                }
            }
            let attachments: [_; 4] = std::array::from_fn(|index| pass.attachments.get(index).map(|attachment|
                wgpu::RenderPassColorAttachment {
                    view: attachment.view.as_ref().unwrap_or(target), depth_slice: None, resolve_target: None,
                    ops: wgpu::Operations { load: attachment.load, store: wgpu::StoreOp::Store },
                }
            ));
            let depth_stencil_attachment = pass.depth_view.as_ref().map(|view| {
                wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: if pass.depth == Depth::Clear { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }
            });
            let mut raster = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                depth_stencil_attachment,
                label: Some("Ink render pass"), color_attachments: &attachments[..pass.attachments.len()],
                ..Default::default()
            });
            for (pass,groups) in remaining[..count].iter().zip(prepared) {
                let [x, y, width, height] = pass.viewport;
                raster.set_viewport(x as f32, y as f32, width as f32, height as f32, 0.0, 1.0);
                raster.set_scissor_rect(x, y, width, height);
                if let (Some(stage),Some(groups)) = (&pass.prepare,groups) {
                    let n=instances(pass);
                    if n==0 {continue;}
                    if n <= stage.plan.capacity || matches!(stage.plan.output, PreparedOutput::Fragment(_)) {
                        raster.set_pipeline(&stage.raster);
                        if let Some(draw) = &groups.draw {
                            raster.set_bind_group(0, draw, &[]);
                            if pass.banked {
                                draw_quads(&mut raster, self.quads.as_ref().unwrap(), n);
                            } else {
                                raster.draw(0..pass.draw.vertices,0..n);
                            }
                        } else {
                            raster.set_bind_group(0, &bindings.groups[pass.bindings], &[]);
                            raster.set_index_buffer(groups.scratch.slice(..), wgpu::IndexFormat::Uint32);
                            raster.draw_indexed(0..pass.draw.vertices * n, 0, 0..1);
                        }
                        continue;
                    }
                }
                raster.set_pipeline(&pass.pipeline);
                raster.set_bind_group(0, &bindings.groups[pass.bindings], &[]);
                if pass.banked {
                    draw_quads(&mut raster, self.quads.as_ref().unwrap(), instances(pass));
                } else if let Some(packed) = pass.packed.map(|index| &self.packed[index]) {
                    if let Some(args) = &packed.args {
                        raster.draw_indirect(args, 0);
                    } else {
                        raster.draw(0..pass.draw.vertices, 0..capacity(&packed.source));
                    }
                } else {
                    raster.draw(0..pass.draw.vertices, 0..pass.draw.instances);
                }
            }
            remaining = &remaining[count..];
        }
    }
}

fn layout_entry(binding: &schema::Binding) -> wgpu::BindGroupLayoutEntry {
    let mut visibility = wgpu::ShaderStages::empty();
    visibility.set(wgpu::ShaderStages::VERTEX, binding.vertex);
    visibility.set(wgpu::ShaderStages::FRAGMENT, binding.fragment);
    let ty = match binding.resource {
        Resource::FloatTexture => wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        kind => wgpu::BindingType::Buffer {
            ty: if kind == Resource::Uniform { wgpu::BufferBindingType::Uniform }
                else { wgpu::BufferBindingType::Storage { read_only: true } },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
    };
    wgpu::BindGroupLayoutEntry { binding: binding.slot, visibility, ty, count: None }
}
