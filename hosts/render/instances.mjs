// Optional vertex preparation for compiler-checked render passes. The frame
// owns the allocations. Only a single draw can reuse their contents.
function instanceStageFits(pass, limits, read = pass.prepare?.output?.Vertex) {
  const plan = pass.prepare;
  if (!Number.isInteger(read) || pass.draw.index16 != null ||
      !Number.isInteger(plan.capacity) || plan.capacity <= 0 ||
      !Number.isInteger(plan.stride) || plan.stride <= 0 || plan.stride % 4 ||
      !Number.isInteger(plan.workgroup) || plan.workgroup <= 0 ||
      typeof plan.entry !== 'string' || typeof plan.kernel !== 'string' ||
      !Array.isArray(plan.inputs) || !Array.isArray(plan.draw_inputs)) return false;
  const inputs = new Map(pass.bindings.map(b => [b.slot, b.resource]));
  const visible = plan.visibility != null;
  const slots = [plan.write, read];
  if (visible) slots.push(plan.visibility);
  if (slots.some(s => !Number.isInteger(s) || s < 0 || inputs.has(s)) ||
      new Set(slots).size !== slots.length ||
      !plan.inputs.every(s => inputs.has(s)) || !plan.draw_inputs.every(s => inputs.has(s))) return false;

  const bytes = plan.capacity * plan.stride;
  const size = Math.min(limits.maxBufferSize, limits.maxStorageBufferBindingSize);
  const groups = limits.maxComputeWorkgroupsPerDimension;
  const storage = limits.maxStorageBuffersPerShaderStage;
  const reads = plan.inputs.filter(slot => inputs.get(slot) === 'ReadOnlyStorage').length;
  if (!(Number.isSafeInteger(bytes) && bytes <= size &&
        plan.workgroup <= limits.maxComputeWorkgroupSizeX &&
        plan.workgroup <= limits.maxComputeInvocationsPerWorkgroup &&
        Math.ceil(plan.capacity / plan.workgroup) <= groups &&
        reads + 1 + Number(visible) <= storage && plan.raster_storage <= storage)) return false;
  if (!visible) return true;
  // The scan has 256 lanes and a workgroup array of 256 u32s. Scatter can
  // address every bit in the final word, including its padded suffix.
  return plan.entry.startsWith('banked_') && limits.maxComputeWorkgroupSizeX >= 256 &&
    limits.maxComputeInvocationsPerWorkgroup >= 256 && limits.maxComputeWorkgroupStorageSize >= 1024 &&
    storage >= 3 && Math.ceil(plan.capacity / 128) <= groups &&
    20 + Math.ceil(plan.capacity / 32) * 768 <= size;
}

// Shader modules, buffers and bind groups can report errors asynchronously.
// Pop every optional scope before yielding so parallel passes cannot capture
// one another's errors. No command submission or queue fence is required.
async function instanceSetup(device, build) {
  let scopes = 0, result;
  try {
    if (device.pushErrorScope && device.popErrorScope) {
      for (const kind of ['out-of-memory', 'validation']) {
        device.pushErrorScope(kind);
        scopes++;
      }
    }
    result = build();
  } catch {
    result = null;
  }
  const checks = [result];
  while (scopes > 0) {
    scopes--;
    checks.push(device.popErrorScope());
  }
  const [built, ...errors] = await Promise.allSettled(checks);
  if (built.status === 'rejected' || errors.some(e => e.status === 'rejected' || e.value != null)) return null;
  return built.value;
}

// Start and pop the scopes inside the queued job, never across an await.
// A closed frame can discard deferred work without touching the device.
function compileOptional(device, schedule, build, cancelled) {
  const start = () => cancelled?.() ? null : instanceSetup(device, build);
  return schedule ? schedule(start) : start();
}

