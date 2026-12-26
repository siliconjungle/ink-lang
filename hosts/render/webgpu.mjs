// Ink render host for WebGPU. The compiler embeds the checked frame and WGSL.
// The packet is an application-owned u32 buffer. The first index is in
// u16 elements and the fifth field is reserved for a zero firstInstance.
export function validateIndexed16(words, indexWords) {
  const count = words?.[0];
  if (!(words instanceof Uint32Array) || !words.length || count > 4096 ||
      words.length < 1 + count * 5 || !Number.isSafeInteger(indexWords) || indexWords < 0) {
    throw new RangeError('Invalid indexed draw packet length');
  }
  let remaining = 67108864;
  for (let i = 1; i <= count * 5; i += 5) {
    const size = words[i], instances = words[i + 1], end = words[i + 2] + size;
    if (!size || size % 3 || !instances || words[i + 3] > 2147418112 || words[i + 4] ||
        end > 2 * indexWords || end > 0xffffffff) {
      throw new RangeError('Invalid indexed triangle draw');
    }
    remaining -= size * instances;
    if (remaining < 0) throw new RangeError('Application draw exceeds vertex budget');
  }
}

// One full u16 bank uses all 65536 vertex IDs. Use a triangle list so
// 65535 is an ordinary index. Winding and flat attributes match strips.
const QUAD_BANK = 16384;

function quadBufferFor(device, passes, allocations) {
  if (!passes.some(p => p.quad_vertex)) return null;
  const backdrops = passes.some(p => p.quad_vertex?.startsWith('backdrop_'));
  const size = QUAD_BANK * (backdrops ? 24 : 12);
  const buffer = device.createBuffer({label: 'Ink quad bank', size,
    usage: GPUBufferUsage.INDEX, mappedAtCreation: true});
  allocations.push(buffer);
  const values = new Uint16Array(buffer.getMappedRange());
  for (let q = 0; q < QUAD_BANK; q++) {
    const v = q * 4, i = q * 6;
    values[i] = v; values[i + 1] = v + 1; values[i + 2] = v + 2;
    values[i + 3] = v + 2; values[i + 4] = v + 1; values[i + 5] = v + 3;
    if (backdrops) {
      const k = values.length - i - 6;
      values[k] = v + 2; values[k + 1] = v + 1; values[k + 2] = v + 3;
      values[k + 3] = v; values[k + 4] = v + 1; values[k + 5] = v + 2;
    }
  }
  buffer.unmap();
  return buffer;
}

function drawQuads(raster, buffer, n, backdrop) {
  if (!n) return;
  raster.setIndexBuffer(buffer, 'uint16');
  if (backdrop) {
    // Reverse triangle submission with strict depth so equal-depth ties
    // still choose the last original fragment. Keep the bank instance ID.
    for (let bank = Math.ceil(n / QUAD_BANK) - 1; bank >= 0; bank--) {
      const used = Math.min(QUAD_BANK, n - bank * QUAD_BANK);
      raster.drawIndexed(used * 6, 1, (2 * QUAD_BANK - used) * 6, 0, bank);
    }
    return;
  }
  const banks = Math.floor(n / QUAD_BANK), tail = n % QUAD_BANK;
  if (banks) raster.drawIndexed(QUAD_BANK * 6, banks, 0, 0, 0);
  if (tail) raster.drawIndexed(tail * 6, 1, 0, 0, banks);
}

// Some drivers retain a private translation of the complete module for
// each pipeline in flight. Large modules also have deferred fragment and
// expansion work that can start together on the first render. One queue
// per frame keeps both immediate and deferred compilations within budget.
function pipelineQueue(source) {
  if (source.length < 512 * 1024) return null;
  let idle = Promise.resolve();
  return build => {
    const job = idle.then(build);
    idle = job.then(() => {}, () => {});
    return job;
  };
}

// Large frames can have dozens of pipelines sharing one shader module. Each
// pending compilation may keep its own native IR. Limit those lifetimes while
// retaining descriptor order, even when compilations finish out of order.
async function buildPipelines(entries, limit, build) {
  const output = new Array(entries.length);
  let next = 0, failure = null;
  async function worker() {
    while (!failure && next < entries.length) {
      const i = next++;
      try {
        output[i] = await build(entries[i]);
      } catch (error) {
        failure ??= { error };
      }
    }
  }
  // Other workers may already be inside an allocation. Settle those before
  // handing control back to the caller responsible for releasing resources.
  await Promise.all(Array.from({ length: Math.min(entries.length, limit) }, worker));
  if (failure) throw failure.error;
  return output;
}

