// Shared transport, lossless JSON and trust checkpoint protocol.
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

export async function channel({local = false, trust = null, store, timeoutMs = 30000} = {}, reserve, data) {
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
  try {
    info = data
      ? await transport.send({op:'configure_data', trust:settings}, data.api, data.policy)
      : await transport.send({op:'configure', local, trust:settings});
    if (Boolean(info.data_only) !== Boolean(data)) throw Error('Incorrect worker profile');
    if (info.format !== 1 || info.local !== local) throw Error('Incompatible sandbox worker');
  }
  catch (error) { transport.close(); throw error; }

  return {info, transport, exclusive, refresh, rotate, admission};
}
export {copyBytes, concatenate, decode, mib};
