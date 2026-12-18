// Embedding API. Data and grants are supplied by the application. Only the
// trusted worker and its hash-pinned Wasm runtime have module-relative paths.
export {memoryCheckpoints, indexedDBCheckpoints} from './checkpoints.mjs';
const decoder = new TextDecoder('utf-8', {fatal:true});
const empty = new Uint8Array();
const mib = 1024 * 1024;
function copyBytes(value, limit) {
  if (value instanceof ArrayBuffer) value = new Uint8Array(value);
  if (!(value instanceof Uint8Array) || value.length > limit) throw Error('Expected bounded Uint8Array');
  // Buffer.slice() aliases storage in Node. Always transfer our own copy.
  return new Uint8Array(value);
}
function decode(bytes) {
  return JSON.parse(decoder.decode(bytes), (_, value, ctx) => {
    if (typeof value === 'number' && Number.isInteger(value) && !Number.isSafeInteger(value)) {
      if (!ctx?.source) throw Error('Exact wide values require JSON source text access');
      if (/^-?\d+$/.test(ctx.source)) return BigInt(ctx.source);
    }
    return value;
  });
}
function encode(value) {
  return JSON.stringify(value, (_, v) => {
    if (typeof v === 'bigint') {
      if (!JSON.rawJSON) throw Error('This host cannot encode lossless BigInt arguments');
      return JSON.rawJSON(String(v));
    }
    if (typeof v === 'number' && !Number.isFinite(v)) throw Error('Use the Ink exact float encoding');
    if (Number.isInteger(v) && !Number.isSafeInteger(v)) throw Error('Use BigInt for exact wide integers');
    return v;
  });
}

function concatenate(parts, length) {
  const payload = new Uint8Array(length);
  let offset = 0;
  for (const part of parts) { payload.set(part,offset); offset += part.length; }
  return payload;
}

async function workerClient(timeout, reserve) {
  const BrowserWorker = globalThis.Worker;
  const Worker = BrowserWorker ?? (await import('node:worker_threads')).Worker;
  const account = reserve?.();
  let worker, waiting, termination, closed = false;
  try { worker = new Worker(new URL('./worker.mjs', import.meta.url), {type:'module'}); }
  catch (error) { account?.release(); throw error; }
  function close(error = Error('Closed sandbox worker')) {
    if (closed) return termination;
    closed = true;
    const pending = waiting;
    waiting = null;
    if (pending) { clearTimeout(pending.timer); pending.reject(error); }
    // Node reports completion asynchronously. Keep its slot reserved until
    // termination succeeds. A failed termination cannot restore capacity.
    const end = worker.terminate();
    if (BrowserWorker) account?.release();
    else termination = end.then(() => account?.release(), () => {});
    return termination;
  }
  function next(bytes = 0, setup = false) {
    if (closed) throw Error('Closed sandbox worker');
    if (waiting) throw Error('One operation at a time per worker');
    let charge;
    try { charge = account?.begin(bytes, timeout, setup); }
    catch (error) { close(error); throw error; }
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => close(Error('Sandbox worker time limit')), charge?.ms ?? timeout);
      waiting = {resolve, reject, timer, charge};
    });
  }
  function receive(message) {
    if (message.fatal) { close(Error(message.fatal)); return; }
    const task = waiting;
    if (!task) { close(Error('Unexpected worker response')); return; }
    waiting = null;
    clearTimeout(task.timer);
    try {
      task.charge?.finish(message.ready ? 0 : message.out?.byteLength);
      if (message.ready) task.resolve();
      else if (message.kind === 0) task.reject(Error(decoder.decode(message.out)));
      else if (message.kind === 1) task.resolve(decode(message.out));
      else if (message.kind === 2) task.resolve(message.out);
      else throw Error('Unknown worker response');
    } catch (error) {
      task.reject(error);
      close(error);
    }
  }
  const ready = next(0, true);
  if (BrowserWorker) {
    worker.onmessage = event => receive(event.data);
    worker.onerror = event => close(Error(event.message || 'Sandbox worker failed'));
    worker.onmessageerror = () => close(Error('Sandbox worker deserialization failed'));
  } else {
    worker.on('message', receive);
    worker.on('error', close);
    worker.on('exit', code => close(Error('Sandbox worker exited with code ' + code)));
  }
  await ready;
  return {
    close, get closed() { return closed; },
    async send(object, data = empty, prior = empty) {
      const payload = copyBytes(data, 16 * mib), aux = copyBytes(prior, 24 * mib);
      const command = encode(object);
      if (command.length > 6 * mib) throw Error('Web sandbox request limit');
      const length = new TextEncoder().encode(command).byteLength;
      if (length > 6 * mib) throw Error('Web sandbox UTF-8 request limit');
      const pending = next(length + payload.length + aux.length);
      const maximum = waiting.charge?.maximum ?? 24 * mib;
      try { worker.postMessage({command, payload, aux, maximum}, [payload.buffer, aux.buffer]); }
      catch (error) { close(error); }
      return pending;
    },
  };
}

