// This trusted bootstrap compiles one pinned module. Guest archives are
// copied to its input buffers only. Messages cannot select scripts or URLs.
import {wasmSha256} from './identity.mjs';
const encoder = new TextEncoder();
const binary = new URL('./ink-sandbox.wasm', import.meta.url);
let send, receive, read, subtle;
if (typeof WorkerGlobalScope === 'function' && self instanceof WorkerGlobalScope) {
  subtle = self.crypto?.subtle;
  send = (data, transfer = []) => self.postMessage(data, transfer);
  receive = fn => self.addEventListener('message', e => fn(e.data));
  read = async () => {
    const response = await fetch(binary, {redirect:'error', credentials:'same-origin'});
    if (!response.ok) throw Error('Missing trusted worker runtime');
    return response.arrayBuffer();
  };
} else {
  const {parentPort} = await import('node:worker_threads');
  const {readFile} = await import('node:fs/promises');
  const {webcrypto} = await import('node:crypto');
  subtle = webcrypto?.subtle;
  send = (data, transfer = []) => parentPort.postMessage(data, transfer);
  receive = fn => parentPort.on('message', fn);
  read = () => readFile(binary);
}
async function initialize() {
  if (!subtle) throw Error('Web Crypto is required to verify the trusted worker runtime');
  const bytes = await read();
  const hash = new Uint8Array(await subtle.digest('SHA-256', bytes));
  const actual = Array.from(hash, b => b.toString(16).padStart(2, '0')).join('');
  if (actual !== wasmSha256) throw Error('Trusted worker runtime digest differs');
  const module = await WebAssembly.compile(bytes);
  if (WebAssembly.Module.imports(module).length) throw Error('Unexpected worker import');
  const {exports: api} = await WebAssembly.instantiate(module, {});
  function copy(slot, bytes) {
    const ptr = api.ink_reserve(slot, bytes.byteLength);
    if (!ptr) throw Error('Web sandbox input limit');
    new Uint8Array(api.memory.buffer, ptr, bytes.byteLength).set(bytes);
  }
  receive(({command, payload, aux, maximum}) => {
    try {
      copy(0, encoder.encode(command));
      copy(1, payload);
      copy(2, aux);
      const kind = api.ink_dispatch(BigInt(Math.floor(Date.now() / 1000)));
      const ptr = api.ink_response_ptr(), len = api.ink_response_len();
      if (!Number.isSafeInteger(maximum) || maximum < 0 || len > Math.min(maximum, 24 * 1024 * 1024))
        throw Error('Web sandbox response limit');
      const out = new Uint8Array(api.memory.buffer, ptr, len).slice();
      send({kind, out}, [out.buffer]);
    } catch (error) {
      // An interrupted interpreter may be between instructions. Never reuse it.
      send({fatal:String(error.message ?? error).slice(0, 1000)});
    }
  });
  send({ready:true});
}
initialize().catch(error => send({fatal:String(error.message ?? error).slice(0, 1000)}));
