// Run with node --max-old-space-size=96 --test tests/render_instances_web.mjs.
// The emitted host supplies GPUBufferUsage and the companion banked draw.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';

const usage = { COPY_SRC: 4, COPY_DST: 8, INDEX: 16, STORAGE: 128, INDIRECT: 256 };
const source = await readFile(new URL('../hosts/render/instances.mjs', import.meta.url), 'utf8');
const host = 'const GPUBufferUsage=' + JSON.stringify(usage) +
  ';\nfunction drawQuads(raster,...args){raster.quads(...args)}\n' + source;
const { createInstanceStage } = await import('data:text/javascript;base64,' + Buffer.from(host).toString('base64'));
const module = { label: 'original' };
const scan = 'shared ordered quad WGSL';
const quadBuffer = { label: 'bank' };

test('pipeline queue caps live compiles, preserves draw order and drains after failure', async () => {
  const web = await readFile(new URL('../hosts/render/webgpu.mjs', import.meta.url), 'utf8');
  const { buildPipelines } = await import('data:text/javascript;base64,' +
    Buffer.from(web + '\nexport { buildPipelines };').toString('base64'));
  let live = 0, peak = 0;
  let release;
  const slot = new Promise(resolve => { release = resolve; });
  const entries = Array.from({length: 61}, (_, i) => i);
  const output = await buildPipelines(entries, 2, async i => {
    peak = Math.max(peak, ++live);
    if (i === 0) await slot;
    if (i === 60) release();
    live--;
    return i;
  });
  assert.equal(peak, 2);
  assert.deepEqual(output, entries);
  const started = [];
  const failure = new Error('shader rejected');
  await assert.rejects(buildPipelines(entries, 2, async i => {
    started.push(i);
    if (i === 0) throw failure;
    live++;
    await new Promise(resolve => setImmediate(resolve));
    live--;
  }), error => error === failure);
  assert.deepEqual(started, [0, 1]);
  assert.equal(live, 0);
});
const descriptor = Object.freeze({
  layout: 'original-layout',
  vertex: Object.freeze({ module, entryPoint: 'screen' }),
  primitive: Object.freeze({ topology: 'triangle-strip', stripIndexFormat: 'uint16', cullMode: 'none' }),
  fragment: { module, entryPoint: 'shade', targets: [{ format: 'rgba8unorm' }] },
  depthStencil: { format: 'depth24plus', depthCompare: 'less-equal' },
});
const plan = {
  kernel: 'prepare_screen', entry: 'prepared_screen', workgroup: 64, capacity: 257,
  stride: 16, write: 8, output: { Vertex: 0 }, raster_storage: 2, inputs: [2, 7], draw_inputs: [4, 7],
};
const bank = { ...plan, entry: 'banked_prepared_screen' };
const ordered = { ...bank, output: { Vertex: 9 }, visibility: 0 };
const pass = {
  draw: { vertices: 4, packed_count: 'rows' }, topology: 'TriangleStrip',
  bindings: [
    { slot: 2, resource: 'Uniform', source: 'camera' },
    { slot: 4, resource: 'FloatTexture', source: 'light' },
    { slot: 7, resource: 'ReadOnlyStorage', source: 'rows' },
  ],
};
const resources = { 2: { buffer: 'camera' }, 4: { view: 'image' }, 7: { buffer: 'rows', offset: 32 } };
const resource = slot => resources[slot];

function fixture(limits = {}) {
  const buffers = [], pipelines = [], groups = [], modules = [], scopes = [], allocations = [];
  function pipeline(desc) {
    const entry = (desc.vertex ?? desc.compute).entryPoint;
    const layout = { entry };
    const result = { entry, desc, getBindGroupLayout(slot) { assert.equal(slot, 0); return layout; } };
    pipelines.push(result);
    return result;
  }
  const device = {
    limits: {
      maxBufferSize: 1024 * 1024, maxStorageBufferBindingSize: 1024 * 1024,
      maxComputeWorkgroupSizeX: 256, maxComputeInvocationsPerWorkgroup: 256,
      maxComputeWorkgroupStorageSize: 1024, maxComputeWorkgroupsPerDimension: 65535,
      maxStorageBuffersPerShaderStage: 8, ...limits,
    },
    createShaderModule(d) { modules.push(d); return d; },
    async createRenderPipelineAsync(d) { return pipeline(d); },
    async createComputePipelineAsync(d) { return pipeline(d); },
    createBuffer(d) {
      const buffer = { ...d, destroys: 0, destroy() { this.destroys++; } };
      buffers.push(buffer);
      return buffer;
    },
    createBindGroup(d) { groups.push(d); return d; },
    pushErrorScope(kind) { scopes.push(kind); },
    async popErrorScope() { assert.ok(scopes.pop()); return null; },
  };
  const make = (prepare, extra = {}, code = scan, quads = quadBuffer, tables) =>
    createInstanceStage(device, module, { ...pass, prepare, ...extra }, descriptor, allocations, code, quads, tables);
  return { device, buffers, allocations, scopes, pipelines, groups, modules, make };
}

function recorder() {
  const calls = [], bound = [];
  const common = {
    setPipeline(p) { calls.push(['pipeline', p.entry]); },
    setBindGroup(slot, group) { bound.push(group); calls.push(['group', slot, group.layout.entry]); },
  };
  const encoder = {
    clearBuffer(buffer) { calls.push(['clear', buffer]); },
    beginComputePass({ label }) {
      calls.push(['begin', label]);
      return {
        ...common,
        dispatchWorkgroups(n) { calls.push(['dispatch', n]); },
        end() { calls.push(['end']); },
      };
    },
  };
  const raster = { ...common };
  for (const name of ['draw', 'quads', 'setIndexBuffer', 'drawIndexedIndirect']) {
    raster[name] = (...args) => calls.push([name, ...args]);
  }
  return { calls, encoder, raster, bound };
}

test('ordinary preparation binds only declared slots and leaves the fallback descriptor intact', async () => {
  const f = fixture({ maxStorageBuffersPerShaderStage: 2 });
  const stage = await f.make(plan);
  assert.equal(f.buffers.length, 1);
  assert.deepEqual(f.allocations, f.buffers);
  assert.equal(f.buffers[0].size, 257 * 16);
  assert.equal(f.buffers[0].usage, usage.STORAGE);
  assert.deepEqual(f.modules, []);
  const vertex = f.pipelines.find(p => p.entry === plan.entry).desc;
  assert.equal(vertex.layout, 'auto');
  assert.equal(vertex.fragment, descriptor.fragment);
  assert.equal(vertex.depthStencil, descriptor.depthStencil);
  assert.equal(vertex.primitive, descriptor.primitive);
  assert.equal(descriptor.vertex.entryPoint, 'screen');
  const bound = stage.bind(resource);
  const [write, read] = f.groups;
  assert.deepEqual(write.entries, [
    { binding: 2, resource: resource(2) }, { binding: 7, resource: resource(7) },
    { binding: 8, resource: { buffer: f.buffers[0] } },
  ]);
  assert.deepEqual(read.entries, [
    { binding: 4, resource: resource(4) }, { binding: 7, resource: resource(7) },
    { binding: 0, resource: { buffer: f.buffers[0] } },
  ]);
  const { encoder, raster, calls } = recorder();
  for (const count of [undefined, NaN, -1, 1.5, 258]) assert.equal(bound.prepare(encoder, count), false);
  assert.equal(bound.prepare(encoder, 0), true);
  bound.draw(raster, 0);
  assert.deepEqual(calls, []);
  assert.equal(bound.prepare(encoder, 257), true);
  bound.draw(raster, 257);
  assert.deepEqual(calls, [
    ['begin', plan.kernel], ['pipeline', plan.kernel], ['group', 0, plan.kernel], ['dispatch', 5], ['end'],
    ['pipeline', plan.entry], ['group', 0, plan.entry], ['draw', 4, 257],
  ]);
});

