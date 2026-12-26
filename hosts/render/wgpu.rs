//! Ink render host for wgpu.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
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

fn select_frame(mut frame: Frame, size: [u32; 2], limit: u32) -> Result<Frame, String> {
    let fits = |frame: &Frame| frame.textures.iter().all(|texture| dimensions(texture.extent(), size)
        .into_iter().all(|dimension| dimension > 0 && dimension <= limit));
    if !fits(&frame) {
        if let Some(fallback) = frame.fallback.take() { frame = *fallback; }
    }
    if size.contains(&0) || size.iter().any(|dimension| *dimension > limit) || !fits(&frame) {
        return Err("render frame textures exceed device limits".into());
    }
    Ok(frame)
}

fn prepared_storage(plan: &schema::InstanceStage, bindings: &[schema::Binding]) -> u32 {
    let reads = bindings.iter().filter(|b|
        b.resource == Resource::ReadOnlyStorage && plan.inputs.contains(&b.slot)).count() as u32;
    // Visibility adds one write to the producer. The separate order
    // preserving scan has three storage buffers of its own.
    let compute = if plan.visibility.is_some() { (reads + 2).max(3) } else { reads + 1 };
    compute.max(plan.raster_storage)
}

// Required raster layouts must fit even when every optional stage is
// enabled. One binding visible from both stages uses one slot in each.
fn frame_storage(frame: &Frame, limit: u32) -> Result<u32, String> {
    let mut peak = 0;
    for pass in &frame.passes {
        let (mut vertex, mut fragment) = (0, 0);
        for binding in &pass.bindings {
            if binding.resource == Resource::ReadOnlyStorage {
                vertex += u32::from(binding.vertex);
                fragment += u32::from(binding.fragment);
            }
        }
        for (stage, slots) in [("vertex", vertex), ("fragment", fragment)] {
            if slots > limit {
                return Err(format!("render pass {}/{} {stage} requires {slots} storage buffers, max_storage_buffers_per_shader_stage is {limit}",
                    pass.vertex, pass.fragment));
            }
            peak = peak.max(slots);
        }
        if let Some(plan) = &pass.prepare {
            peak = peak.max(prepared_storage(plan, &pass.bindings));
        }
    }
    for plan in &frame.expansions {
        peak = peak.max(plan.inputs.len() as u32 + 1);
    }
    Ok(peak)
}