/**
 * Choose local:true for explicit unsigned authoring, or provide both a pinned
 * trust policy and a checkpoint store. No implicit key or download source.
 */
export async function createSandbox(options) { return openSandbox(options); }

async function openSandbox({local = false, trust = null, store, timeoutMs = 30000} = {}, reserve) {
  if (typeof local !== 'boolean' || local === Boolean(trust)) throw Error('Choose local preview or supply a trust policy');
  if (!Number.isInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 300000) throw Error('Invalid worker timeout');
  if (!local && !['load', 'current', 'commit'].every(k => typeof store?.[k] === 'function')) {
    throw Error('A host checkpoint store is required');
  }
  const settings = structuredClone(trust);
  const scope = settings && JSON.stringify([settings.registry,
    settings.retired_authorities?.[0] ?? settings.authority]);
  const transport = await workerClient(timeoutMs, reserve);
  let active, busy = false, info;
  async function exclusive(fn) {
    if (busy) throw Error('A sandbox operation is already pending');
    if (transport.closed) throw Error('Closed sandbox worker');
    busy = true;
    try { return await fn(); } finally { busy = false; }
  }
  async function admission() {
    if (local) return;
    if (!active) throw Error('Refresh the signed catalog first');
    if (!active.active) throw Error('Package revoked or blocked');
    const now = Math.floor(Date.now()/1000);
    if (now < active.observed || now >= active.expires || performance.now() >= active.deadline) {
      active = null;
      throw Error('Signed catalog expired or clock changed');
    }
    if (await store.current(scope) !== active.signature) throw Error('Catalog checkpoint changed, refresh before admission');
  }
  async function checkpoint() {
    const previous = await store.load(scope);
    if (previous !== null && (!previous?.signature || !previous.catalog?.byteLength)) {
      throw Error('Missing catalog checkpoint data');
    }
    if (previous?.observed !== undefined && (!Number.isSafeInteger(previous.observed) ||
        previous.observed < 0 || previous.observed > Math.floor(Date.now()/1000))) {
      throw Error('Registry clock moved backwards or invalid checkpoint time');
    }
    return previous;
  }
  async function refresh(bytes) {
    if (local) throw Error('Local preview has no registry');
    // On failure require an explicit new refresh. Never silently reuse the
    // older catalog when a network or local persistence operation fails.
    active = null;
    const start = performance.now();
    const supplied = bytes == null ? null : copyBytes(bytes, 8 * mib);
    const previous = await checkpoint();
    const catalog = supplied ?? copyBytes(previous?.catalog, 8 * mib);
    const checked = await transport.send({op:'catalog', previous_signature:previous?.signature,
      offline:supplied === null}, catalog, previous?.catalog);
    if (!await store.commit(scope, previous?.signature ?? null,
        {catalog, signature:checked.signature, observed:checked.observed})) {
      throw Error('Concurrent catalog update');
    }
    active = Object.freeze({...checked,deadline:start + 1000 * (checked.expires - checked.observed)});
    return active;
  }
  async function rotate(bytes, latest) {
    if (local) throw Error('Local preview has no registry');
    active = null;
    const transition = copyBytes(bytes, 8 * mib);
    const fresh = copyBytes(latest ?? empty, 8 * mib);
    const previous = await checkpoint();
    const before = copyBytes(previous?.catalog ?? empty, 8 * mib);
    const aux = concatenate([before, fresh], before.length + fresh.length);
    const checked = await transport.send({op:'rotate',previous_signature:previous?.signature,
      previous_bytes:before.length},transition,aux);
    const catalog = new TextEncoder().encode(encode(checked.head));
    if (catalog.length > 8 * mib) throw Error('Rotated catalog too large');
    if (!await store.commit(scope, previous?.signature ?? null,
        {catalog,signature:checked.head.signature,observed:checked.observed})) {
      throw Error('Concurrent catalog update');
    }
    // Trust is immutable within a worker. The host must create a new worker
    // and reauthorize before restoring any prior accepted state.
    transport.close();
    return checked.trust;
  }
  async function review(command, validate) {
    if (validate !== undefined && typeof validate !== 'function') throw Error('Expected a validation function');
    await admission();
    const preview = await transport.send(command);
    const {ticket} = preview;
    const outcome = command.op === 'step' ? preview.calls : preview.outcome;
    try {
      if (validate !== undefined && await validate(outcome) !== true) throw Error('Host declined sandbox action');
      await admission();
    } catch (error) {
      await transport.send({op:'reject', ticket});
      throw error;
    }
    // The approved result comes from Rust, even if a UI modified the preview.
    return transport.send({op:'accept', ticket});
  }
  function preview(plan, bindings, dependencies=[]) {
    if (!Array.isArray(bindings) || bindings.length > 32 ||
        !Array.isArray(dependencies) || dependencies.length > 128) {
      throw Error('Invalid public interface set');
    }
    const parts=[];
    let length=0;
    const frame=(api,id)=>{
      const part=copyBytes(api,8*mib-length);
      parts.push(part);
      length+=part.length;
      return {id,bytes:part.length};
    };
    const interfaces=bindings.map(({api,id})=>{
      if (typeof id!=='string') throw Error('Expected a public stage ID');
      return frame(api,id);
    });
    for (const api of dependencies) interfaces.push(frame(api));
    return transport.send({op:'plan',plan,interfaces},concatenate(parts,length));
  }
  async function compose(plan, members, {budget,save}={}) {
    if (!Array.isArray(members) || !members.length || members.length > 4) {
      throw Error('Expected one to four web composition members');
    }
    await admission();
    // Preserve the exact signed bytes and member boundaries. Neither JS nor
    // the transport interprets an archive as metadata or executable code.
    const parts = [];
    let length = 0;
    const bindings = members.map(({id, archive, policy}) => {
      const part = copyBytes(archive, 16*mib-length);
      parts.push(part);
      length += part.length;
      return {id, bytes:part.length, policy};
    });
    return transport.send({op:'compose', plan, bindings, budget}, concatenate(parts,length), save);
  }
  const call = (command, payload, aux) => exclusive(async () => {
    await admission();
    return transport.send(command, payload, aux);
  });
  try {
    info = await transport.send({op:'configure', local, trust:settings});
    if (info.format !== 1 || info.local !== local) throw Error('Incompatible sandbox worker');
  }
  catch (error) { transport.close(); throw error; }
  return Object.freeze({
    info:Object.freeze(info),
    refresh: catalog => exclusive(() => refresh(catalog)),
    rotate: (bytes,latest) => exclusive(() => rotate(bytes,latest)),
    inspect: (bytes, limits) => call({op:'inspect', limits}, bytes),
    open: (bytes, policy, save) => call({op:'open', policy}, bytes, save),
    invoke: (entry, args, validate) => exclusive(() => review({op:'propose', entry, arguments:args},validate)),
    plan: (plan, bindings, dependencies) => exclusive(() => preview(plan,bindings,dependencies)),
    compose: (plan, members, options) => exclusive(() => compose(plan, members, options)),
    step: (inputs, validate) => exclusive(() => review({op:'step', inputs},validate)),
    pending: member => call({op:'pending',member}),
    acknowledge: (commit, position, member) => call({op:'acknowledge', member, commit:cursor(commit), position:cursor(position)}),
    recover: member => call({op:'recover',member}),
    disable: member => exclusive(() => transport.send({op:'disable',member})),
    status: member => exclusive(() => transport.send({op:'status',member})),
    save: () => exclusive(() => transport.send({op:'save'})),
    get closed() { return transport.closed; },
    close: () => transport.close(),
  });
}