test('prepared banks use the existing shared quad index buffer and retain strip winding', async () => {
  const f = fixture();
  assert.equal(await f.make(bank, {}, scan, null), null);
  const stage = await f.make({ ...bank, capacity: 16385 });
  const primitive = f.pipelines.find(p => p.entry === bank.entry).desc.primitive;
  assert.deepEqual(primitive, { topology: 'triangle-list', cullMode: 'none' });
  assert.equal(descriptor.primitive.topology, 'triangle-strip');
  const bound = stage.bind(resource);
  const { encoder, raster, calls } = recorder();
  assert.equal(bound.prepare(encoder, 16385), true);
  bound.draw(raster, 16385);
  assert.deepEqual(calls.at(-1), ['quads', quadBuffer, 16385, false]);
});

test('ordered views clear the entire mask before each smaller dispatch and reuse only scratch', async () => {
  const f = fixture();
  const stage = await f.make(ordered, {}, scan, null);
  const [scratch, bits, offsets, commands] = f.buffers;
  assert.deepEqual(f.allocations, f.buffers);
  assert.deepEqual(f.buffers.map(b => [b.size, b.usage]), [
    [4112, usage.STORAGE], [36, usage.STORAGE | usage.COPY_DST], [36, usage.STORAGE],
    [20 + 9 * 768, usage.STORAGE | usage.INDEX | usage.INDIRECT],
  ]);
  assert.equal(f.modules.length, 1);
  assert.equal(f.modules[0].code, scan);
  for (const p of f.pipelines) {
    assert.equal(p.desc.layout, 'auto');
    if (p.desc.compute) assert.equal(p.desc.compute.module, p.entry === plan.kernel ? module : f.modules[0]);
  }
  const before = stage.bind(resource);
  const right = { buffer: 'right' };
  const after = stage.bind(slot => slot === 7 ? right : resource(slot));
  assert.equal(f.buffers.length, 4);
  assert.deepEqual(f.groups.map(g => g.layout.entry),
    ['integrate', 'scatter', plan.kernel, ordered.entry, plan.kernel, ordered.entry]);
  for (const group of f.groups.slice(0, 2)) {
    assert.deepEqual(group.entries, [bits, offsets, commands].map((buffer, binding) => ({ binding, resource: { buffer } })));
  }
  assert.notEqual(f.groups[0].layout, f.groups[1].layout);
  assert.equal(f.groups[2].entries.find(e => e.binding === 0).resource.buffer, bits);
  assert.equal(f.groups[3].entries.find(e => e.binding === 9).resource.buffer, scratch);
  assert.equal(f.groups[2].entries.find(e => e.binding === 7).resource, resource(7));
  assert.equal(f.groups[4].entries.find(e => e.binding === 7).resource, right);
  for (const [bound, n, groups, scatter] of [[before, 257, 5, 3], [after, 1, 1, 1]]) {
    const { calls, encoder, raster } = recorder();
    assert.equal(bound.prepare(encoder, n), true);
    bound.draw(raster, n);
    assert.deepEqual(calls, [
      ['clear', bits], ['begin', plan.kernel], ['pipeline', plan.kernel], ['group', 0, plan.kernel], ['dispatch', groups],
      ['pipeline', 'integrate'], ['group', 0, 'integrate'], ['dispatch', 1],
      ['pipeline', 'scatter'], ['group', 0, 'scatter'], ['dispatch', scatter], ['end'],
      ['pipeline', ordered.entry], ['group', 0, ordered.entry],
      ['setIndexBuffer', commands, 'uint32', 20], ['drawIndexedIndirect', commands, 0],
    ]);
  }
});

test('unsupported plans and device limits leave the regular draw intact without allocations', async () => {
  for (const [candidate, limits = {}, extra = {}, code = scan] of [
    [undefined], [{ ...plan, output: 'Indices' }], [{ ...plan, output: { Fragment: 9 } }],
    [plan, {}, { draw: { index16: 'mesh', vertices: 0 } }], [ordered, {}, {}, ''],
    [{ ...ordered, visibility: 8 }], [{ ...plan, inputs: [44] }],
    [plan, { maxBufferSize: 4111 }], [plan, { maxStorageBufferBindingSize: 4111 }],
    [plan, { maxComputeWorkgroupSizeX: 63 }], [plan, { maxComputeInvocationsPerWorkgroup: 63 }],
    [plan, { maxComputeWorkgroupsPerDimension: 4 }], [plan, { maxStorageBuffersPerShaderStage: 1 }],
    [{ ...plan, raster_storage: 9 }], [ordered, { maxComputeWorkgroupStorageSize: 1023 }],
    [ordered, { maxComputeWorkgroupSizeX: 255 }], [ordered, { maxComputeInvocationsPerWorkgroup: 255 }],
    [ordered, { maxStorageBuffersPerShaderStage: 2 }], [ordered, { maxBufferSize: 6931 }],
    [ordered, { maxStorageBufferBindingSize: 6931 }],
    [{ ...ordered, workgroup: 256 }, { maxComputeWorkgroupsPerDimension: 2 }],
  ]) {
    const f = fixture(limits);
    assert.equal(await f.make(candidate, extra, code), null);
    assert.deepEqual(f.pipelines, []);
    assert.deepEqual(f.allocations, []);
  }
});

test('parallel pipeline setup pops its scopes before yielding and isolates shader validation errors', async () => {
  const f = fixture();
  let rejectScan = true;
  f.device.popErrorScope = async () => {
    const kind = f.scopes.pop();
    if (kind === 'validation' && rejectScan) {
      rejectScan = false;
      return { message: 'optional scan shader rejected' };
    }
    return null;
  };
  const scanSetup = f.make(ordered);
  assert.deepEqual(f.scopes, []);
  const ordinary = f.make(plan);
  assert.deepEqual(f.scopes, []);
  assert.equal(await scanSetup, null);
  assert.ok(await ordinary);
  assert.equal(f.buffers.length, 1);
  assert.deepEqual(f.allocations, f.buffers);
});

