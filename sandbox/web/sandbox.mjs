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

async function workerClient(timeout) {
  const BrowserWorker = globalThis.Worker;
  const Worker = BrowserWorker ?? (await import('node:worker_threads')).Worker;
  const worker = new Worker(new URL('./worker.mjs', import.meta.url), {type:'module'});
  let waiting, closed = false;
  function close(error = Error('Closed sandbox worker')) {
    if (closed) return;
    closed = true;
    const pending = waiting;
    waiting = null;
    if (pending) { clearTimeout(pending.timer); pending.reject(error); }
    void worker.terminate();
  }
  function next() {
    if (closed) throw Error('Closed sandbox worker');
    if (waiting) throw Error('One operation at a time per worker');
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => close(Error('Sandbox worker time limit')), timeout);
      waiting = {resolve, reject, timer};
    });
  }
  function receive(message) {
    if (message.fatal) { close(Error(message.fatal)); return; }
    const task = waiting;
    if (!task) { close(Error('Unexpected worker response')); return; }
    waiting = null;
    clearTimeout(task.timer);
    try {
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
  const ready = next();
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
      const pending = next();
      try { worker.postMessage({command, payload, aux}, [payload.buffer, aux.buffer]); }
      catch (error) { close(error); }
      return pending;
    },
  };
}

/**
 * Choose local:true for explicit unsigned authoring, or provide both a pinned
 * trust policy and a checkpoint store. No implicit key or download source.
 */
export async function createSandbox({local = false, trust = null, store, timeoutMs = 30000} = {}) {
  if (typeof local !== 'boolean' || local === Boolean(trust)) throw Error('Choose local preview or supply a trust policy');
  if (!Number.isInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 300000) throw Error('Invalid worker timeout');
  if (!local && !['load', 'current', 'commit'].every(k => typeof store?.[k] === 'function')) {
    throw Error('A host checkpoint store is required');
  }
  const settings = structuredClone(trust);
  const scope = settings && JSON.stringify([settings.registry, settings.authority]);
  const transport = await workerClient(timeoutMs);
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
    if (Math.floor(Date.now()/1000) >= active.expires) throw Error('Signed catalog expired');
    if (await store.current(scope) !== active.signature) throw Error('Catalog checkpoint changed, refresh before admission');
  }
  async function refresh(bytes) {
    if (local) throw Error('Local preview has no registry');
    // On failure require an explicit new refresh. Never silently reuse the
    // older catalog when a network or local persistence operation fails.
    active = null;
    const previous = await store.load(scope);
    if (previous !== null && (!previous?.signature || !previous.catalog?.byteLength)) {
      throw Error('Missing catalog checkpoint data');
    }
    const catalog = copyBytes(bytes ?? previous?.catalog, 8 * mib);
    const checked = await transport.send({op:'catalog', previous_signature:previous?.signature}, catalog, previous?.catalog);
    if (!await store.commit(scope, previous?.signature ?? null, {catalog, signature:checked.signature})) {
      throw Error('Concurrent catalog update');
    }
    active = Object.freeze(checked);
    return active;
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