#[test]
fn storage_requirements_follow_visibility_and_keep_optional_plans_optional() {
    let mut frame: Frame = serde_json::from_str(r#"{
        "textures": [], "passes": [{
            "vertex": "mesh", "fragment": "shade", "topology": "Triangles", "blend": false,
            "draw": {"vertices": 3, "instances": 1}, "attachments": [], "bindings": []
        }]
    }"#).unwrap();
    let bindings = &mut frame.passes[0].bindings;
    for slot in 0..=16 {
        bindings.push(schema::Binding {
            slot, source: format!("data{slot}"),
            resource: if slot == 16 { Resource::Uniform } else { Resource::ReadOnlyStorage },
            vertex: slot <= 7 || slot == 16, fragment: slot >= 7,
        });
    }
    assert_eq!(frame_storage(&frame, 16).unwrap(), 9);
    let error = frame_storage(&frame, 8).unwrap_err();
    assert!(error.contains("mesh/shade fragment requires 9") && error.ends_with("is 8"));
    frame.passes[0].bindings[15].resource = Resource::UintTexture;
    assert_eq!(frame_storage(&frame, 8).unwrap(), 8);
    frame.passes[0].prepare = Some(serde_json::from_str(r#"{
        "kernel":"pack", "entry":"banked_mesh", "workgroup":64, "capacity":128, "stride":16,
        "write":19, "visibility":20, "output":{"Vertex":18}, "raster_storage":8,
        "inputs":[0,1,2,3,4,5,6,7,16], "draw_inputs":[7,8,9,10,11,12,13,14,15]
    }"#).unwrap());
    assert_eq!(frame_storage(&frame, 8).unwrap(), 10);
    frame.passes[0].prepare.as_mut().unwrap().raster_storage = 11;
    assert_eq!(frame_storage(&frame, 8).unwrap(), 11);
    frame.passes[0].bindings[8].vertex = true;
    assert!(frame_storage(&frame, 8).unwrap_err().contains("mesh/shade vertex requires 9"));
    frame.textures.push(schema::Texture {
        name: "wide".into(), scale: 16, height_scale: None, size: None, format: TextureFormat::Rgba8Unorm,
    });
    frame.fallback = Some(serde_json::from_str(r#"{"textures": [], "passes": []}"#).unwrap());
    let fallback = select_frame(frame, [960, 540], 8192).unwrap();
    assert_eq!(frame_storage(&fallback, 8).unwrap(), 0);
}

struct Expansion {
    plan: schema::Expansion,
    kernel: wgpu::ComputePipeline,
}

impl Expansion {
    fn create(device: &wgpu::Device, shader: &wgpu::ShaderModule, plan: schema::Expansion) -> Option<Self> {
        let limits = device.limits();
        let size = u64::from(plan.capacity) * u64::from(plan.stride);
        if !matches!(device.adapter_info().backend,
                wgpu::Backend::Metal | wgpu::Backend::Vulkan | wgpu::Backend::Dx12)
            || size > limits.max_buffer_size || size > u64::from(limits.max_storage_buffer_binding_size)
            || plan.workgroup > limits.max_compute_workgroup_size_x
            || plan.workgroup > limits.max_compute_invocations_per_workgroup
            || plan.capacity.div_ceil(plan.workgroup) > limits.max_compute_workgroups_per_dimension
            || plan.inputs.len() as u32 + 1 > limits.max_storage_buffers_per_shader_stage {
            return None;
        }
        let kernel = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(&plan.kernel), layout: None, module: shader,
            entry_point: Some(&plan.kernel), compilation_options: Default::default(), cache: None,
        });
        Some(Self { plan, kernel })
    }
}

struct ExpandedBuffer {
    source: String,
    inputs: Vec<String>,
    table: wgpu::Buffer,
    group: wgpu::BindGroup,
    valid: AtomicBool,
}

// Offscreen textures belong to the frame. Switching the binding set must
// force a complete draw even when both sets have unchanged input words.
#[derive(Default)]
struct History {
    owner: Weak<AtomicUsize>,
    words: Vec<Option<u32>>,
}

pub struct RenderFrame {
    retention: Option<schema::Retention>,
    history: Mutex<History>,
    expansions: Vec<Expansion>,
    textures: BTreeMap<String, wgpu::TextureView>,
    passes: Vec<Pass>,
    layouts: Vec<BindingLayout>,
    packed: Vec<Packed>,
    indexed: Vec<Indexed16>,
    quads: Option<wgpu::Buffer>,
}

pub struct RenderBindings {
    expanded: Vec<Option<ExpandedBuffer>>,
    groups: Vec<wgpu::BindGroup>,
    packed_sources: Vec<wgpu::Buffer>,
    indices: Vec<wgpu::Buffer>,
    prepared: Vec<Option<InstanceBindings>>,
    dependencies: Vec<(String, usize)>,
    watched: Vec<(String, usize)>,
    dirty: Arc<AtomicUsize>,
    tracked: bool,
}

impl RenderBindings {
    /// Enable reuse of computed tables and offscreen passes. Submit draws
    /// in recording order. Call invalidate before recording the next draw
    /// after changing any buffer, including non-presented steps.
    pub fn track_writes(&mut self) {
        self.tracked = true;
    }

    pub fn invalidate(&self, source: &str) {
        if let Some((_, first)) = self.watched.iter().find(|(name, _)| name == source) {
            self.dirty.fetch_min(*first, Ordering::Relaxed);
        }
        for stage in self.expanded.iter().flatten() {
            if stage.inputs.iter().any(|s| s == source) {
                stage.valid.store(false, Ordering::Relaxed);
            }
        }
        for (name, index) in &self.dependencies {
            if name == source {
                self.prepared[*index].as_ref().unwrap().prepared_count.store(0, Ordering::Relaxed);
            }
        }
    }
}

struct InstanceBindings {
    stream: Option<QuadStream>,
    compute: wgpu::BindGroup,
    draw: Option<wgpu::BindGroup>,
    variant: Option<wgpu::BindGroup>,
    scratch: wgpu::Buffer,
    reusable: bool,
    prepared_count: Arc<AtomicU32>,
}

// Preserve winding and primitive order. The last index fits in a u16.
const QUADS: u32 = 1 << 14;

fn quad_indices(backdrops: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(QUADS as usize * if backdrops { 24 } else { 12 });
    for quad in 0..QUADS {
        let n = (4 * quad) as u16;
        for corner in [n, n + 1, n + 2, n + 2, n + 1, n + 3] {
            bytes.extend_from_slice(&corner.to_le_bytes());
        }
    }
    // Reverse the order of triangles, keeping the original vertices in
    // each triangle. This preserves winding, interpolation and flat values.
    if backdrops {
        for quad in (0..QUADS).rev() {
            let n = (4 * quad) as u16;
            for corner in [n + 2, n + 1, n + 3, n, n + 1, n + 2] {
                bytes.extend_from_slice(&corner.to_le_bytes());
            }
        }
    }
    bytes
}

fn draw_quads(raster: &mut wgpu::RenderPass<'_>, indices: &wgpu::Buffer, n: u32, backdrop: bool) {
    if n == 0 { return; }
    raster.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
    if backdrop {
        // A partial bank uses the suffix of the reversed stream. Keep the
        // original instance index, including for the first bank submitted.
        for bank in (0..n.div_ceil(QUADS)).rev() {
            let used = (n - bank * QUADS).min(QUADS);
            raster.draw_indexed((2 * QUADS - used) * 6..12 * QUADS, 0, bank..bank + 1);
        }
        return;
    }
    let banks = n / QUADS;
    if banks > 0 { raster.draw_indexed(0..6 * QUADS, 0, 0..banks); }
    let tail = n % QUADS;
    if tail > 0 { raster.draw_indexed(0..6 * tail, 0, banks..banks + 1); }
}

// Optional compaction for ordered four-vertex strips. These programs
// only see visibility bits and indices, never application state.
// The emitter appends ORDERED_QUADS from the common WebGPU/wgpu shader.

struct QuadScan {
    integrate: wgpu::ComputePipeline,
    scatter: wgpu::ComputePipeline,
}

struct QuadStream {
    bits: wgpu::Buffer,
    commands: wgpu::Buffer,
    integrate: wgpu::BindGroup,
    scatter: wgpu::BindGroup,
}

impl QuadScan {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Ink ordered quads"),
            source: wgpu::ShaderSource::Wgsl(ORDERED_QUADS.into()),
        });
        let pipeline = |name| device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(name), layout: None, module: &module, entry_point: Some(name),
            compilation_options: Default::default(), cache: None,
        });
        Self { integrate: pipeline("integrate"), scatter: pipeline("scatter") }
    }

    fn bind(&self, device: &wgpu::Device, count: u32) -> QuadStream {
        use wgpu::BufferUsages as Usage;
        let buffer = |name, size, extra| device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(name), size, usage: Usage::STORAGE | extra, mapped_at_creation: false,
        });
        let words = u64::from(count.div_ceil(32));
        let bits = buffer("Ink visible bits", words * 4, Usage::COPY_DST);
        let offsets = buffer("Ink visible offsets", words * 4, Usage::empty());
        let commands = buffer("Ink quad indices", 20 + words * 32 * 24, Usage::INDEX | Usage::INDIRECT);
        let group = |p: &wgpu::ComputePipeline| device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Ink ordered quads"), layout: &p.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {binding: 0, resource: bits.as_entire_binding()},
                wgpu::BindGroupEntry {binding: 1, resource: offsets.as_entire_binding()},
                wgpu::BindGroupEntry {binding: 2, resource: commands.as_entire_binding()},
            ],
        });
        QuadStream { integrate: group(&self.integrate), scatter: group(&self.scatter), bits, commands }
    }

    fn run(&self, pass: &mut wgpu::ComputePass<'_>, stream: &QuadStream, n: u32) {
        pass.set_pipeline(&self.integrate);
        pass.set_bind_group(0, &stream.integrate, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        pass.set_pipeline(&self.scatter);
        pass.set_bind_group(0, &stream.scatter, &[]);
        pass.dispatch_workgroups(n.div_ceil(128), 1, 1);
    }
}