// A checked expansion replaces one runtime-sized shader array. It never
// replaces the application's uploads, index stream or packed commands.
// Like the native renderer, each kernel reads the original buffers even
// if another expansion has a replacement for one of its inputs.
function createExpansionStage(device, module, plan, allocations, schedule) {
  const { capacity, stride, workgroup, inputs, kernel, write, source } = plan;
  const limits = device.limits;
  const bytes = capacity * stride;
  const count = Math.ceil(capacity / workgroup);
  if (![capacity, stride, workgroup].every(n => Number.isSafeInteger(n) && n > 0) ||
      !Number.isSafeInteger(bytes) || stride % 4 || !Array.isArray(inputs) ||
      !inputs.some(pair => pair[1] === source) ||
      !(bytes <= limits.maxBufferSize && bytes <= limits.maxStorageBufferBindingSize &&
        workgroup <= limits.maxComputeWorkgroupSizeX && workgroup <= limits.maxComputeInvocationsPerWorkgroup &&
        count <= limits.maxComputeWorkgroupsPerDimension && inputs.length + 1 <= limits.maxStorageBuffersPerShaderStage))
    return null;
  const slots = [write, ...inputs.map(pair => pair[0])];
  if (slots.some(s => !Number.isInteger(s) || s < 0 || s >= limits.maxBindingsPerBindGroup) ||
      new Set(slots).size !== slots.length) return null;

  let closed = false, setup, owner, latest;
  function invalidate() { owner = latest = null; }
  async function build() {
    const pipeline = await compileOptional(device, schedule, () => device.createComputePipelineAsync({
      label: kernel, layout: 'auto', compute: { module, entryPoint: kernel },
    }), () => closed);
    if (!pipeline || closed) return null;
    let buffer;
    const table = await instanceSetup(device, () => {
      buffer = device.createBuffer({ label: kernel, size: bytes, usage: GPUBufferUsage.STORAGE });
      return { pipeline, buffer };
    });
    if (!table || closed) {
      buffer?.destroy();
      return null;
    }
    allocations.push(buffer);
    return table;
  }
  return {
    source,
    close() { closed = true; invalidate(); },
    bind(buffers) {
      if (buffers[source]?.size >= bytes) return null;
      const dependencies = inputs.map(([, key]) => buffers[key]);
      if (dependencies.some(b => !(b?.usage & GPUBufferUsage.STORAGE) ||
          !(b.size > 0 && b.size <= limits.maxStorageBufferBindingSize) || b.size % 4)) return null;
      let pending;
      async function connect() {
        const table = await (setup ??= build());
        if (!table || closed) return null;
        const { pipeline, buffer } = table;
        const entries = inputs.map(([binding], i) => ({ binding, resource: { buffer: dependencies[i] } }));
        entries.push({ binding: write, resource: { buffer } });
        const group = await instanceSetup(device, () =>
          device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries }));
        if (!group || closed) return null;
        return {
          buffer, dependencies,
          prepare(encoder, prepared, commits) {
            if (owner === group || prepared.has(group)) return;
            const expansion = encoder.beginComputePass({ label: kernel });
            expansion.setPipeline(pipeline);
            expansion.setBindGroup(0, group);
            expansion.dispatchWorkgroups(count);
            expansion.end();
            prepared.set(group, true);
            // All binding sets share this allocation. An unsubmitted
            // write or newer input invalidates any older publication.
            owner = null;
            const ticket = latest = {};
            commits.push(() => { owner = latest === ticket ? group : null; });
          },
        };
      }
      return { dependencies, invalidate, load() { return pending ??= connect(); } };
    },
  };
}

// Build only on a nonempty draw. A pass keeps its original group until
// validation completes for all of its replacement bindings. Its prepared
// vertex/fragment path must observe the same replacements as its fallback.
function bindExpandedPass(device, sources, run, makeGroups, watch) {
  let started = false, ready;
  async function install() {
    const tables = new Map();
    for (const [source, stage] of sources) {
      const table = await stage.load();
      if (table) tables.set(source, table);
    }
    if (!tables.size) return;
    const groups = await instanceSetup(device, () => makeGroups(tables));
    if (!groups) return;
    for (const input of groups.prepared?.dependencies ?? []) {
      const table = Array.from(tables.values()).find(t => t.buffer === input);
      for (const buffer of table?.dependencies ?? [input]) watch(buffer, groups.prepared.invalidate);
    }
    run.expandedGroup = groups.group;
    run.prepared = groups.prepared;
    ready = Array.from(tables.values());
  }
  return (encoder, prepared, commits) => {
    if (!started) {
      started = true;
      install().catch(() => {});
    }
    if (ready) for (const table of ready) table.prepare(encoder, prepared, commits);
  };
}

