import {channel, copyBytes, concatenate, decode, mib} from './channel.mjs';
// Embedding API. Data and grants are supplied by the application. Only the
// trusted worker and its hash-pinned Wasm runtime have module-relative paths.
export {memoryCheckpoints, indexedDBCheckpoints} from './checkpoints.mjs';
/**
 * Choose local:true for explicit unsigned authoring, or provide both a pinned
 * trust policy and a checkpoint store. No implicit key or download source.
 */
export async function createSandbox(options) { return openSandbox(options); }

async function openSandbox(options, reserve) {
  const {info, transport, exclusive, refresh, rotate, admission,
    preflightTransfer, transfer, loadDocument, transferAndSave} = await channel(options, reserve);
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
  function archives(members, slot) {
    if (!Array.isArray(members) || !members.length || members.length > 4) {
      throw Error('Expected one to four web worker members');
    }
    // Preserve the exact signed bytes and member boundaries. Neither JS nor
    // the transport interprets an archive as metadata or executable code.
    const parts = [];
    let length = 0;
    const bindings = members.map(member => {
      const {archive, policy} = member;
      const part = copyBytes(archive, 16*mib-length);
      parts.push(part);
      length += part.length;
      return {...slot(member), bytes:part.length, policy};
    });
    return {bindings, payload:concatenate(parts,length)};
  }
  async function compose(plan, members, {budget,save}={}) {
    await admission();
    const {bindings,payload} = archives(members,({id}) => ({id}));
    return transport.send({op:'compose', plan, bindings, budget}, payload, save);
  }
  async function openField(plan, members) {
    await admission();
    const {bindings,payload} = archives(members,({layer}) => ({layer}));
    return transport.send({op:'open_field', plan, bindings}, payload);
  }
  async function openTransfer(config, releases, members) {
    if (info.local) throw Error('Transfers require a signed catalog');
    if (!Array.isArray(releases) || !releases.length || releases.length > 16) {
      throw Error('Expected one to sixteen host interface sets');
    }
    let length = 0;
    const parts = releases.map(api => {
      const bytes = copyBytes(api, 8*mib-length);
      length += bytes.length;
      return bytes;
    });
    const interfaces = parts.map(part => part.length);
    const {bindings,payload} = archives(members,({type_id, from}) => ({type_id, from}));
    const command = structuredClone({op:'open_transfer', config, interfaces, bindings});
    await admission();
    const reply = await transport.send(command, payload, concatenate(parts,length));
    await admission();
    return reply;
  }
  async function generate(plan, {budget=256, resume, sha256}={}) {
    if ((resume === undefined) !== (sha256 === undefined)) {
      throw Error('Supply both a generation checkpoint and its trusted digest');
    }
    await admission();
    const frame = await transport.send({op:'generate', plan, budget, sha256}, undefined, resume);
    if (!(frame instanceof Uint8Array)) throw Error('Expected a generation frame');
    const end = frame.indexOf(10);
    if (end < 1 || end + 1 >= frame.length) throw Error('Incomplete generation frame');
    const receipt = decode(frame.subarray(0,end));
    // A worker may finish after the trust head changed in another tab.
    // Release neither generated rows nor checkpoint bytes in that case.
    await admission();
    return {receipt, checkpoint:frame.slice(end+1)};
  }
  const call = (command, payload, aux) => exclusive(async () => {
    await admission();
    return transport.send(command, payload, aux);
  });
  return Object.freeze({
    info:Object.freeze(info),
    refresh: catalog => exclusive(() => refresh(catalog)),
    rotate: (bytes,latest) => exclusive(() => rotate(bytes,latest)),
    inspect: (bytes, limits) => call({op:'inspect', limits}, bytes),
    open: (bytes, policy, save) => call({op:'open', policy}, bytes, save),
    invoke: (entry, args, validate) => exclusive(() => review({op:'propose', entry, arguments:args},validate)),
    plan: (plan, bindings, dependencies) => exclusive(() => preview(plan,bindings,dependencies)),
    compose: (plan, members, options) => exclusive(() => compose(plan, members, options)),
    openField: (plan, members) => exclusive(() => openField(plan, members)),
    openTransfer: (config, releases, members) => exclusive(() => openTransfer(config, releases, members)),
    preflightTransfer, transfer, loadDocument, transferAndSave,
    generate: (plan, options) => exclusive(() => generate(plan, options)),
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