test('pipeline, allocation and bind failures keep the original path and destroy private resources once', async () => {
  for (const fault of ['compute', 'raster', 'allocation', 'validation', 'group']) {
    const f = fixture();
    const fail = () => { throw new Error('optional ' + fault); };
    if (fault === 'compute') f.device.createComputePipelineAsync = fail;
    if (fault === 'raster') f.device.createRenderPipelineAsync = fail;
    if (fault === 'group') f.device.createBindGroup = fail;
    if (fault === 'allocation') {
      const create = f.device.createBuffer;
      f.device.createBuffer = d => f.buffers.length === 2 ? fail() : create(d);
    }
    if (fault === 'validation') {
      f.device.popErrorScope = async () => f.scopes.pop() === 'validation' && f.buffers.length ? {} : null;
    }
    assert.equal(await f.make(ordered), null, fault);
    assert.deepEqual(f.scopes, []);
    assert.deepEqual(f.allocations, []);
    if (fault === 'validation') assert.equal(f.buffers.length, 4);
    assert.ok(f.buffers.every(b => b.destroys === 1));
  }
  const f = fixture();
  const stage = await f.make(plan);
  const { encoder, calls } = recorder();
  assert.equal(stage.bind(() => null).prepare(encoder, 2), false);
  f.device.createBindGroup = () => { throw new Error('not supported'); };
  assert.equal(stage.bind(resource).prepare(encoder, 2), false);
  assert.deepEqual(calls, []);
  assert.deepEqual(f.allocations, f.buffers);
});

async function renderHost(frame, shaderLength = 0) {
  const web = await readFile(new URL('../hosts/render/webgpu.mjs', import.meta.url), 'utf8');
  const head = 'const frame=' + JSON.stringify(frame) + ',shader="".padEnd(' + shaderLength + '),orderedQuads=' + JSON.stringify(scan) +
    ',GPUShaderStage={VERTEX:1,FRAGMENT:2},GPUTextureUsage={RENDER_ATTACHMENT:16,TEXTURE_BINDING:4},' +
    'GPUBufferUsage=' + JSON.stringify(usage) + ';\n';
  return import('data:text/javascript;base64,' +
    Buffer.from(head + source + '\n' + web).toString('base64'));
}

async function renderFixture(frame, limits = {}, options = {}) {
  const { createRenderFrame } = await renderHost(frame, options.shaderLength);
  const f = fixture({ maxTextureDimension2D: 1024, ...limits });
  options.wrap?.(f.device);
  const allocate = f.device.createBuffer;
  f.device.createBuffer = d => Object.assign(allocate(d), {
    getMappedRange() { return new ArrayBuffer(d.size); }, unmap() {},
  });
  f.device.createBindGroupLayout = () => ({ entry: 'ordinary' });
  f.device.createPipelineLayout = d => d;
  f.device.queue = { writeBuffer() {} };
  f.device.createTexture = d => ({ createView: () => ({ texture: d.label }), destroy() {} });
  const renderer = await createRenderFrame(f.device, 'rgba8unorm', 960, 540);
  return { ...f, renderer };
}

function recordFrame() {
  const result = recorder();
  const { calls, encoder, raster } = result;
  encoder.copyBufferToBuffer = (...args) => calls.push(['copy', ...args]);
  encoder.beginRenderPass = () => {
    calls.push(['render']);
    return { ...raster, setViewport() {}, setScissorRect() {}, end() {},
      drawIndirect(...args) { calls.push(['drawIndirect', ...args]); },
      drawIndexed(...args) { calls.push(['drawIndexed', ...args]); } };
  };
  return result;
}

test('depth loads share raster attachments and only opaque writers precede a backdrop', async () => {
  const target = { target: 'surface', rgba: 0, clear_parameter: null };
  function layer(vertex, depth, load = true, blend = false) {
    return { vertex, fragment: 'paint', topology: 'Triangles', depth, blend,
      bindings: [{ slot: 0, source: vertex, resource: 'Uniform', vertex: true }],
      attachments: [{ ...target, load }], draw: { vertices: 3, instances: 1, packed_count: null } };
  }
  const passes = [
    { ...layer('floor', 'Clear', false), topology: 'TriangleStrip', quad_vertex: 'backdrop_floor',
      draw: { vertices: 4, instances: 3, packed_count: null } },
    layer('wall', 'Write'), layer('tree', 'Write'), layer('glass', 'Write', true, true),
    layer('posts', 'Write'), layer('grass', 'Test'), layer('fence', 'Write'),
    layer('indoor', 'Clear'), layer('roof', 'Test'), layer('fade', 'Test', false),
    layer('ui', 'Disabled'),
  ];
  const f = await renderFixture({ textures: [], passes });
  const bindings = f.renderer.bind(Object.fromEntries(passes.map(p => [p.vertex, { id: p.vertex }])));
  const { calls, encoder } = recordFrame();
  const order = [], loads = [], begin = encoder.beginRenderPass;
  encoder.beginRenderPass = desc => {
    loads.push([desc.colorAttachments[0].loadOp, desc.depthStencilAttachment?.depthLoadOp]);
    const draw = begin(desc);
    draw.setBindGroup = (_, group) => order.push(group.entries[0].resource.buffer.id);
    return draw;
  };
  f.renderer.draw(encoder, {}, bindings);
  assert.deepEqual(order, ['wall', 'tree', 'floor', 'glass', 'posts', 'grass', 'fence', 'indoor', 'roof', 'fade', 'ui']);
  assert.deepEqual(loads, [['clear', 'clear'], ['load', 'clear'], ['clear', 'load'], ['load', undefined]]);
  assert.deepEqual(calls.filter(c => c[0] === 'pipeline').map(c => c[1]),
    order.map(name => name === 'floor' ? 'backdrop_floor' : name));
  assert.equal(calls.filter(c => c[0] === 'drawIndexed').length, 1);
  f.renderer.close();
});

test('the emitted frame prepares before a shared render pass and falls back as the live count changes', async () => {
  const target = { target: 'surface', rgba: 255, clear_parameter: null };
  const frame = { textures: [], passes: [
    { vertex: 'base', fragment: 'paint', bindings: [], topology: 'Triangles',
      attachments: [{ ...target, load: false }], draw: { vertices: 3, instances: 1, packed_count: null } },
    { ...pass, vertex: 'screen', fragment: 'paint', quad_vertex: 'banked_screen', prepare: ordered,
      attachments: [{ ...target, load: true }],
      bindings: [
        { slot: 2, resource: 'Uniform', source: 'camera', vertex: true },
        { slot: 4, resource: 'Uniform', source: 'light', fragment: true },
        { slot: 7, resource: 'ReadOnlyStorage', source: 'rows', vertex: true },
      ] },
  ] };
  const f = await renderFixture(frame);
  const { renderer } = f;
  const rows = Uint32Array.of(257);
  const bindings = renderer.bind({ rows: {}, camera: {}, light: {} }, { rows });
  for (const n of [257, 0, 258]) {
    rows[0] = n;
    const { calls, encoder } = recordFrame();
    renderer.draw(encoder, {}, bindings);
    const ops = calls.map(c => c[0]);
    assert.equal(ops.filter(op => op === 'render').length, 1);
    assert.deepEqual(calls.filter(c => c[0] === 'draw'), [['draw', 3, 1]]);
    if (n === 257) {
      assert.ok(ops.indexOf('end') >= 0 && ops.indexOf('end') < ops.indexOf('render'));
      assert.ok(ops.indexOf('drawIndexedIndirect') > ops.indexOf('draw'));
    } else {
      assert.ok(!ops.includes('begin') && !ops.includes('drawIndexedIndirect'));
      assert.deepEqual(calls.filter(c => c[0] === 'drawIndexed'), n ? [['drawIndexed', 6 * n, 1, 0, 0, 0]] : []);
    }
  }
  renderer.close();
  assert.ok(f.buffers.every(buffer => buffer.destroys === 1));
});