// Fragment preparation writes a complete lookup table from uploaded
// buffers. Its length is independent of the number of raster instances.
// If a checked specialization exists, defer the cost until its predicate
// actually matches. The ordinary fragment remains valid for all other views.
function createFragmentStage(device, module, pass, descriptor, allocations, quadBuffer, schedule) {
  const plan = pass.prepare;
  const read = plan.output.Fragment;
  if (plan.visibility != null || !instanceStageFits(pass, device.limits, read)) return null;
  const slots = new Map(pass.bindings.map(b => [b.slot, b.resource]));
  if (plan.inputs.some(s => !['Uniform', 'ReadOnlyStorage'].includes(slots.get(s)))) return null;
  const choice = plan.variant;
  const drawSlots = choice ? choice.inputs : plan.draw_inputs;
  if (choice && (!Array.isArray(drawSlots) || !drawSlots.every(s => slots.has(s)) ||
      !choice.tests?.length || typeof choice.entry !== 'string')) return null;
  const banked = Boolean(pass.quad_vertex);
  if (banked && (!quadBuffer || typeof drawQuads !== 'function')) return null;

  let closed = false, setup, owner, latest;
  function invalidate() { owner = latest = null; }
  async function build() {
    // Compile serially to bound the number of native shader translations.
    const compute = await compileOptional(device, schedule, () => device.createComputePipelineAsync({
      label: plan.kernel, layout: 'auto', compute: { module, entryPoint: plan.kernel },
    }), () => closed);
    if (!compute || closed) return null;
    const entryPoint = choice?.entry ?? plan.entry;
    const raster = await compileOptional(device, schedule, () => device.createRenderPipelineAsync({
      ...descriptor, label: entryPoint, layout: 'auto', fragment: { ...descriptor.fragment, entryPoint },
    }), () => closed);
    if (!raster || closed) return null;
    let buffer;
    const scratch = await instanceSetup(device, () => {
      buffer = device.createBuffer({
        label: plan.kernel, size: plan.capacity * plan.stride, usage: GPUBufferUsage.STORAGE,
      });
      return { buffer };
    });
    if (!scratch || closed) {
      buffer?.destroy();
      return null;
    }
    allocations.push(buffer);
    return { compute, raster, scratch };
  }

  return {
    cached: true,
    close() { closed = true; invalidate(); },
    bind(resource, words) {
      const entries = list => list.map(binding => ({ binding, resource: resource(binding) }));
      let inputs, draws;
      try {
        inputs = entries(plan.inputs);
        draws = entries(drawSlots);
      } catch { return null; }
      if (inputs.some(e => !e.resource?.buffer) || draws.some(e => !e.resource)) return null;
      const matches = () => !choice || choice.tests.every(t => {
        const data = words?.[t.source];
        return data instanceof Uint32Array && t.word < data.length &&
          ((data[t.word] & t.mask) >>> 0) === t.expected;
      });
      let started = false, groups;
      async function bindTable() {
        const table = await (setup ??= build());
        if (!table || closed) return;
        const { compute, raster, scratch } = table;
        const group = (pipeline, list, binding) => device.createBindGroup({
          layout: pipeline.getBindGroupLayout(0), entries: [...list, { binding, resource: scratch }],
        });
        groups = await instanceSetup(device, () => ({
          compute, raster, write: group(compute, inputs, plan.write), read: group(raster, draws, read),
        }));
      }
      return {
        dependencies: inputs.map(e => e.resource.buffer),
        invalidate,
        prepare(encoder, n, _prepared, commits) {
          if (closed || !n || !matches()) return false;
          if (!started) {
            started = true;
            // The current draw uses its ordinary pipeline. Never await
            // optional compilation, allocation or group validation here.
            bindTable().catch(() => { groups = null; });
          }
          if (!groups) return false;
          if (owner === groups) return true;
          const bake = encoder.beginComputePass({ label: plan.kernel });
          bake.setPipeline(groups.compute);
          bake.setBindGroup(0, groups.write);
          bake.dispatchWorkgroups(Math.ceil(plan.capacity / plan.workgroup));
          bake.end();
          // Different binding sets share one allocation. A subsequently
          // encoded bake, intervening upload or discarded command buffer
          // must never leave a stale table marked reusable.
          owner = null;
          const ticket = latest = {};
          commits.push(() => { owner = latest === ticket ? groups : null; });
          return true;
        },
        draw(raster, n) {
          raster.setPipeline(groups.raster);
          raster.setBindGroup(0, groups.read);
          if (banked) drawQuads(raster, quadBuffer, n, pass.quad_vertex.startsWith('backdrop_'));
          else raster.draw(pass.draw.vertices, n);
        },
      };
    },
  };
}