function targetExtent(t, width, height) {
  return t.size
    ? [t.size.width, t.size.height, 'fixed']
    : [width * t.scale, height * (t.height_scale ?? t.scale), 'relative'];
}

function selectRenderFrame(width, height, limit) {
  const selected = [frame, frame.fallback].find(candidate => candidate?.textures.every(texture => {
    const [w, h] = targetExtent(texture, width, height);
    return w <= limit && h <= limit;
  }));
  if (![width, height].every(size => Number.isInteger(size) && size > 0 && size <= limit) ||
      !selected) {
    throw new Error('Render frame textures exceed device limits');
  }
  return selected;
}

// Storage limits apply separately to each shader stage of a pipeline,
// including the original raster path used when a preparation is skipped.
function renderStorageSlots(selected, limit) {
  let peak = 0;
  for (const pass of selected.passes) {
    const storage = pass.bindings.filter(b => b.resource === 'ReadOnlyStorage');
    for (const stage of ['vertex', 'fragment']) {
      const slots = storage.filter(b => b[stage]).length;
      if (slots > limit) {
        throw new Error(`Render pass ${pass.vertex}/${pass.fragment} ${stage} requires ${slots} storage buffers, ` +
          `maxStorageBuffersPerShaderStage is ${limit}`);
      }
      peak = Math.max(peak, slots);
    }
    const plan = pass.prepare;
    if (plan?.output?.Vertex != null || plan?.output?.Fragment != null) {
      const reads = storage.filter(b => plan.inputs.includes(b.slot)).length;
      const visible = plan.visibility != null;
      peak = Math.max(peak, plan.raster_storage, reads + 1 + Number(visible), visible ? 3 : 0);
    }
  }
  for (const expansion of selected.expansions ?? []) peak = Math.max(peak, expansion.inputs.length + 1);
  return peak;
}

// The adapter may advertise more than the device exposes by default.
// Leave the WebGPU texture limit unchanged so sizing and fallback selection
// agree with createRenderFrame. Optional stages can decline a lower limit.
export function renderDeviceOptions(limits, width, height) {
  const selected = selectRenderFrame(width, height, Math.min(limits?.maxTextureDimension2D ?? 8192, 8192));
  const limit = limits?.maxStorageBuffersPerShaderStage ?? 8;
  const slots = Math.min(renderStorageSlots(selected, limit), limit);
  return slots > 8 ? { requiredLimits: { maxStorageBuffersPerShaderStage: slots } } : {};
}

