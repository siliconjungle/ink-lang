// Ink render host for WebGPU. The compiler embeds the checked frame and WGSL.
export async function createRenderFrame(device, surfaceFormat, width, height, clearParameters = {}) {
  const limit = device.limits.maxTextureDimension2D;
  const extent = t => t.size
    ? [t.size.width, t.size.height, 'fixed']
    : [width * t.scale, height * (t.height_scale ?? t.scale), 'relative'];
  const selected = [frame, frame.fallback].find(candidate => candidate?.textures.every(texture => {
    const [w, h] = extent(texture);
    return w <= limit && h <= limit;
  }));
  if (![width, height].every(size => Number.isInteger(size) && size > 0 && size <= limit) ||
      !selected) {
    throw new Error('Render frame textures exceed device limits');
  }
  const module = device.createShaderModule({ label: 'Ink render frame', code: shader });
  const formats = new Map([['surface', surfaceFormat]]);
  const extents = new Map([['surface', [width, height, 'relative']]]);
  const textures = new Map();
  const layouts = new Map();
  const allocations = [];
  const packed = new Map();
  const over = { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' };
  const rgba = word => [24, 16, 8, 0].map(shift => (word >>> shift & 255) / 255);
  const close = () => {
    for (const allocation of allocations) allocation.destroy();
  };
  try {
    for (const descriptor of selected.textures) {
      const { name } = descriptor;
      const size = extent(descriptor);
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
    const passes = await Promise.all(selected.passes.map(async pass => {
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
      const drawKey = source === null ? null : `${source}:${vertices}`;
      if (drawKey !== null && !packed.has(drawKey)) {
        const args = device.createBuffer({ label: source, size: 16,
          usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.INDIRECT });
        allocations.push(args);
        device.queue.writeBuffer(args, 0, new Uint32Array([vertices, 0, 0, 0]));
        packed.set(drawKey, { source, args });
      }
      const pipeline = await device.createRenderPipelineAsync({
        label: pass.fragment,
        layout: device.createPipelineLayout({ bindGroupLayouts: [layouts.get(bindingKey).layout] }),
        vertex: { module, entryPoint: pass.vertex },
        fragment: {
          module, entryPoint: pass.fragment, targets: pass.attachments.map(({ target }) => ({
            format: formats.get(target), ...(pass.blend && { blend: { color: over, alpha: over } }),
          })),
        },
        primitive: { topology: pass.topology === 'Triangles' ? 'triangle-list' : 'triangle-strip' },
        ...(depth !== 'Disabled' && { depthStencil: {
          format: depthFormat, depthCompare: 'less-equal', depthWriteEnabled: depth !== 'Test',
        } }),
      });
      const region = pass.viewport;
      const viewport = region
        ? [region.x * width, region.y * height, region.width * width, region.height * height]
        : [0, 0, target[0], target[1]];
      return { pipeline, bindingKey, surfaceSlots, descriptor, depth, pass, drawKey, targets, viewport };
    }));
    return {
      bind(buffers) {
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
        const groups = new Map();
        for (const [key, { layout, bindings }] of layouts) {
          groups.set(key, device.createBindGroup({
            layout, entries: bindings.map(binding => ({ binding: binding.slot,
              resource: isTexture(binding) ? textures.get(binding.source) :
                { buffer: buffer(binding.source) } })),
          }));
        }
        return { copies, groups: passes.map(pass => groups.get(pass.bindingKey)) };
      },
      draw(encoder, target, bindings) {
        for (const { input, args } of bindings.copies) encoder.copyBufferToBuffer(input, 0, args, 4, 4);
        for (let index = 0; index < passes.length;) {
          const { descriptor, surfaceSlots, targets, depth } = passes[index];
          for (const slot of surfaceSlots) descriptor.colorAttachments[slot].view = target;
          const raster = encoder.beginRenderPass(descriptor);
          do {
            const { pipeline, pass, viewport, drawKey } = passes[index];
            raster.setViewport(...viewport, 0, 1);
            raster.setScissorRect(...viewport);
            raster.setPipeline(pipeline);
            raster.setBindGroup(0, bindings.groups[index]);
            if (drawKey === null) raster.draw(pass.draw.vertices, pass.draw.instances);
            else raster.drawIndirect(packed.get(drawKey).args, 0);
            index++;
          } while (index < passes.length && passes[index].depth === depth && depth !== 'Clear' &&
            passes[index].targets.length === targets.length &&
            passes[index].pass.attachments.every((attachment, slot) => attachment.load && attachment.target === targets[slot]));
          raster.end();
          for (const slot of surfaceSlots) descriptor.colorAttachments[slot].view = undefined;
        }
      },
      close,
    };
  } catch (error) {
    close();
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