// Like the native host, share only a buffer-only kernel with an identical
// output array and draw contract. Render entries keep their own layouts
// and may sample different textures when reading the same prepared table.
function instanceTableKey(pass) {
  const { prepare, draw } = pass;
  if (prepare.visibility != null) return null;
  const layout = [];
  for (const slot of prepare.inputs) {
    const { resource, source } = pass.bindings.find(binding => binding.slot === slot);
    if ((resource !== 'Uniform' && resource !== 'ReadOnlyStorage') || typeof source !== 'string') return null;
    layout.push([slot, resource, source]);
  }
  return JSON.stringify([
    prepare.kernel, prepare.workgroup, prepare.capacity, prepare.stride, prepare.write, prepare.output.Vertex,
    layout, draw.vertices, draw.instances, draw.packed_count,
  ]);
}

export async function createInstanceStage(device, module, pass, descriptor, allocations, orderedQuads, quadBuffer,
                                          instanceTables, schedule) {
  if (!instanceStageFits(pass, device.limits)) return null;
  const plan = pass.prepare;
  const banked = plan.entry.startsWith('banked_');
  const visible = plan.visibility != null;
  if (banked && (pass.draw.vertices !== 4 ||
      (!visible && (!quadBuffer || typeof drawQuads !== 'function')))) return null;
  if (visible && !orderedQuads) return null;

  const key = instanceTables ? instanceTableKey(pass) : null;
  const prior = key === null ? null : instanceTables.get(key);
  const shared = prior && prior.device === device && prior.module === module && prior.allocations === allocations
    ? prior : null;
  const prepared = {
    ...descriptor, layout: 'auto',
    vertex: { ...descriptor.vertex, module, entryPoint: plan.entry },
  };
  if (banked) {
    prepared.primitive = { ...descriptor.primitive, topology: 'triangle-list' };
    delete prepared.primitive.stripIndexFormat;
  }
  const kernel = async (shader, entryPoint) => device.createComputePipelineAsync({
    label: entryPoint, layout: 'auto', compute: { module: shader, entryPoint },
  });
  let pipelines;
  if (schedule) {
    const compile = build => compileOptional(device, schedule, build);
    const raster = await compile(() => device.createRenderPipelineAsync(prepared));
    if (!raster) return null;
    const compute = shared?.compute ?? await compile(() => kernel(module, plan.kernel));
    if (!compute) return null;
    const scan = visible && await instanceSetup(device, () =>
      device.createShaderModule({ label: 'Ink ordered quads', code: orderedQuads }));
    if (visible && !scan) return null;
    const integrate = visible && await compile(() => kernel(scan, 'integrate'));
    if (visible && !integrate) return null;
    const scatter = visible && await compile(() => kernel(scan, 'scatter'));
    if (visible && !scatter) return null;
    pipelines = [raster, compute, integrate, scatter];
  } else pipelines = await instanceSetup(device, () => {
    const scan = visible && device.createShaderModule({ label: 'Ink ordered quads', code: orderedQuads });
    return Promise.all([
      device.createRenderPipelineAsync(prepared), shared?.compute ?? kernel(module, plan.kernel),
      visible && kernel(scan, 'integrate'), visible && kernel(scan, 'scatter'),
    ]);
  });
  if (!pipelines) return null;
  const [raster, compute, integrate, scatter] = pipelines;
  const group = (pipeline, entries) => device.createBindGroup({
    layout: pipeline.getBindGroupLayout(0), entries,
  });
  const buffers = [];
  const storage = shared?.storage ?? await instanceSetup(device, () => {
    const buffer = (label, size, usage = 0) => {
      const allocation = device.createBuffer({ label, size, usage: GPUBufferUsage.STORAGE | usage });
      buffers.push(allocation);
      return { buffer: allocation };
    };
    const scratch = buffer(plan.kernel, plan.capacity * plan.stride);
    if (!visible) return { scratch };
    const words = Math.ceil(plan.capacity / 32);
    const bits = buffer('Ink visible bits', words * 4, GPUBufferUsage.COPY_DST);
    const offsets = buffer('Ink visible offsets', words * 4);
    // DrawIndexedIndirect occupies five words, followed by six u32 indices
    // for each potential quad. Both regions stay on the device.
    const commands = buffer('Ink quad indices', 20 + words * 768, GPUBufferUsage.INDEX | GPUBufferUsage.INDIRECT);
    const entries = [bits, offsets, commands].map((resource, binding) => ({ binding, resource }));
    return { scratch, bits, commands, prefix: group(integrate, entries), scatter: group(scatter, entries) };
  });
  if (!storage) {
    for (const allocation of buffers) allocation.destroy();
    return null;
  }
  allocations.push(...buffers);
  if (key !== null && !shared) instanceTables.set(key, { device, module, allocations, compute, storage });
  const unavailable = {
    prepare() { return false; },
    draw() { throw new Error('Unavailable instance stage'); },
  };

  return {
    bind(resource) {
      const entries = slots => slots.map(binding => ({ binding, resource: resource(binding) }));
      let write, read, ranges;
      try {
        const inputs = entries(plan.inputs);
        const outputs = entries(plan.draw_inputs);
        if (inputs.some(e => e.resource == null) || outputs.some(e => e.resource == null)) return unavailable;
        if (key !== null) {
          // Snapshot the buffer ranges actually bound. Source names alone
          // cannot identify a live binding set or a subview.
          ranges = [];
          for (const { resource: { buffer, offset = 0, size } } of inputs) {
            if (buffer == null) return unavailable;
            ranges.push(buffer, offset, size);
          }
        }
        if (visible) inputs.push({ binding: plan.visibility, resource: storage.bits });
        inputs.push({ binding: plan.write, resource: storage.scratch });
        outputs.push({ binding: plan.output.Vertex, resource: storage.scratch });
        // Automatic layouts are pipeline-specific, even for identical slots.
        write = group(compute, inputs);
        read = group(raster, outputs);
      } catch {
        return unavailable;
      }
      return {
        prepare(encoder, n, preparedTables) {
          if (!Number.isInteger(n) || n < 0 || n > plan.capacity) return false;
          if (!n) return true;
          if (ranges) {
            if (!preparedTables) return false;
            const ready = preparedTables.get(storage);
            // All compute work for a render pass is encoded before any of
            // its draws. On mismatch fall back without clobbering the first
            // table, which may still have outstanding readers in this pass.
            if (ready) return ready.encoder === encoder && ready.n === n &&
              ranges.every((value, i) => value === ready.ranges[i]);
          }
          if (visible) encoder.clearBuffer(storage.bits.buffer);
          const dispatch = encoder.beginComputePass({ label: plan.kernel });
          dispatch.setPipeline(compute);
          dispatch.setBindGroup(0, write);
          dispatch.dispatchWorkgroups(Math.ceil(n / plan.workgroup));
          if (visible) {
            dispatch.setPipeline(integrate);
            dispatch.setBindGroup(0, storage.prefix);
            dispatch.dispatchWorkgroups(1);
            dispatch.setPipeline(scatter);
            dispatch.setBindGroup(0, storage.scatter);
            dispatch.dispatchWorkgroups(Math.ceil(n / 128));
          }
          dispatch.end();
          if (ranges) preparedTables.set(storage, { encoder, n, ranges });
          return true;
        },
        draw(passEncoder, n) {
          if (!n) return;
          passEncoder.setPipeline(raster);
          passEncoder.setBindGroup(0, read);
          if (visible) {
            passEncoder.setIndexBuffer(storage.commands.buffer, 'uint32', 20);
            passEncoder.drawIndexedIndirect(storage.commands.buffer, 0);
          } else if (banked) {
            drawQuads(passEncoder, quadBuffer, n, false);
          } else {
            passEncoder.draw(pass.draw.vertices, n);
          }
        },
      };
    },
  };
}