test('two light maps and a material share one preparation per draw, including A-B-A subviews', async () => {
  const textures = ['near', 'far'].map(name => ({ name, format: 'R32Uint', scale: 1 }));
  const passes = ['near', 'far', 'surface'].map((target, i) => ({
    vertex: i === 2 ? 'shell' : 'caster', fragment: ['first', 'second', 'shading'][i],
    topology: 'Triangles', draw: { vertices: 3, instances: 0, packed_count: 'rows' },
    attachments: [{ target, rgba: 0, clear_parameter: null, load: false }],
    bindings: [
      { slot: 2, resource: 'Uniform', source: 'camera', vertex: true },
      { slot: 7, resource: 'ReadOnlyStorage', source: 'rows', vertex: true },
      ...(i ? [{ slot: 4, resource: 'UintTexture', source: textures[i - 1].name, fragment: true }] : []),
    ],
    prepare: { ...plan, kernel: 'prepare_body', entry: i === 2 ? 'posed' : 'shadow',
      draw_inputs: i ? [4, 7] : [7] },
  }));
  const { renderer, pipelines, buffers } = await renderFixture({ textures, passes });
  const scratch = buffers.filter(b => b.label === 'prepare_body');
  assert.equal(scratch.length, 1);
  assert.equal(pipelines.filter(p => p.entry === 'prepare_body').length, 1);
  const rows = Uint32Array.of(65);
  const views = ['A', 'B'].map(name => renderer.bind({
    rows: { size: 16, usage: usage.STORAGE | usage.COPY_SRC }, camera: { name },
  }, { rows }));
  const { encoder, calls, bound } = recordFrame();
  for (const [id, n] of [[0, 65], [1, 65], [0, 65], [0, 1], [0, 258], [0, 0], [0, 65]]) {
    calls.length = bound.length = 0;
    rows[0] = n;
    renderer.draw(encoder, {}, views[id]);
    assert.equal(calls.filter(c => c[0] === 'render').length, 3);
    if (n === 0 || n > plan.capacity) {
      assert.ok(!calls.some(c => c[0] === 'begin' || c[0] === 'draw'));
      assert.equal(calls.filter(c => c[0] === 'drawIndirect').length, n ? 3 : 0);
      continue;
    }
    assert.deepEqual(calls.filter(c => c[0] === 'dispatch'), [['dispatch', Math.ceil(n / 64)]]);
    assert.deepEqual(calls.filter(c => c[0] === 'pipeline').map(c => c[1]),
      ['prepare_body', 'shadow', 'shadow', 'posed']);
    assert.deepEqual(calls.filter(c => c[0] === 'draw'), Array(3).fill(['draw', 3, n]));
    const at = (i, slot) => bound[i].entries.find(e => e.binding === slot).resource;
    assert.equal(at(0, 2).buffer.name, id ? 'B' : 'A');
    assert.equal(at(0, 8).buffer, scratch[0]);
    for (const i of [1, 2, 3]) assert.equal(at(i, 0).buffer, scratch[0]);
    assert.notEqual(bound[1].layout, bound[2].layout);
    assert.equal(at(2, 4).texture, 'near');
    assert.equal(at(3, 4).texture, 'far');
  }
  renderer.close();
  assert.ok(buffers.every(buffer => buffer.destroys === 1));
});

test('same-pass count and bound range disagreements fall back without overwriting earlier readers', async () => {
  const f = fixture();
  const tables = new Map();
  const first = await f.make(plan, {}, scan, quadBuffer, tables);
  const second = await f.make({ ...plan, entry: 'second' }, {}, scan, quadBuffer, tables);
  const buffer = { size: 4096 };
  const input = { buffer, offset: 256, size: 1024 };
  const bind = (stage, row) => stage.bind(slot => slot === 7 ? row : resource(slot));
  const left = bind(first, input);
  const right = bind(second, { ...input });
  const { encoder, raster, calls } = recorder();
  const draw = new Map();
  assert.equal(left.prepare(encoder, 5), false);
  assert.equal(left.prepare(encoder, 0, draw), true);
  assert.equal(left.prepare(encoder, 5, draw), true);
  assert.equal(right.prepare(encoder, 6, draw), false);
  for (const change of [{ buffer: { ...buffer } }, { offset: 512 }, { size: 2048 }]) {
    assert.equal(bind(second, { ...input, ...change }).prepare(encoder, 5, draw), false);
  }
  assert.equal(bind(second, { view: 'unexpected texture' }).prepare(encoder, 5, draw), false);
  assert.equal(right.prepare(encoder, 5, draw), true);
  left.draw(raster, 5);
  right.draw(raster, 5);
  assert.equal(calls.filter(c => c[0] === 'dispatch').length, 1);
  assert.equal(calls.filter(c => c[0] === 'draw').length, 2);
  assert.equal(right.prepare(encoder, 6, new Map()), true);
  assert.equal(calls.filter(c => c[0] === 'dispatch').length, 2);
});

test('different compute contracts and counts keep private scratch, as do scans and texture inputs', async () => {
  const f = fixture();
  const tables = new Map();
  const make = (p, extra = {}) => f.make(p, extra, scan, quadBuffer, tables);
  const first = await make(plan);
  const stages = [first];
  for (const edit of [
    { kernel: 'other' }, { write: 11 }, { output: { Vertex: 12 } }, { workgroup: 128 },
    { capacity: 258 }, { stride: 32 }, { inputs: [7] }, { inputs: [2, 4] }, { inputs: [2, 4] },
  ]) stages.push(await make({ ...plan, ...edit }));
  for (const edit of [{ source: 'other' }, { resource: 'ReadOnlyStorage' }]) {
    stages.push(await make(plan, { bindings: pass.bindings.map(b => b.slot === 2 ? { ...b, ...edit } : b) }));
  }
  stages.push(await make(plan, { draw: { ...pass.draw, packed_count: 'other' } }));
  stages.push(await make(ordered), await make(ordered));
  const { calls, encoder } = recorder();
  const draw = new Map();
  for (const stage of stages) assert.equal(stage.bind(resource).prepare(encoder, 64, draw), true);
  assert.equal(calls.filter(c => c[0] === 'begin').length, stages.length);
  assert.equal(calls.filter(c => c[0] === 'clear').length, 2);
  assert.equal(f.buffers.length, stages.length + 6);
  assert.deepEqual(f.buffers, f.allocations);
});