struct InstanceStage {
    scan: Option<QuadScan>,
    plan: schema::InstanceStage,
    compute: wgpu::ComputePipeline,
    raster: wgpu::RenderPipeline,
    variant: Option<wgpu::RenderPipeline>,
    span: Option<wgpu::RenderPipeline>,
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
        if !matches!(device.adapter_info().backend,
            wgpu::Backend::Metal | wgpu::Backend::Vulkan | wgpu::Backend::Dx12)
            || bytes > limits.max_buffer_size
            || bytes > u64::from(limits.max_storage_buffer_binding_size)
            || plan.workgroup > limits.max_compute_workgroup_size_x
            || plan.workgroup > limits.max_compute_invocations_per_workgroup
            || (indexed && (plan.capacity > dispatch_limit || (plan.stride / 4).div_ceil(plan.workgroup) > dispatch_limit))
            || (!indexed && plan.capacity.div_ceil(plan.workgroup) > dispatch_limit)
            || prepared_storage(&plan, resources) > limits.max_storage_buffers_per_shader_stage
            || (plan.visibility.is_some() && (
                limits.max_compute_workgroup_size_x < 256 || limits.max_compute_invocations_per_workgroup < 256
                || limits.max_compute_workgroup_storage_size < 1024
                || plan.capacity.div_ceil(128) > dispatch_limit
                || 20 + u64::from(plan.capacity.div_ceil(32)) * 768 >
                    limits.max_buffer_size.min(u64::from(limits.max_storage_buffer_binding_size)))) {
            return None;
        }
        let compute = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(&plan.kernel), layout: None, module: shader,
            entry_point: Some(&plan.kernel), compilation_options: Default::default(), cache: None,
        });
        if !indexed { descriptor.layout = None; }
        let prepared = if matches!(plan.output, PreparedOutput::Fragment(_)) {
            wgpu::RenderPipelineDescriptor {
                fragment: Some(wgpu::FragmentState {
                    entry_point: Some(&plan.entry), ..descriptor.fragment?
                }),
                ..descriptor
            }
        } else {
            wgpu::RenderPipelineDescriptor {
                vertex: wgpu::VertexState { entry_point: Some(&plan.entry), ..descriptor.vertex },
                ..descriptor
            }
        };
        let raster = device.create_render_pipeline(&prepared);
        let span = if let Some(s) = plan.variant.as_ref().and_then(|v| v.span.as_ref()) {
            // Indexed pipelines share the original explicit bind group layout.
            if !indexed { return None; }
            let mut desc = prepared.clone();
            desc.fragment.as_mut()?.entry_point = Some(&s.entry);
            Some(device.create_render_pipeline(&desc))
        } else {
            None
        };
        let variant = if let Some(v) = &plan.variant {
            Some(device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                fragment: Some(wgpu::FragmentState {
                    entry_point: Some(&v.entry), ..prepared.fragment?
                }),
                ..prepared
            }))
        } else {
            None
        };
        let scan = plan.visibility.map(|_| QuadScan::new(device));
        Some(Self {plan,compute,raster,variant,span,scan})
    }
}