export async function createRenderFrame(device, surfaceFormat, width, height, clearParameters = {}) {
  const selected = selectRenderFrame(width, height, device.limits.maxTextureDimension2D);
  renderStorageSlots(selected, device.limits.maxStorageBuffersPerShaderStage);
  const module = device.createShaderModule({ label: 'Ink render frame', code: shader });
  const formats = new Map([['surface', surfaceFormat]]);
  const extents = new Map([['surface', [width, height, 'relative']]]);
  const textures = new Map();
  const layouts = new Map();
  const allocations = [];
  const fragmentStages = [];
  const expansions = [];
  const packed = new Map();
  const over = { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' };
  const rgba = word => [24, 16, 8, 0].map(shift => (word >>> shift & 255) / 255);
  const close = () => {
    for (const stage of fragmentStages) stage.close();
    for (const stage of expansions) stage.close();
    for (const allocation of allocations) allocation.destroy();
  };
  try {
    for (const descriptor of selected.textures) {
      const { name } = descriptor;
      const size = targetExtent(descriptor, width, height);
      let format;
      switch (descriptor.format) {
        case 'Rgba8Unorm': format = 'rgba8unorm'; break;
        case 'R32Uint': format = 'r32uint'; break;
        case 'Rgba16Float':
        case 'Rgba16FloatOr8Unorm': format = 'rgba16float'; break;
        default: throw new Error('Unknown render target format ' + descriptor.format);
      }
      const texture = device.createTexture({
        label: name, size: size.slice(0, 2), format,
        usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING,
      });
      allocations.push(texture);
      formats.set(name, format);
      extents.set(name, size);
      textures.set(name, texture.createView());
    }
    const depthFormat = 'depth24plus';
    const depthViews = new Map();
    const quadBuffer = quadBufferFor(device, selected.passes, allocations);
    const compile = pipelineQueue(shader);
    const passes = await buildPipelines(selected.passes, compile ? 1 : 2, async pass => {
      const bindingKey = JSON.stringify(pass.bindings);
      if (!layouts.has(bindingKey)) {
        const layout = device.createBindGroupLayout({ entries: pass.bindings.map(layoutEntry) });
        layouts.set(bindingKey, { layout, bindings: pass.bindings });
      }
      const surfaceSlots = [];
      const colorAttachments = pass.attachments.map((attachment, index) => {
        const view = textures.get(attachment.target);
        if (!view) surfaceSlots.push(index);
        const { clear_parameter: parameter } = attachment;
        if (parameter !== null && !Object.hasOwn(clearParameters, parameter)) {
          throw new Error(`Missing render clear value ${parameter}`);
        }
        const clearValue = formats.get(attachment.target) === 'r32uint'
          ? [attachment.rgba, 0, 0, 0]
          : parameter === null ? rgba(attachment.rgba) : clearParameters[parameter];
        return { view, loadOp: attachment.load ? 'load' : 'clear', storeOp: 'store', clearValue };
      });
      const descriptor = { colorAttachments };
      const targets = pass.attachments.map(attachment => attachment.target);
      const target = extents.get(targets[0]);
      const depth = pass.depth ?? 'Disabled';
      if (depth !== 'Disabled') {
        const key = target.join(':');
        if (!depthViews.has(key)) {
          const texture = device.createTexture({
            label: 'Ink frame depth', size: target.slice(0, 2), format: depthFormat,
            usage: GPUTextureUsage.RENDER_ATTACHMENT,
          });
          allocations.push(texture);
          depthViews.set(key, texture.createView());
        }
        descriptor.depthStencilAttachment = {
          view: depthViews.get(key), depthLoadOp: depth === 'Clear' ? 'clear' : 'load',
          depthClearValue: 1, depthStoreOp: 'store',
        };
      }
      const { packed_count: source, vertices } = pass.draw;
      const banked = Boolean(pass.quad_vertex);
      const backdrop = banked && pass.quad_vertex.startsWith('backdrop_');
      const drawKey = source === null || pass.draw.index16 != null || banked ? null : `${source}:${vertices}`;
      if (drawKey !== null && !packed.has(drawKey)) {
        const args = device.createBuffer({ label: source, size: 16,
          usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.INDIRECT });
        allocations.push(args);
        device.queue.writeBuffer(args, 0, new Uint32Array([vertices, 0, 0, 0]));
        packed.set(drawKey, { source, args });
      }
      const pipelineDescriptor = {
        label: pass.fragment,
        layout: device.createPipelineLayout({ bindGroupLayouts: [layouts.get(bindingKey).layout] }),
        vertex: { module, entryPoint: pass.quad_vertex ?? pass.vertex },
        fragment: {
          module, entryPoint: pass.fragment, targets: pass.attachments.map(({ target }) => ({
            format: formats.get(target), ...(pass.blend && { blend: { color: over, alpha: over } }),
          })),
        },
        primitive: { topology: banked || pass.topology === 'Triangles' ? 'triangle-list' : 'triangle-strip' },
        ...(depth !== 'Disabled' && { depthStencil: {
          format: depthFormat, depthCompare: backdrop ? 'less' : 'less-equal', depthWriteEnabled: depth !== 'Test',
        } }),
      };
      const pipeline = await device.createRenderPipelineAsync(pipelineDescriptor);
      const region = pass.viewport;
      const viewport = region
        ? [region.x * width, region.y * height, region.width * width, region.height * height]
        : [0, 0, target[0], target[1]];
      return { pipeline, pipelineDescriptor, bindingKey, surfaceSlots, descriptor, depth, pass,
        drawKey, targets, viewport, banked, backdrop, stage: null, end: 0 };
    });
    // Clearing depth belongs to the first descriptor. Testing and writing it
    // are pipeline state, so later loads can keep these attachments on tile.
    // Preparation and attachment clears still run in declaration order.
    const rasterOrder = passes.map((_, index) => index);
    for (let start = 0; start < passes.length;) {
      const { depth, targets, backdrop } = passes[start];
      let end = start + 1;
      while (end < passes.length && passes[end].depth !== 'Clear' &&
          (passes[end].depth === 'Disabled') === (depth === 'Disabled') &&
          passes[end].targets.length === targets.length &&
          passes[end].pass.attachments.every((a, i) => a.load && a.target === targets[i])) end++;
      // A declared backdrop draws in reverse order with strict depth. Equal
      // depths still favor later writers. Stop before the first blend or
      // read-only depth test, which may need the backdrop's color/depth.
      if (backdrop) {
        let i = start;
        while (i + 1 < end && passes[i + 1].depth === 'Write' && !passes[i + 1].pass.blend) {
          rasterOrder[i] = i + 1;
          i++;
        }
        rasterOrder[i] = start;
      }
      passes[start].end = end;
      start = end;
    }
    // Submit optional pipeline work only once every mandatory pipeline is
    // available. No late allocations can outlive a failed frame construction.
    // An optional stage can itself compile a raster, compute and scan pair.
    const instanceTables = new Map();
    for (const plan of selected.expansions ?? []) {
      const stage = createExpansionStage(device, module, plan, allocations, compile);
      if (stage) expansions.push(stage);
    }
    await buildPipelines(passes, 1, async entry => {
      if (entry.pass.prepare?.output?.Vertex != null) {
        entry.stage = await createInstanceStage(device, module, entry.pass, entry.pipelineDescriptor,
          allocations, orderedQuads, quadBuffer, instanceTables, compile);
      } else if (entry.pass.prepare?.output?.Fragment != null) {
        entry.stage = createFragmentStage(device, module, entry.pass, entry.pipelineDescriptor, allocations, quadBuffer, compile);
        if (entry.stage) fragmentStages.push(entry.stage);
      }
    });
    return {
      // Only hosts that report buffer uploads and successful submissions
      // can reuse a baked table across draws. Standalone callers keep the
      // ordinary raster pipeline without any tracking obligations.
      bind(buffers, words, tracked = false) {
        const buffer = name => {
          if (!Object.hasOwn(buffers, name)) throw new Error(`Missing render buffer ${name}`);
          return buffers[name];
        };
        const copies = Array.from(packed.values(), ({ source, args }) => {
          const input = buffer(source);
          if (!(input.usage & GPUBufferUsage.COPY_SRC) || input.size < 4) {
            throw new Error(`Packed count ${source} needs a four-byte COPY_SRC header`);
          }
          return { input, args };
        });
        // Indexed draws use the same current CPU command words for every
        // subview. The much larger index stream stays resident on the GPU.
        const indexed = new Map();
        for (const { pass } of passes) {
          if (pass.draw.index16 == null) continue;
          const indices = buffer(pass.draw.index16);
          const packet = words?.[pass.draw.packed_count];
          if (!(indices.usage & GPUBufferUsage.INDEX) || indices.size % 4 ||
              !(packet instanceof Uint32Array)) throw new Error('Missing indexed render inputs');
          indexed.set(pass, { indices, packet });
        }
        const resource = binding => isTexture(binding) ? textures.get(binding.source) :
          { buffer: buffer(binding.source) };
        const makeGroup = ({ layout, bindings }, get) => device.createBindGroup({
          layout, entries: bindings.map(binding => ({ binding: binding.slot, resource: get(binding) })),
        });
        const groups = new Map();
        for (const [key, layout] of layouts) groups.set(key, makeGroup(layout, resource));
        const dependents = new Map();
        const watch = (buffer, invalidate) => {
          if (!dependents.has(buffer)) dependents.set(buffer, new Set());
          dependents.get(buffer).add(invalidate);
        };
        const expanded = new Map();
        if (tracked) for (const stage of expansions) {
          const view = stage.bind(buffers);
          if (!view) continue;
          expanded.set(stage.source, view);
          for (const dependency of view.dependencies) watch(dependency, view.invalidate);
        }
        const runs = passes.map(({ pass, stage, banked, bindingKey }) => {
          const active = stage?.cached && !tracked ? null : stage;
          const sources = new Map();
          if (expanded.size) for (const { resource, source } of pass.bindings) {
            if (resource === 'ReadOnlyStorage' && expanded.has(source)) sources.set(source, expanded.get(source));
          }
          if (!banked && !active && !sources.size) return null;
          const key = pass.draw.packed_count;
          const data = key == null ? null : words?.[key];
          if (key != null && (!(data instanceof Uint32Array) || !data.length)) {
            if (!banked) return null;
            throw new Error(`Missing quad count for ${key}`);
          }
          const prepare = get => active?.bind(slot => get(pass.bindings.find(b => b.slot === slot)), words);
          const prepared = prepare(resource);
          for (const dependency of prepared?.dependencies ?? []) watch(dependency, prepared.invalidate);
          const run = { prepared, data, n: 0, active: false };
          if (sources.size) run.expand = bindExpandedPass(device, sources, run, tables => {
            const get = binding => {
              const table = binding.resource === 'ReadOnlyStorage' && tables.get(binding.source);
              return table ? { buffer: table.buffer } : resource(binding);
            };
            return { group: makeGroup(layouts.get(bindingKey), get), prepared: prepare(get) };
          }, watch);
          return run;
        });
        const invalidate = name => {
          const users = dependents.get(buffers[name]);
          if (users) for (const dirty of users) dirty();
        };
        return { copies, indexed, runs, invalidate, groups: passes.map(pass => groups.get(pass.bindingKey)) };
      },
      draw(encoder, target, bindings) {
        const preparedTables = new Map();
        const commits = [];
        for (const { indices, packet } of bindings.indexed.values()) validateIndexed16(packet, indices.size / 4);
        for (let i = 0; i < passes.length; i++) {
          const run = bindings.runs[i];
          if (!run) continue;
          const draw = passes[i].pass.draw;
          run.n = run.data ? run.data[0] : draw.instances;
          if (!Number.isSafeInteger(run.n) || run.n < 0 || run.n * draw.vertices > 67108864) {
            throw new RangeError('Application draw exceeds vertex budget');
          }
        }
        for (const { input, args } of bindings.copies) encoder.copyBufferToBuffer(input, 0, args, 4, 4);
        for (let index = 0; index < passes.length;) {
          const { descriptor, surfaceSlots, end } = passes[index];
          for (let i = index; i < end; i++) {
            const run = bindings.runs[i];
            if (run?.expand && run.n) run.expand(encoder, preparedTables, commits);
            if (run?.prepared) run.active = run.prepared.prepare(encoder, run.n, preparedTables, commits);
          }
          for (const slot of surfaceSlots) descriptor.colorAttachments[slot].view = target;
          const raster = encoder.beginRenderPass(descriptor);
          do {
            const slot = rasterOrder[index];
            const { pipeline, pass, viewport, drawKey, banked, backdrop } = passes[slot];
            const run = bindings.runs[slot];
            if (run?.n === 0) { index++; continue; }
            raster.setViewport(...viewport, 0, 1);
            raster.setScissorRect(...viewport);
            if (run?.active) {
              run.prepared.draw(raster, run.n);
              index++;
              continue;
            }
            raster.setPipeline(pipeline);
            raster.setBindGroup(0, run?.expandedGroup ?? bindings.groups[slot]);
            if (pass.draw.index16 != null) {
              const { indices, packet } = bindings.indexed.get(pass);
              raster.setIndexBuffer(indices, 'uint16');
              for (let i = 1; i <= packet[0] * 5; i += 5) {
                raster.drawIndexed(packet[i], packet[i + 1], packet[i + 2], packet[i + 3], 0);
              }
            } else if (banked) drawQuads(raster, quadBuffer, run.n, backdrop);
            else if (drawKey === null) raster.draw(pass.draw.vertices, pass.draw.instances);
            else raster.drawIndirect(packed.get(drawKey).args, 0);
            index++;
          } while (index < end);
          raster.end();
          for (const slot of surfaceSlots) descriptor.colorAttachments[slot].view = undefined;
        }
        if (commits.length) return () => {
          for (const publish of commits) publish();
          commits.length = 0;
        };
      },
      close,
    };
  } catch (error) {
    close();
    // Browsers may otherwise report only the first entry point that used
    // an invalid module. Request diagnostics only on the failed path.
    if (module.getCompilationInfo) {
      const info = await module.getCompilationInfo().catch(() => null);
      const problem = info?.messages.find(message => message.type === 'error');
      if (problem) {
        throw new Error(`Ink shader ${problem.lineNum}:${problem.linePos}: ${problem.message}`, { cause: error });
      }
    }
    throw error;
  }
}

function isTexture(binding) {
  return binding.resource === 'FloatTexture' || binding.resource === 'UintTexture';
}

function layoutEntry(binding) {
  const visibility = (binding.vertex ? GPUShaderStage.VERTEX : 0) |
    (binding.fragment ? GPUShaderStage.FRAGMENT : 0);
  const slot = { binding: binding.slot, visibility };
  if (isTexture(binding)) {
    return { ...slot, texture: { sampleType: binding.resource === 'UintTexture' ? 'uint' : 'unfilterable-float' } };
  }
  return { ...slot, buffer: { type: binding.resource === 'Uniform' ? 'uniform' : 'read-only-storage' } };
}