test('optional setup and raster validation failures never publish or destroy a shared table', async () => {
  const f = fixture();
  const tables = new Map();
  const make = () => f.make(plan, {}, scan, quadBuffer, tables);
  const pop = f.device.popErrorScope;
  f.device.popErrorScope = async () => f.scopes.pop() === 'validation' && f.buffers.length ? {} : null;
  assert.equal(await make(), null);
  assert.equal(f.buffers[0].destroys, 1);
  assert.equal(tables.size, 0);
  f.device.popErrorScope = pop;
  const first = await make();
  assert.equal(tables.size, 1);
  const create = f.device.createRenderPipelineAsync;
  f.device.createRenderPipelineAsync = async () => { throw new Error('optional shader'); };
  assert.equal(await make(), null);
  f.device.createRenderPipelineAsync = create;
  const last = await make();
  assert.equal(f.buffers.length, 2);
  assert.equal(f.allocations.length, 1);
  assert.equal(f.allocations[0].destroys, 0);
  const { calls, encoder } = recorder();
  const draw = new Map();
  assert.equal(first.bind(resource).prepare(encoder, 12, draw), true);
  assert.equal(last.bind(resource).prepare(encoder, 12, draw), true);
  assert.equal(calls.filter(c => c[0] === 'dispatch').length, 1);
});

const settle = () => new Promise(resolve => setImmediate(resolve));
function bakePass(name, variant = false) {
  return {
    vertex: 'land', fragment: name, topology: 'Triangles',
    draw: { vertices: 3, instances: 0, packed_count: 'rows' },
    attachments: [{ target: 'surface', rgba: 0, clear_parameter: null, load: true }],
    bindings: [
      { slot: 2, source: 'camera', resource: 'Uniform', vertex: true, fragment: true },
      { slot: 7, source: name, resource: 'ReadOnlyStorage', fragment: true },
    ],
    prepare: {
      ...plan, kernel: 'bake_' + name, entry: 'cached_' + name, output: { Fragment: 9 },
      inputs: [7], draw_inputs: [2, 7],
      ...(variant && { variant: { entry: 'fast_' + name, inputs: [2], tests: [
        { source: 'camera', word: 0, mask: 0xffffffff, expected: 0x3f800000 },
        { source: 'camera', word: 1, mask: 0x80000000, expected: 0x80000000 },
      ] } }),
    },
  };
}

function bakeView(renderer, tracked = true) {
  const soil = {};
  const buffers = { camera: {}, soil, duplicate: soil, stone: {}, rows: { size: 4, usage: usage.COPY_SRC } };
  const words = { rows: Uint32Array.of(713), camera: Uint32Array.of(0x3f800000, 0x80000007) };
  const bindings = renderer.bind(buffers, words, tracked);
  function encode(submit = true) {
    const frame = recordFrame();
    const commit = renderer.draw(frame.encoder, {}, bindings);
    if (submit) commit?.();
    const ops = op => frame.calls.filter(c => c[0] === op);
    return { ...frame, commit, bakes: ops('begin').map(c => c[1]), ordinary: ops('drawIndirect').length,
      draws: ops('draw'), dispatches: ops('dispatch') };
  }
  return { buffers, words, encode, invalidate: bindings.invalidate };
}

test('fragment table starts on first eligible tracked use and is sized by capacity, not draw count', async () => {
  const f = await renderFixture({ textures: [], passes: [bakePass('soil', true)] });
  const scratch = () => f.buffers.filter(b => b.label === 'bake_soil');
  const untracked = bakeView(f.renderer, false);
  assert.equal(untracked.encode().ordinary, 1);
  const { words, encode, invalidate } = bakeView(f.renderer);
  words.camera[1] = 7;
  assert.equal(encode().ordinary, 1);
  words.camera[1] = 0x80000007;
  words.rows[0] = 0;
  assert.equal(encode().draws.length, 0);
  await settle();
  assert.equal(f.pipelines.length, 1);
  assert.equal(scratch().length, 0);

  words.rows[0] = 713;
  assert.equal(encode().ordinary, 1);
  await settle();
  assert.equal(scratch().length, 1);
  assert.equal(scratch()[0].size, plan.capacity * plan.stride);
  const cold = encode();
  assert.deepEqual(cold.bakes, ['bake_soil']);
  assert.deepEqual(cold.dispatches, [['dispatch', 5]]);
  assert.deepEqual(cold.draws, [['draw', 3, 713]]);
  assert.ok(cold.calls.findIndex(c => c[0] === 'end') < cold.calls.findIndex(c => c[0] === 'render'));
  const [write, read] = cold.bound;
  assert.deepEqual(write.entries.map(e => e.binding), [7, 8]);
  assert.deepEqual(read.entries.map(e => e.binding), [2, 9]);
  assert.equal(write.entries[1].resource.buffer, scratch()[0]);
  assert.equal(read.entries[1].resource.buffer, scratch()[0]);
  const prepared = f.pipelines.find(p => p.desc.fragment?.entryPoint === 'fast_soil');
  assert.equal(prepared.entry, 'land');
  assert.equal(prepared.desc.layout, 'auto');

  words.rows[0] = 2;
  invalidate('rows');
  assert.deepEqual(encode().dispatches, []);
  words.camera[0] = 0;
  invalidate('camera');
  assert.equal(encode().ordinary, 1);
  words.camera[0] = 0x3f800000;
  invalidate('camera');
  const warm = encode();
  assert.deepEqual(warm.dispatches, []);
  assert.deepEqual(warm.draws, [['draw', 3, 2]]);
  invalidate('duplicate');
  words.rows[0] = 0;
  assert.deepEqual(encode().dispatches, []);
  words.rows[0] = 1;
  assert.deepEqual(encode().bakes, ['bake_soil']);
  f.renderer.close();
  assert.ok(f.buffers.every(b => b.destroys === 1));
});

test('large shaders share one compiler slot across ordinary and deferred pipelines', async () => {
  for (const shaderLength of [512 * 1024 - 1, 512 * 1024]) {
    let active = 0, peak = 0;
    const calls = [];
    const f = await renderFixture({ textures: [], passes: [bakePass('soil'), bakePass('stone')] }, {}, {
      shaderLength,
      wrap(device) {
        for (const key of ['createRenderPipelineAsync', 'createComputePipelineAsync']) {
          const create = device[key];
          device[key] = async descriptor => {
            calls.push(descriptor.compute?.entryPoint ?? descriptor.fragment.entryPoint);
            peak = Math.max(peak, ++active);
            try { await settle(); return await create.call(device, descriptor); }
            finally { --active; }
          };
        }
      },
    });
    assert.deepEqual(calls, ['soil', 'stone']);
    assert.equal(peak, shaderLength < 512 * 1024 ? 2 : 1);
    const { encode } = bakeView(f.renderer);
    peak = 0;
    assert.equal(encode().ordinary, 2);
    for (let i = 0; i < 6; i++) await settle();
    assert.equal(peak, shaderLength < 512 * 1024 ? 2 : 1);
    assert.equal(active, 0);
    assert.deepEqual(encode().bakes, ['bake_soil', 'bake_stone']);
    assert.equal(calls.length, 6);
    f.renderer.close();
  }
});