struct Pass {
    pipeline: wgpu::RenderPipeline,
    prepare: Option<InstanceStage>,
    banked: bool,
    backdrop: bool,
    blend: bool,
    depth: Depth,
    depth_view: Option<wgpu::TextureView>,
    bindings: usize,
    attachments: Vec<Attachment>,
    targets: Vec<String>,
    viewport: [u32; 4],
    draw: schema::Draw,
    packed: Option<usize>,
    indexed: Option<usize>,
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

// Several passes (including split views) can consume the same packet.
// Its ranges are valid only for the index allocation checked with it.
struct Indexed16 {
    source: String,
    packets: String,
    first: usize,
}

impl Indexed16 {
    fn watch(&self, watched: &mut Vec<(String, usize)>) {
        for source in [&self.source, &self.packets] {
            if let Some((_, pass)) = watched.iter_mut().find(|(name, _)| name == source) {
                *pass = (*pass).min(self.first);
            } else {
                watched.push((source.clone(), self.first));
            }
        }
    }

    fn checked<'a>(&self, inputs: &'a BTreeMap<String, Vec<u32>>, index_words: u64) -> Result<&'a [u32], String> {
        let words = inputs.get(&self.packets)
            .ok_or_else(|| format!("missing CPU draw packets {}", self.packets))?;
        schema::validate_indexed16(words, index_words)
            .map_err(|err| format!("{} indexing {}: {err}", self.packets, self.source))?;
        Ok(&words[1..1 + 5 * words[0] as usize])
    }
}

fn indexed_ranges(rows: &[u32]) -> impl Iterator<Item = (std::ops::Range<u32>, i32, std::ops::Range<u32>)> + '_ {
    // firstIndex counts u16 elements, including odd offsets into a word.
    // Validation bounds both sums and requires firstInstance to be zero.
    rows.chunks_exact(5).map(|row| (row[2]..row[2] + row[0], row[3] as i32, 0..row[1]))
}

#[test]
fn indexed_rows_preserve_odd_offsets_signed_bases_and_order() {
    let draw = Indexed16 { source: "mesh".into(), packets: "rows".into(), first: 2 };
    let mut inputs = BTreeMap::new();
    assert!(draw.checked(&inputs, 5).is_err());
    inputs.insert("rows".into(), vec![2, 3, 2, 1, 65536, 0, 6, 1, 4, 2147418112, 0, 99]);
    // The second row must fit the actual allocation, even if another pass
    // already validated the first row or used a larger mesh.
    assert!(draw.checked(&inputs, 4).is_err());
    let rows = draw.checked(&inputs, 5).unwrap();
    assert_eq!(indexed_ranges(rows).collect::<Vec<_>>(),
        vec![(1..4, 65536, 0..2), (4..10, 2147418112, 0..1)]);
    inputs.get_mut("rows").unwrap()[0] = 0;
    assert_eq!(indexed_ranges(draw.checked(&inputs, 5).unwrap()).count(), 0);
}

#[test]
fn index_and_packet_uploads_invalidate_the_earliest_consumer() {
    let mut watched = vec![("rows".to_string(), 7), ("uniform".to_string(), 1)];
    Indexed16 { source: "mesh".into(), packets: "rows".into(), first: 2 }.watch(&mut watched);
    Indexed16 { source: "mesh".into(), packets: "rows".into(), first: 4 }.watch(&mut watched);
    assert_eq!(watched, vec![("rows".to_string(), 2), ("uniform".to_string(), 1), ("mesh".to_string(), 2)]);
}

impl RenderFrame {
    /// Upper bound on the immutable packet prefix needed by draw_with_inputs.
    #[allow(dead_code)] // Standalone hosts may supply the complete buffer.
    pub const MAX_INDEXED16_WORDS: usize = schema::MAX_INDEXED16_WORDS;

    /// Upper bound for standalone hosts without a known render size.
    #[allow(dead_code)]
    pub fn storage_slots() -> Result<u32, String> {
        let frame: Frame = serde_json::from_str(include_str!("frame.json")).map_err(|e| e.to_string())?;
        let mut slots = 0;
        let mut current = Some(&frame);
        while let Some(frame) = current {
            slots = slots.max(frame_storage(frame, u32::MAX)?);
            current = frame.fallback.as_deref();
        }
        Ok(slots)
    }