function cursor(value) {
  if (typeof value !== 'bigint' && !Number.isSafeInteger(value)) throw Error('Expected exact cursor');
  return String(value);
}

// A hosted Wasm worker is built with --max-memory=536870912. Reserve its
// entire possible linear memory, independent of the guest's smaller cap.
// JS heaps, JIT memory, GPU resources and physical RSS are platform-owned.
const workerMemory = 512 * mib;
const defaults = Object.freeze({workers:4, memoryBytes:4*workerMemory, starts:256,
  exchanges:1000000, trafficBytes:1024*mib, activeMs:3600000});
function quota(input = {}) {
  if (!input || typeof input !== 'object' || Array.isArray(input) ||
      Object.keys(input).some(k => !Object.hasOwn(defaults, k))) throw Error('Invalid sandbox quota key');
  const result = {...defaults, ...input};
  if (!Object.values(result).every(n => Number.isSafeInteger(n) && n > 0)) throw Error('Invalid sandbox quota');
  return result;
}
function principal(id) {
  if (!(Number.isSafeInteger(id) && id >= 0)) throw Error('Expected a host principal ID');
  return id;
}

// One pool belongs to one host JS realm. Never await between checking and
// charging a reservation. Other tabs or servers need shared host scheduling.
export function createSandboxPool(options = {}) {
  if (!options || typeof options !== 'object' || Array.isArray(options) ||
      Object.keys(options).some(k => k !== 'total' && k !== 'perPrincipal')) throw Error('Invalid pool options');
  const total = quota(options.total), initial = quota(options.perPrincipal), users = new Map();
  function reserve(id) {
    const user = users.get(id) ?? {...initial};
    const both = [total,user];
    if (both.some(q => !q.starts || !q.workers || q.memoryBytes < workerMemory ||
        !q.exchanges || !q.trafficBytes || !q.activeMs)) throw Error('Sandbox pool capacity or lifetime quota');
    users.set(id,user);
    for (const q of both) {
      q.starts--; q.workers--; q.memoryBytes -= workerMemory;
    }
    let released = false;
    return {
      release() {
        if (released) return;
        released = true;
        for (const q of both) { q.workers++; q.memoryBytes += workerMemory; }
      },
      begin(bytes, timeout, setup) {
        const ms = Math.min(timeout,total.activeMs,user.activeMs);
        const spare = Math.min(total.trafficBytes,user.trafficBytes) - bytes;
        if (released || !ms || spare < 0 || !total.exchanges || !user.exchanges)
          throw Error('Sandbox pool exchange, traffic or time quota');
        const maximum = setup ? 0 : Math.min(24*mib,spare);
        for (const q of both) {
          q.exchanges--; q.activeMs -= ms; q.trafficBytes -= bytes + maximum;
        }
        const start = performance.now();
        // Only a well-framed reply can return unused time and traffic.
        return {ms, maximum, finish(size) {
          const elapsed = performance.now()-start;
          if (!(elapsed >= 0 && elapsed < ms)) throw Error('Sandbox worker time limit');
          if (!Number.isSafeInteger(size) || size < 0 || size > maximum) throw Error('Sandbox pool reply limit');
          for (const q of both) {
            q.activeMs += ms - Math.ceil(elapsed);
            q.trafficBytes += maximum - size;
          }
        }};
      },
    };
  }
  return Object.freeze({
    spawn(id, settings) {
      return openSandbox(settings, () => reserve(principal(id)));
    },
    remaining(id) {
      return {total:{...total}, principal:{...(users.get(principal(id)) ?? initial)}};
    },
  });
}