test('a failed deferred compilation releases the next job and closing cancels unstarted work', async () => {
  for (const close of [false, true]) {
    const f = await renderFixture({ textures: [], passes: [bakePass('soil'), bakePass('stone')] }, {},
      { shaderLength: 512 * 1024 });
    const create = f.device.createComputePipelineAsync;
    const calls = [];
    f.device.createComputePipelineAsync = async d => {
      calls.push(d.compute.entryPoint);
      if (d.compute.entryPoint === 'bake_soil') throw new Error('unavailable');
      return create.call(f.device, d);
    };
    const { encode } = bakeView(f.renderer);
    assert.equal(encode().ordinary, 2);
    if (close) f.renderer.close();
    await settle();
    if (close) assert.deepEqual(calls, []);
    else {
      assert.deepEqual(calls, ['bake_soil', 'bake_stone']);
      const next = encode();
      assert.equal(next.ordinary, 1);
      assert.deepEqual(next.bakes, ['bake_stone']);
      f.renderer.close();
    }
  }
});

test('overwrites invalidate just their dependent tables, before all draws in a shared pass', async () => {
  const f = await renderFixture({ textures: [], passes: [bakePass('soil'), bakePass('stone')] });
  const { encode, invalidate } = bakeView(f.renderer);
  assert.equal(encode().ordinary, 2);
  await settle();
  const first = encode();
  assert.deepEqual(first.bakes, ['bake_soil', 'bake_stone']);
  assert.equal(first.calls.filter(c => c[0] === 'render').length, 1);
  assert.deepEqual(first.bound.map(g => g.layout.entry), ['bake_soil', 'bake_stone', 'land', 'land']);
  assert.deepEqual(encode().bakes, []);
  invalidate('soil');
  invalidate('soil');
  assert.deepEqual(encode().bakes, ['bake_soil']);
  invalidate('stone');
  const discarded = encode(false);
  assert.deepEqual(discarded.bakes, ['bake_stone']);
  const submitted = encode(false);
  assert.deepEqual(submitted.bakes, ['bake_stone']);
  submitted.commit();
  assert.deepEqual(encode().bakes, []);
  discarded.commit();
  assert.deepEqual(encode().bakes, ['bake_stone']);
  invalidate('soil');
  const dirty = encode(false);
  invalidate('soil');
  dirty.commit();
  assert.deepEqual(encode().bakes, ['bake_soil']);
  assert.deepEqual(encode().bakes, []);
  f.renderer.close();
});

test('fragment bindings A-B-A and device replacement cannot read another table', async () => {
  const frame = { textures: [], passes: [bakePass('soil')] };
  const f = await renderFixture(frame);
  const a = bakeView(f.renderer);
  const b = bakeView(f.renderer);
  assert.equal(a.encode().ordinary, 1);
  assert.equal(b.encode().ordinary, 1);
  await settle();
  for (const view of [a, b, a]) {
    const cold = view.encode();
    assert.deepEqual(cold.bakes, ['bake_soil']);
    assert.equal(cold.bound[0].entries[0].resource.buffer, view.buffers.soil);
    assert.deepEqual(view.encode().bakes, []);
  }
  assert.equal(f.buffers.filter(b => b.label === 'bake_soil').length, 1);
  f.renderer.close();
  const next = await renderFixture(frame);
  const resumed = bakeView(next.renderer);
  assert.equal(resumed.encode().ordinary, 1);
  await settle();
  assert.deepEqual(resumed.encode().bakes, ['bake_soil']);
  next.renderer.close();
});

test('fragment pipeline, storage and bind validation failures use the original shader', async () => {
  for (const fault of ['compute', 'raster', 'allocation', 'bind', 'limit', 'texture']) {
    const pass = bakePass('soil');
    const frame = { textures: [], passes: [pass] };
    if (fault === 'texture') {
      pass.bindings[1].resource = 'UintTexture';
      frame.textures.push({ name: 'soil', format: 'R32Uint', scale: 1 });
    }
    const f = await renderFixture(frame, fault === 'limit' ? { maxStorageBufferBindingSize: 4111 } : {});
    const view = bakeView(f.renderer);
    const checks = ['compute', 'raster', 'allocation', 'bind'];
    f.device.popErrorScope = async () => {
      if (f.scopes.pop() === 'validation' && checks.shift() === fault) return { message: 'not supported' };
      return null;
    };
    assert.equal(view.encode().ordinary, 1);
    await settle();
    assert.equal(view.encode().ordinary, 1, fault);
    assert.equal(view.encode().ordinary, 1, fault);
    assert.deepEqual(f.scopes, []);
    if (fault === 'texture' || fault === 'limit') assert.equal(f.pipelines.length, 1);
    f.renderer.close();
    assert.ok(f.buffers.every(b => b.destroys === 1));
  }
});

test('closing during lazy compilation or allocation leaves no late GPU buffers', async () => {
  for (const point of ['pipeline', 'allocation']) {
    const f = await renderFixture({ textures: [], passes: [bakePass('soil')] });
    const view = bakeView(f.renderer);
    let release;
    const delay = new Promise(resolve => { release = resolve; });
    f.device.popErrorScope = async () => {
      const watch = f.buffers.some(b => b.label === 'bake_soil') ? 'allocation' : 'pipeline';
      if (f.scopes.pop() === 'validation' && point === watch) await delay;
      return null;
    };
    assert.equal(view.encode().ordinary, 1);
    await settle();
    f.renderer.close();
    release();
    await settle();
    assert.equal(f.buffers.length, point === 'pipeline' ? 1 : 2);
    assert.ok(f.buffers.every(b => b.destroys === 1));
    assert.deepEqual(f.scopes, []);
  }
});

// Production-sized limits without allocating the texture data on the CPU.
const quarry = {
  kernel: 'expand_quarryMips', source: 'quarry', inputs: [[29, 'stonepaint'], [59, 'quarry']],
  workgroup: 256, capacity: 10763117, stride: 4, write: 209,
};
const large = { maxBufferSize: 268435456, maxStorageBufferBindingSize: 134217728, maxBindingsPerBindGroup: 1000 };
const land = {
  vertex: 'modelIndexed', fragment: 'finish', topology: 'Triangles',
  draw: { vertices: 0, instances: 0, packed_count: 'packets', index16: 'quarry' },
  attachments: [{ target: 'surface', rgba: 0, clear_parameter: null, load: true }],
  bindings: [
    { slot: 0, source: 'camera', resource: 'Uniform', vertex: true, fragment: true },
    { slot: 12, source: 'hidden', resource: 'ReadOnlyStorage', fragment: true },
    { slot: 29, source: 'stonepaint', resource: 'ReadOnlyStorage', fragment: true },
    { slot: 59, source: 'quarry', resource: 'ReadOnlyStorage', fragment: true },
  ],
};
const quarryFrame = { textures: [], passes: [land], expansions: [quarry] };

function storagePass(vertices, fragments) {
  const inputs = (n, vertex, fragment, base) => Array.from({ length: n }, (_, i) =>
    ({ slot: base + i, resource: 'ReadOnlyStorage', source: 'slot' + (base + i), vertex, fragment }));
  return { ...land, draw: { vertices: 3, instances: 1, packed_count: null },
    bindings: [land.bindings[0], ...inputs(1, true, true, 1), ...inputs(vertices - 1, true, false, 20),
      ...inputs(fragments - 1, false, true, 40)] };
}