    /// Negotiate only for the texture-compatible frame. Optional kernels
    /// that exceed the adapter's limit fall back to the original pass.
    pub fn configure_storage(size: [u32; 2], required: &mut wgpu::Limits, available: &wgpu::Limits)
        -> Result<(), String>
    {
        let frame = serde_json::from_str(include_str!("frame.json")).map_err(|e| e.to_string())?;
        let side = required.max_texture_dimension_2d.min(available.max_texture_dimension_2d);
        let selected = select_frame(frame, size, side)?;
        let limit = available.max_storage_buffers_per_shader_stage;
        let slots = frame_storage(&selected, limit)?;
        required.max_storage_buffers_per_shader_stage =
            required.max_storage_buffers_per_shader_stage.max(slots).min(limit);
        Ok(())
    }

    pub fn new(
        device: &wgpu::Device,
        surface_format: wgpu::TextureFormat,
        size: [u32; 2],
        clear_parameters: &[(&str, wgpu::Color)],
    ) -> Result<Self, String> {
        let limits = device.limits();
        let frame = serde_json::from_str(include_str!("frame.json")).map_err(|e| e.to_string())?;
        let frame = select_frame(frame, size, limits.max_texture_dimension_2d)?;
        frame_storage(&frame, limits.max_storage_buffers_per_shader_stage)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Ink render frame"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let expansions = frame.expansions.into_iter()
            .filter_map(|plan| Expansion::create(device, &shader, plan)).collect();
        let formats: BTreeMap<_, _> = frame.textures.iter()
            .map(|texture| (texture.name.as_str(), match texture.format {
                TextureFormat::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
                TextureFormat::R32Uint => wgpu::TextureFormat::R32Uint,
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
        let mut indexed = Vec::new();
        let mut indexed_slots = BTreeMap::new();
        let mut passes = Vec::new();
        let mut layouts: Vec<BindingLayout> = Vec::new();
        let backdrops = frame.passes.iter().any(schema::Pass::backdrop);
        let quads = frame.passes.iter().any(|p| p.quad_vertex.is_some()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Ink quad indices"), contents: &quad_indices(backdrops), usage: wgpu::BufferUsages::INDEX,
            })
        });
        for pass in frame.passes {
            let index_slot = if let Some(source) = &pass.draw.index16 {
                if pass.draw.vertices != 0 || pass.draw.instances != 0
                    || !matches!(pass.topology, Topology::Triangles) || pass.quad_vertex.is_some() {
                    return Err(format!("invalid indexed triangle pass {}", pass.vertex));
                }
                let packets = pass.draw.packed_count.as_ref()
                    .ok_or_else(|| format!("missing draw packet source for {source}"))?;
                Some(*indexed_slots.entry((source.clone(), packets.clone())).or_insert_with(|| {
                    indexed.push(Indexed16 { source: source.clone(), packets: packets.clone(), first: passes.len() });
                    indexed.len() - 1
                }))
            } else {
                None
            };
            let banked = pass.quad_vertex.is_some();
            let backdrop = pass.backdrop();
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
                    depth_compare: Some(if backdrop { wgpu::CompareFunction::Less } else { wgpu::CompareFunction::LessEqual }),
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
            // Instance preparation expects a single instance count and a
            // fixed vertex range. A packet instead owns both ranges per row.
            let prepare = pass.prepare.filter(|_| index_slot.is_none()).and_then(|plan| InstanceStage::create(
                device, &shader, plan, &layouts[bindings].resources, descriptor,
            ));
            let attachments = pass.attachments.iter().map(|attachment| {
                let load = if attachment.load {
                    wgpu::LoadOp::Load
                } else {
                    let value = if formats.get(attachment.target.as_str()) == Some(&wgpu::TextureFormat::R32Uint) {
                        wgpu::Color { r: f64::from(attachment.rgba), g: 0.0, b: 0.0, a: 0.0 }
                    } else if let Some(name) = &attachment.clear_parameter {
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
            let slot = pass.draw.packed_count.as_ref().filter(|_| index_slot.is_none()).map(|source| {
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
            passes.push(Pass { pipeline, prepare, banked, backdrop, blend: pass.blend, depth: pass.depth, depth_view, bindings, attachments, targets, viewport, draw: pass.draw, packed: slot, indexed: index_slot });
        }
        Ok(Self { textures, passes, layouts, packed, indexed, quads, expansions,
            retention: frame.retention, history: Mutex::default() })
    }

    /// Rebind only when the allocations supplying named inputs change.
    pub fn bind(&self, device: &wgpu::Device, buffers: &[(&str, &wgpu::Buffer)]) -> Result<RenderBindings, String> {
        let buffer = |source: &str| buffers.iter().find(|(name, _)| *name == source)
            .map(|(_, buffer)| *buffer).ok_or_else(|| format!("missing render buffer {source}"));
        // Index fetches use the original storage words even when a shader
        // binding with the same name has a compiler-expanded representation.
        let indices = self.indexed.iter().map(|draw| {
            let source = buffer(&draw.source)?;
            if !source.usage().contains(wgpu::BufferUsages::INDEX)
                || source.size() == 0 || source.size() % 4 != 0 {
                return Err(format!("{} needs a word-aligned INDEX buffer", draw.source));
            }
            Ok(source.clone())
        }).collect::<Result<Vec<_>, String>>()?;
        // Always bind uploaded inputs to the expansion itself. This avoids
        // order-dependent chains or a read/write alias between expansions.
        let expanded = self.expansions.iter().map(|stage| {
            let plan = &stage.plan;
            let size = u64::from(plan.capacity) * u64::from(plan.stride);
            if buffer(&plan.source)?.size() >= size { return Ok(None); }
            let table = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&plan.source), size,
                usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false,
            });
            let mut entries = Vec::with_capacity(plan.inputs.len() + 1);
            for (slot, source) in &plan.inputs {
                entries.push(wgpu::BindGroupEntry {
                    binding: *slot, resource: buffer(source)?.as_entire_binding(),
                });
            }
            entries.push(wgpu::BindGroupEntry { binding: plan.write, resource: table.as_entire_binding() });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(&plan.kernel), layout: &stage.kernel.get_bind_group_layout(0), entries: &entries,
            });
            Ok(Some(ExpandedBuffer {
                source: plan.source.clone(), inputs: plan.inputs.iter().map(|(_, s)| s.clone()).collect(),
                group, table, valid: AtomicBool::new(false),
            }))
        }).collect::<Result<Vec<_>, String>>()?;
        let replacement = |source: &str| expanded.iter().flatten().find(|s| s.source == source);
        let buffer = |source: &str| match replacement(source) {
            Some(stage) => Ok(&stage.table),
            None => buffer(source),
        };
        let packed_sources = self.packed.iter().map(|packed| {
            let source = buffer(&packed.source)?;
            if packed.args.is_some() && (!source.usage().contains(wgpu::BufferUsages::COPY_SRC) || source.size() < 4) {
                return Err(format!("packed count {} needs a four-byte COPY_SRC header", packed.source));
            }
            Ok(source.clone())
        }).collect::<Result<Vec<_>, String>>()?;
        let groups = self.layouts.iter().map(|layout| {
            let entries = layout.resources.iter().map(|binding| {
                let resource = if binding.resource.is_texture() {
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
        let mut shared_streams = BTreeMap::new();
        let prepared = self.passes.iter().enumerate().map(|(index, pass)| {
            let Some(stage) = &pass.prepare else { return Ok(None); };
            let plan = &stage.plan;
            let bytes = u64::from(plan.capacity) * u64::from(plan.stride);
            let indexed = matches!(plan.output, PreparedOutput::Indices);
            let inputs: Vec<_> = self.layouts[pass.bindings].resources.iter()
                .filter(|b| plan.inputs.contains(&b.slot)).collect();
            let reusable = inputs.iter().all(|b| !b.resource.is_texture());
            if reusable {
                for b in &inputs {
                    if let Some(stage) = replacement(&b.source) {
                        dependencies.extend(stage.inputs.iter().map(|s| (s.clone(), index)));
                    } else {
                        dependencies.push((b.source.clone(), index));
                    }
                }
            }
            let allocate = || {
                let scratch = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(&plan.kernel), size: bytes,
                    usage: if indexed { wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDEX }
                           else { wgpu::BufferUsages::STORAGE },
                    mapped_at_creation: false,
                });
                (scratch, Arc::new(AtomicU32::new(0)))
            };
            // Matching views can share an index stream or a vertex table.
            // Compacted quads also produce a mask and indirect draw command.
            // Those stay local to each view, as do texture-dependent stages.
            let share_vertex = matches!(plan.output, PreparedOutput::Vertex(_)) && stage.scan.is_none();
            let (scratch, prepared_count) = if (indexed || share_vertex) && reusable {
                let slots: Vec<_> = inputs.iter().map(|b| (b.slot, &b.source)).collect();
                let key = (&plan.kernel, slots, indexed, plan.stride, plan.capacity,
                           pass.draw.vertices, pass.draw.instances, &pass.draw.packed_count);
                shared_streams.entry(key).or_insert_with(allocate).clone()
            } else {
                allocate()
            };
            let stream = stage.scan.as_ref().map(|scan| scan.bind(device, plan.capacity));
            let group = |layout: wgpu::BindGroupLayout, slots: &[u32], slot: u32| -> Result<_,String> {
                let mut entries = Vec::with_capacity(slots.len()+1);
                for binding in &self.layouts[pass.bindings].resources {
                    if !slots.contains(&binding.slot) {continue;}
                    let resource = if binding.resource.is_texture() {
                        wgpu::BindingResource::TextureView(&self.textures[&binding.source])
                    } else {
                        buffer(&binding.source)?.as_entire_binding()
                    };
                    entries.push(wgpu::BindGroupEntry { binding: binding.slot, resource });
                }
                if slot == plan.write {
                    if let (Some(binding), Some(stream)) = (plan.visibility, &stream) {
                        entries.push(wgpu::BindGroupEntry { binding, resource: stream.bits.as_entire_binding() });
                    }
                }
                entries.push(wgpu::BindGroupEntry {binding:slot,resource:scratch.as_entire_binding()});
                Ok(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label:Some(&stage.plan.kernel),layout:&layout,entries:&entries,
                }))
            };
            // Automatic layouts belong to a single pipeline. The two draw
            // groups reference the very same scratch and uploaded buffers.
            let draw_group = |pipeline: &wgpu::RenderPipeline, slots: &[u32]| match plan.output {
                PreparedOutput::Indices => Ok(None),
                PreparedOutput::Vertex(slot) | PreparedOutput::Fragment(slot) => group(
                    pipeline.get_bind_group_layout(0), slots, slot,
                ).map(Some),
            };
            Ok(Some(InstanceBindings {
                compute:group(stage.compute.get_bind_group_layout(0),&stage.plan.inputs,stage.plan.write)?,
                draw: draw_group(&stage.raster, &plan.draw_inputs)?,
                variant: match (&stage.variant, &plan.variant) {
                    (Some(pipeline), Some(variant)) => draw_group(pipeline, &variant.inputs)?,
                    _ => None,
                },
                scratch, stream, reusable, prepared_count,
            }))
        }).collect::<Result<Vec<_>,String>>()?;
        let mut watched = self.retention.as_ref().map(|p| p.inputs.clone()).unwrap_or_default();
        if self.retention.is_some() {
            for draw in &self.indexed { draw.watch(&mut watched); }
        }
        Ok(RenderBindings { groups, packed_sources, indices, prepared, dependencies, tracked: false, expanded,
            watched, dirty: Arc::new(AtomicUsize::new(0)) })
    }

    fn retained(&self, bindings: &RenderBindings, words: Option<&BTreeMap<String, Vec<u32>>>) -> usize {
        let Some(plan) = &self.retention else { return 0 };
        let mut history = self.history.lock().unwrap();
        let Some(words) = words.filter(|_| bindings.tracked) else {
            history.owner = Weak::new();
            return 0;
        };
        let owner = Arc::downgrade(&bindings.dirty);
        let mut first = bindings.dirty.swap(usize::MAX, Ordering::Relaxed);
        if !history.owner.ptr_eq(&owner) {
            history.owner = owner;
            first = 0;
        }
        plan.prefix(first, &mut history.words, words)
    }

    #[allow(dead_code)] // Count-only hosts keep the original entry point.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        bindings: &RenderBindings,
        capacity: impl Fn(&str) -> u32,
    ) {
        assert!(self.indexed.is_empty(), "indexed draws require RenderFrame::draw_with_inputs with CPU draw packets");
        self.record(encoder, target, bindings, self.retained(bindings, None), &[], capacity, |_, _| None)
    }

    /// The host must pass the current contents of its uploaded buffers,
    /// including any unchanged suffix retained after a prefix write.
    #[allow(dead_code)] // Optional for count-only hosts.
    pub fn draw_with_inputs(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        bindings: &RenderBindings,
        words: &BTreeMap<String, Vec<u32>>,
    ) -> Result<(), String> {
        // Check the whole frame before advancing retention, updating a
        // prepared stream, or encoding the first pass. Never GPU-read back
        // the index table or treat the row count as an instance count.
        let indexed = self.indexed.iter().zip(&bindings.indices)
            .map(|(draw, indices)| draw.checked(words, indices.size() / 4))
            .collect::<Result<Vec<_>, String>>()?;
        self.record(encoder, target, bindings, self.retained(bindings, Some(words)), &indexed,
            |name| words[name][0], |name, word| words.get(name)?.get(word).copied());
        Ok(())
    }

    fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        bindings: &RenderBindings,
        skip: usize,
        indexed: &[&[u32]],
        capacity: impl Fn(&str) -> u32,
        read: impl Fn(&str, usize) -> Option<u32>,
    ) {
        for (stage, data) in self.expansions.iter().zip(&bindings.expanded) {
            let Some(data) = data else { continue; };
            if bindings.tracked && data.valid.swap(true, Ordering::Relaxed) { continue; }
            let plan = &stage.plan;
            let mut compute = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(&plan.kernel), timestamp_writes: None,
            });
            compute.set_pipeline(&stage.kernel);
            compute.set_bind_group(0, &data.group, &[]);
            compute.dispatch_workgroups(plan.capacity.div_ceil(plan.workgroup), 1, 1);
        }
        for (packed, source) in self.packed.iter().zip(&bindings.packed_sources) {
            if let Some(args) = &packed.args {
                encoder.copy_buffer_to_buffer(source, 0, args, 4, 4);
            }
        }
        let mut remaining = &self.passes[skip..];
        let instances = |pass: &Pass| pass.draw.packed_count.as_deref()
            .map(&capacity).unwrap_or(pass.draw.instances);
        while let Some((pass, following)) = remaining.split_first() {
            // Only move a declared backdrop past opaque depth writers on
            // exactly the same attachments. Stop at any blend, test or clear.
            let count = 1 + following.iter().take_while(|next| {
                let compatible = if pass.backdrop {
                    next.depth == Depth::Write && !next.blend
                } else {
                    next.depth == pass.depth && next.depth != Depth::Clear
                };
                compatible && next.targets == pass.targets
                    && next.attachments.iter().all(|a| matches!(a.load, wgpu::LoadOp::Load))
            }).count();
            // Keep resource preparation and color/depth clears in source order.
            let start = self.passes.len()-remaining.len();
            let prepared = &bindings.prepared[start..start+count];
            for (pass,groups) in remaining[..count].iter().zip(prepared) {
                if let (Some(stage),Some(groups)) = (&pass.prepare,groups) {
                    let n = instances(pass);
                    if n == 0 { continue; }
                    let plan = &stage.plan;
                    let (items, rows) = match plan.output {
                        PreparedOutput::Fragment(_) => (plan.capacity, 1),
                        _ if n > plan.capacity => continue,
                        PreparedOutput::Vertex(_) => (n, 1),
                        PreparedOutput::Indices => (pass.draw.vertices, n),
                    };
                    // An untracked host must always rebuild. Texture inputs
                    // can also change without an application buffer write.
                    let count = if matches!(plan.output, PreparedOutput::Fragment(_)) { plan.capacity } else { n };
                    if bindings.tracked && groups.reusable
                        && groups.prepared_count.swap(count, Ordering::Relaxed) == count {
                        continue;
                    }
                    if let Some(stream) = &groups.stream {
                        encoder.clear_buffer(&stream.bits, 0, None);
                    }
                    let mut compute = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label:Some(&stage.plan.kernel),timestamp_writes:None,
                    });
                    compute.set_pipeline(&stage.compute);
                    compute.set_bind_group(0,&groups.compute,&[]);
                    compute.dispatch_workgroups(items.div_ceil(plan.workgroup),rows,1);
                    if let (Some(scan), Some(stream)) = (&stage.scan, &groups.stream) {
                        scan.run(&mut compute, stream, items);
                    }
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
            // A backdrop uses strict Less, so equal depths still favor the
            // later opaque draw. Reversed triangles give it the same rule
            // at internal ties, including across quad-bank boundaries.
            let first = usize::from(pass.backdrop);
            for index in (first..count).chain(0..first) {
                let (pass, groups) = (&remaining[index], &prepared[index]);
                let [x, y, width, height] = pass.viewport;
                raster.set_viewport(x as f32, y as f32, width as f32, height as f32, 0.0, 1.0);
                raster.set_scissor_rect(x, y, width, height);
                if let (Some(stage),Some(groups)) = (&pass.prepare,groups) {
                    let n=instances(pass);
                    if n==0 {continue;}
                    if n <= stage.plan.capacity || matches!(stage.plan.output, PreparedOutput::Fragment(_)) {
                        let (pipeline, draw, span) = match (&stage.variant, &stage.plan.variant) {
                            (Some(pipeline), Some(v)) if v.matches(&read) =>
                                (pipeline, &groups.variant, v.span.as_ref().zip(stage.span.as_ref())),
                            _ => (&stage.raster, &groups.draw, None),
                        };
                        raster.set_pipeline(pipeline);
                        if let Some(draw) = draw {
                            raster.set_bind_group(0, draw, &[]);
                            if let Some(stream) = &groups.stream {
                                raster.set_index_buffer(stream.commands.slice(20..), wgpu::IndexFormat::Uint32);
                                raster.draw_indexed_indirect(&stream.commands, 0);
                            } else if pass.banked {
                                draw_quads(&mut raster, self.quads.as_ref().unwrap(), n, pass.backdrop);
                            } else {
                                raster.draw(0..pass.draw.vertices,0..n);
                            }
                        } else {
                            raster.set_bind_group(0, &bindings.groups[pass.bindings], &[]);
                            raster.set_index_buffer(groups.scratch.slice(..), wgpu::IndexFormat::Uint32);
                            let size = pass.draw.vertices;
                            if let Some((choice, alternate)) = span {
                                for (range, selected) in choice.runs(n, &read) {
                                    raster.set_pipeline(if selected {alternate} else {pipeline});
                                    raster.draw_indexed(size*range.start..size*range.end, 0, 0..1);
                                }
                            } else {
                                raster.draw_indexed(0..size * n, 0, 0..1);
                            }
                        }
                        continue;
                    }
                }
                raster.set_pipeline(&pass.pipeline);
                raster.set_bind_group(0, &bindings.groups[pass.bindings], &[]);
                if let Some(slot) = pass.indexed {
                    let rows = indexed[slot];
                    if rows.is_empty() { continue; }
                    raster.set_index_buffer(bindings.indices[slot].slice(..), wgpu::IndexFormat::Uint16);
                    for (indices, base, instances) in indexed_ranges(rows) {
                        raster.draw_indexed(indices, base, instances);
                    }
                } else if pass.banked {
                    draw_quads(&mut raster, self.quads.as_ref().unwrap(), instances(pass), pass.backdrop);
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
        Resource::FloatTexture | Resource::UintTexture => wgpu::BindingType::Texture {
            sample_type: if binding.resource == Resource::UintTexture {
                wgpu::TextureSampleType::Uint
            } else {
                wgpu::TextureSampleType::Float { filterable: false }
            },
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