test('storage limits count visibility per stage and reject an oversized required pass before any GPU calls', async () => {
  const limits = { maxTextureDimension2D: 8192, maxStorageBuffersPerShaderStage: 8 };
  const base = storagePass(8, 8);
  base.bindings.push({ slot: 60, source: 'shadow', resource: 'FloatTexture', fragment: true });
  const plain = await renderHost({ textures: [], passes: [base, base] });
  assert.deepEqual(plain.renderDeviceOptions(limits, 960, 540), {});
  for (const [v, f, stage] of [[8, 9, 'fragment'], [9, 8, 'vertex']]) {
    const frame = { textures: [], passes: [base, storagePass(v, f)] };
    const host = await renderHost(frame);
    const failure = new RegExp('modelIndexed/finish ' + stage + ' requires 9 .*maxStorageBuffersPerShaderStage is 8');
    assert.throws(() => host.renderDeviceOptions(limits, 960, 540), failure);
    await assert.rejects(host.createRenderFrame({ limits }, 'rgba8unorm', 960, 540), failure);
    assert.deepEqual(host.renderDeviceOptions({ ...limits, maxStorageBuffersPerShaderStage: 16 }, 960, 540),
      { requiredLimits: { maxStorageBuffersPerShaderStage: 9 } });
    const ready = await renderFixture(frame, { maxStorageBuffersPerShaderStage: 9 });
    assert.equal(ready.pipelines.length, 2);
    ready.renderer.close();
  }
});

test('device requests cap optional compute, visibility, prepared raster and expansion limits at adapter capacity', async () => {
  const pass = storagePass(8, 2);
  const inputs = pass.bindings.filter(b => b.vertex).map(b => b.slot);
  pass.prepare = { ...plan, inputs, visibility: 62 };
  const requested = async (available, expansions = []) => {
    const host = await renderHost({ textures: [], passes: [pass], expansions });
    return host.renderDeviceOptions({ maxStorageBuffersPerShaderStage: available }, 960, 540)
      .requiredLimits?.maxStorageBuffersPerShaderStage;
  };
  assert.equal(await requested(8), undefined);
  assert.equal(await requested(9), 9);
  assert.equal(await requested(16), 10); // Eight storage reads, table and visibility. Camera is uniform.
  delete pass.prepare.visibility;
  assert.equal(await requested(16), 9);
  pass.prepare.raster_storage = 11;
  assert.equal(await requested(16), 11);
  const expansion = { ...quarry, inputs: Array.from({ length: 12 }, (_, i) => [i, 'page' + i]) };
  assert.equal(await requested(16, [expansion]), 13);
  assert.equal(await requested(12, [expansion]), 12);
});

test('texture fallback choice is shared by negotiation and frame creation', async () => {
  const image = { name: 'large', format: 'Rgba8Unorm', scale: 1, height_scale: 16 };
  const frame = { textures: [image], passes: [storagePass(1, 12)],
    fallback: { textures: [], passes: [storagePass(8, 8)] } };
  const host = await renderHost(frame);
  const adapter = { maxStorageBuffersPerShaderStage: 9, maxTextureDimension2D: 16384 };
  assert.deepEqual(host.renderDeviceOptions(adapter, 960, 540), {});
  assert.throws(() => host.renderDeviceOptions(adapter, 960, 500), /fragment requires 12/);
  assert.deepEqual(host.renderDeviceOptions({ ...adapter, maxTextureDimension2D: 4096 }, 960, 500), {});
  const selected = await renderFixture(frame, { maxTextureDimension2D: 8192 });
  assert.equal(selected.pipelines.length, 1);
  selected.renderer.close();
  frame.fallback.passes = [storagePass(15, 1)];
  frame.passes = [storagePass(2, 2)];
  assert.deepEqual((await renderHost(frame)).renderDeviceOptions(adapter, 960, 500), {});
});

function rocks(f, tracked = true, size = 2493108) {
  const paint = { size: 129789952, usage: usage.STORAGE };
  const tiles = { size, usage: usage.STORAGE | usage.INDEX };
  const buffers = { quarry: tiles, copy: paint, stonepaint: paint, hidden: {}, camera: {} };
  const packets = Uint32Array.of(1, 3, 1, 1, 65536, 0);
  const bindings = f.renderer.bind(buffers, { packets }, tracked);
  function encode(submit = true) {
    const frame = recordFrame();
    const commit = f.renderer.draw(frame.encoder, {}, bindings);
    if (submit) commit?.();
    const ops = name => frame.calls.filter(c => c[0] === name);
    return { ...frame, commit, ops, kernels: ops('begin').map(c => c[1]) };
  }
  return { buffers, packets, encode, invalidate: bindings.invalidate };
}
const atSlot = (group, slot) => group.entries.find(e => e.binding === slot).resource.buffer;

test('indexed material expansion keeps uploads and index fetches separate from the shared shader table', async () => {
  const f = await renderFixture({ ...quarryFrame, passes: [land, land] }, large);
  const view = rocks(f);
  view.packets[0] = 0;
  view.encode();
  await settle();
  assert.equal(f.buffers.length, 0);
  assert.equal(f.pipelines.length, 2);
  view.packets[0] = 1;
  const original = view.encode();
  assert.deepEqual(original.kernels, []);
  assert.equal(atSlot(original.bound[0], 59), view.buffers.quarry);
  await settle();
  assert.equal(f.buffers.length, 1);
  const [scratch] = f.buffers;
  assert.equal(scratch.size, 43052468);
  assert.equal(scratch.usage, usage.STORAGE);
  const cold = view.encode();
  assert.deepEqual(cold.kernels, [quarry.kernel]);
  assert.deepEqual(cold.ops('dispatch'), [['dispatch', 42044]]);
  assert.equal(cold.ops('render').length, 1);
  assert.ok(cold.calls.findIndex(c => c[0] === 'end') < cold.calls.findIndex(c => c[0] === 'render'));
  const [write, first, second] = cold.bound;
  assert.equal(atSlot(write, 29), view.buffers.stonepaint);
  assert.equal(atSlot(write, 59), view.buffers.quarry);
  assert.equal(atSlot(write, 209), scratch);
  for (const draw of [first, second]) {
    assert.equal(atSlot(draw, 59), scratch);
    assert.equal(atSlot(draw, 29), view.buffers.stonepaint);
    assert.equal(atSlot(draw, 0), view.buffers.camera);
    assert.equal(atSlot(draw, 12), view.buffers.hidden);
  }
  assert.ok(cold.ops('setIndexBuffer').every(c => c[1] === view.buffers.quarry));
  assert.deepEqual(cold.ops('drawIndexed'), original.ops('drawIndexed'));
  view.invalidate('camera');
  view.invalidate('hidden');
  view.packets[2] = 7;
  const warm = view.encode();
  assert.deepEqual(warm.kernels, []);
  assert.equal(warm.ops('drawIndexed')[0][2], 7);
  view.packets[3] = 2000000;
  assert.throws(() => view.encode(), /indexed triangle/);
  f.renderer.close();
  assert.equal(scratch.destroys, 1);
});

test('expanded tables observe aliased writes, dropped submissions and alternating binding sets', async () => {
  const f = await renderFixture(quarryFrame, large);
  const a = rocks(f), b = rocks(f);
  a.encode(); b.encode();
  await settle();
  assert.equal(f.buffers.length, 1);
  for (const view of [a, b, a]) {
    const changed = view.encode();
    assert.deepEqual(changed.kernels, [quarry.kernel]);
    assert.equal(atSlot(changed.bound[0], 29), view.buffers.stonepaint);
    assert.deepEqual(view.encode().kernels, []);
  }
  a.invalidate('copy');
  const discarded = a.encode(false);
  assert.deepEqual(discarded.kernels, [quarry.kernel]);
  assert.deepEqual(a.encode().kernels, [quarry.kernel]);
  discarded.commit();
  assert.deepEqual(a.encode().kernels, [quarry.kernel]);
  a.invalidate('quarry');
  const changed = a.encode(false);
  a.invalidate('stonepaint');
  changed.commit();
  a.packets[0] = 0;
  assert.deepEqual(a.encode().kernels, []);
  a.packets[0] = 1;
  assert.deepEqual(a.encode().kernels, [quarry.kernel]);
  assert.deepEqual(a.encode().kernels, []);
  f.renderer.close();
});

test('expansions read only original inputs and invalidate dependent fragment preparations', async () => {
  const stone = { ...quarry, kernel: 'expand_stone', source: 'stone', inputs: [[6, 'stone']], capacity: 40 };
  const soil = { ...quarry, kernel: 'expand_soil', source: 'soil', inputs: [[6, 'stone'], [7, 'soil']], capacity: 50 };
  const pass = bakePass('soil');
  pass.bindings.splice(1, 0, { slot: 6, source: 'stone', resource: 'ReadOnlyStorage', fragment: true });
  pass.prepare.draw_inputs = [2, 6, 7];
  const f = await renderFixture({ textures: [], passes: [pass], expansions: [stone, soil] });
  const buffers = { camera: {}, stone: { size: 4, usage: usage.STORAGE }, soil: { size: 4, usage: usage.STORAGE },
    rows: { size: 4, usage: usage.COPY_SRC } };
  const view = f.renderer.bind(buffers, { rows: Uint32Array.of(7) }, true);
  const draw = () => {
    const frame = recordFrame();
    f.renderer.draw(frame.encoder, {}, view)?.();
    return { ...frame, kernels: frame.calls.filter(c => c[0] === 'begin').map(c => c[1]) };
  };
  draw();
  await settle();
  const expanded = draw();
  assert.deepEqual(expanded.kernels, ['expand_stone', 'expand_soil']);
  assert.equal(atSlot(expanded.bound[1], 6), buffers.stone);
  assert.equal(atSlot(expanded.bound[1], 7), buffers.soil);
  const target = atSlot(expanded.bound[1], 209);
  assert.equal(atSlot(expanded.bound.at(-1), 7), target);
  await settle();
  const prepared = draw();
  assert.deepEqual(prepared.kernels, ['bake_soil']);
  assert.equal(atSlot(prepared.bound[0], 7), target);
  assert.equal(atSlot(prepared.bound[1], 7), target);
  assert.deepEqual(draw().kernels, []);
  view.invalidate('soil');
  assert.deepEqual(draw().kernels, ['expand_soil', 'bake_soil']);
  view.invalidate('stone');
  assert.deepEqual(draw().kernels, ['expand_stone', 'expand_soil', 'bake_soil']);
  f.renderer.close();
  assert.ok(f.buffers.every(b => b.destroys === 1));
});

test('expansion eligibility follows device limits and never allocates for an untracked or complete table', async () => {
  for (const limits of [{ maxBufferSize: 43052467 }, { maxStorageBufferBindingSize: 43052467 },
    { maxComputeWorkgroupSizeX: 255 }, { maxComputeInvocationsPerWorkgroup: 255 },
    { maxStorageBuffersPerShaderStage: 2 }, { maxComputeWorkgroupsPerDimension: 42043 },
    { maxBindingsPerBindGroup: 209 }]) {
    // A two-slot device must fit the required layout to test optional
    // expansion failure. Keep the third storage binding vertex-only.
    const frame = limits.maxStorageBuffersPerShaderStage === 2 ? { ...quarryFrame, passes: [
      { ...land, bindings: land.bindings.map(b => b.slot === 12 ? { ...b, vertex: true, fragment: false } : b) },
    ] } : quarryFrame;
    const f = await renderFixture(frame, { ...large, ...limits });
    const view = rocks(f);
    view.encode();
    await settle();
    assert.deepEqual(view.encode().kernels, []);
    assert.equal(f.buffers.length, 0);
    assert.equal(f.pipelines.length, 1);
    f.renderer.close();
  }
  const f = await renderFixture(quarryFrame, large);
  rocks(f, false).encode();
  rocks(f, true, 43052468).encode();
  await settle();
  assert.equal(f.buffers.length, 0);
  assert.equal(f.pipelines.length, 1);
  f.renderer.close();
});

test('optional expansion faults leave ordinary materials and their bind groups intact', async () => {
  for (const fault of ['compute', 'allocation', 'inputs', 'material']) {
    const f = await renderFixture(quarryFrame, large);
    const view = rocks(f);
    const checks = ['compute', 'allocation', 'inputs', 'material'];
    f.device.popErrorScope = async () => {
      if (f.scopes.pop() === 'validation' && checks.shift() === fault) return { message: 'rejected' };
      return null;
    };
    view.encode();
    await settle();
    const plain = view.encode();
    assert.deepEqual(plain.kernels, []);
    assert.equal(atSlot(plain.bound[0], 59), view.buffers.quarry);
    assert.deepEqual(f.scopes, []);
    f.renderer.close();
    assert.ok(f.buffers.every(b => b.destroys === 1));
  }
});

test('expansion setup releases scratch exactly once when the device is replaced mid-validation', async () => {
  for (const point of ['compute', 'allocation', 'inputs', 'material']) {
    const f = await renderFixture(quarryFrame, large);
    const view = rocks(f);
    let release;
    const delay = new Promise(resolve => { release = resolve; });
    const checks = ['compute', 'allocation', 'inputs', 'material'];
    f.device.popErrorScope = async () => {
      if (f.scopes.pop() === 'validation' && checks.shift() === point) await delay;
      return null;
    };
    view.encode();
    await settle();
    f.renderer.close();
    release();
    await settle();
    assert.equal(f.buffers.length, point === 'compute' ? 0 : 1);
    assert.ok(f.buffers.every(b => b.destroys === 1));
    assert.deepEqual(f.scopes, []);
  }
  const fresh = await renderFixture(quarryFrame, large);
  const view = rocks(fresh);
  assert.deepEqual(view.encode().kernels, []);
  await settle();
  assert.deepEqual(view.encode().kernels, [quarry.kernel]);
  assert.deepEqual(view.encode().kernels, []);
  fresh.renderer.close();
  assert.equal(fresh.buffers[0].destroys, 1);
});
