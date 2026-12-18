// End-to-end reader test. Keys stay in the temporary author directory.
// Only public fixtures and the trusted reader are passed to the browser.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash, createPublicKey, verify} from 'node:crypto';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {inBrowser} from './web_worker_fixture.mjs';

const [binary, dir, ...args] = process.argv.slice(2);
if (!dir || ![0,2].includes(args.length) || args.length && args[0] !== '--browser') {
  throw Error('usage: node tools/verify_data_reader.mjs INK READER_DIRECTORY [--browser chromium|firefox|webkit]');
}
const sdk = resolve(dir);
const temp = mkdtempSync(join(tmpdir(), 'ink-data-'));
const file = name => join(temp, name);
const b64 = path => readFileSync(path).toString('base64');
const json = path => JSON.parse(readFileSync(path));
const digest = data => createHash('sha256').update(data).digest('hex');
function fixture() {
  const ink = (...args) => execFileSync(resolve(binary), args, {
    encoding:'utf8', timeout:90000, maxBuffer:8 << 20, stdio:['ignore','pipe','pipe'],
  }).trim();
  const registry = (...args) => ink('registry', ...args);
  const root = file('root'), key = file('key'), origin = file('public');
  const trust = file('trust'), api = file('host.inki'), policy = 'examples/data/counter-policy.json';
  const auth = ['--root',root], access = ['--trust',trust,'--cache',file('cache'),'--source',origin];
  registry('keygen',root);
  const publisher = registry('keygen',key);
  registry('init',origin,'--id','example.data',...auth,'-o',trust);
  ink('package','api','examples/packages/counter','-o',api);
  ink('package','pack','examples/packages/counter','-o',file('code'));
  function publish(name, path, signature) {
    registry('grant',origin,name,publisher,...auth);
    registry('sign',path,'--key',key,'-o',signature);
    registry('publish',origin,path,'--signature',signature,...auth);
  }
  publish('sample.counter',file('code'),file('code.proof'));
  const [sample] = json('examples/data/readings.json');
  const count = 4096;
  const records = Array.from({length:count}, (_,i) => ({
    ...sample, key:String(i).padStart(4,'0'),
    links:[String((i + 1) % count).padStart(4,'0')], value:{value:i * 1048576},
  }));
  writeFileSync(file('values'),JSON.stringify(records.reverse()));
  const pack = file('readings.inkdata');
  const facts = JSON.parse(registry('pack-data',api,policy,'1.0.0',file('values'),'-o',pack));
  assert.equal(digest(readFileSync(pack)), facts.sha256);
  publish('sample.readings',pack,file('data.proof'));
  const {release,signature} = json(file('data.proof'));
  assert.equal(release.format,2);
  const pub = createPublicKey({key:Buffer.from('302a300506032b6570032100'+publisher,'hex'),format:'der',type:'spki'});
  const signed = domain => verify(null,Buffer.from(domain+'\0'+JSON.stringify(release)),pub,Buffer.from(signature,'hex'));
  assert(signed('ink.data.release.v1') && !signed('ink.release.v1'));
  const mirror = file('mirror');
  assert.equal(JSON.parse(registry('mirror',mirror,...access)).active_objects,2);
  const pin = facts.sha256;
  const fetch = file('fetch');
  registry('fetch','sample.readings','^1','--sha256',pin,...access,'-o',fetch);
  assert.deepEqual(readFileSync(fetch),readFileSync(pack));
  const expected = JSON.parse(registry('load-data',api,policy,fetch,...access,'--sha256',pin,'-o',file('doc')));
  assert.deepEqual(expected.items,records.reverse());
  const catalog = b64(join(mirror,'catalog.json'));
  registry('revoke',origin,'archive',pin,...auth);
  const rejected = file('rejected');
  assert.throws(() => registry('load-data',api,policy,fetch,...access,'-o',rejected), /revoked/);
  assert.throws(() => readFileSync(rejected),{code:'ENOENT'});
  return {trust:json(trust),api:b64(api),policy:b64(policy),code:b64(file('code')),
    catalog,revoked:b64(join(origin,'catalog.json')),pack:b64(pack),pin,count,
    document:digest(readFileSync(file('doc'))),bytes:facts.bytes};
}

async function exercise({moduleURL,fixture:f}) {
  const sdk = await import(moduleURL);
  const check = (value,reason) => { if (!value) throw Error(reason); };
  const bytes = b64 => Uint8Array.from(atob(b64),c=>c.charCodeAt(0));
  async function rejects(run,reason) {
    try { await run(); } catch (error) { if (reason.test(error.message)) return; throw error; }
    throw Error('Unexpected admission, expected '+reason);
  }
  check(!sdk.createSandbox,'unexpected sandbox entry');
  const store = typeof indexedDB === 'object' ? sdk.indexedDBCheckpoints('data-check') : sdk.memoryCheckpoints();
  const clients = [];
  const launch = async (trust=f.trust) => {
    const c = await sdk.createDataReader({trust,store,api:bytes(f.api),policy:bytes(f.policy)});
    clients.push(c);
    return c;
  };
  try {
    const input = bytes(f.pack);
    const c = await launch();
    check(c.info.data_only && !c.invoke && !c.open && !c.step,'unexpected execution API');
    await rejects(()=>c.read(input), /Refresh/);
    await c.refresh(bytes(f.catalog));
    await rejects(()=>c.read(bytes(f.code)), /INKDATA1/);
    await rejects(()=>c.read(input,'0'.repeat(64)), /pin mismatch/);
    const altered = input.slice(); altered[altered.length-1] ^= 1;
    await rejects(()=>c.read(altered),/absent/);
    const {items,receipt} = await c.read(input,f.pin);
    check(receipt.release.sha256===f.pin && items.length===f.count,'invalid data receipt');
    for (let i=0;i<items.length;i++) {
      const x=items[i];
      check(x.value.value===i*1048576 && x.key===String(i).padStart(4,'0')
        && x.links.length===1 && x.links[0]===String((i+1)%items.length).padStart(4,'0')
        && x.type_id==='ink:sample.counter/v1/Count' && x.schema===1,'changed record '+i);
    }
    const crypto = globalThis.crypto ?? (await import('node:crypto')).webcrypto;
    const samples=[];
    for(let n=0;n<14;n++) {
      const start=performance.now();
      const doc = await c.document(input,f.pin);
      const elapsed=performance.now()-start;
      if(n>=3) samples.push(elapsed);
      const hash=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',doc)),
        v=>v.toString(16).padStart(2,'0')).join('');
      check(hash===f.document,'different portable document');
    }
    samples.sort((a,b)=>a-b);
    const cache = await launch();
    await cache.refresh();
    await cache.read(input);
    const strict = await launch({...f.trust,max_offline_age_seconds:0});
    await rejects(()=>strict.refresh(),/offline reuse/);
    await c.refresh(bytes(f.revoked));
    await rejects(()=>cache.read(input),/checkpoint changed/);
    await rejects(()=>c.read(input),/revoked/);
    await rejects(()=>c.refresh(bytes(f.catalog)),/rollback/);
    await rejects(()=>c.read(input),/Refresh/);
    return {records:f.count, bytes:f.bytes, document_sha256:f.document,
      timed_documents:samples.length, median_ms:samples[5], samples_ms:samples, revoked:true};
  } finally {
    await Promise.all(clients.map(c=>c.close()));
    await store.close?.();
  }
}

try {
  const manifest = json(join(sdk,'ink-sandbox.json'));
  assert.equal(manifest.data_only,true);
  const wasm = readFileSync(join(sdk,'ink-sandbox.wasm'));
  assert.equal(digest(wasm),manifest.wasm_sha256);
  const m = new WebAssembly.Module(wasm);
  assert.deepEqual(WebAssembly.Module.imports(m),[]);
  const {exports:api} = new WebAssembly.Instance(m);
  const forbidden = new TextEncoder().encode('{"op":"configure","local":true}');
  const at = api.ink_reserve(0,forbidden.length);
  new Uint8Array(api.memory.buffer,at,forbidden.length).set(forbidden);
  assert.equal(api.ink_dispatch(1n),0);
  const f = fixture();
  const outcome = args.length ? await inBrowser(args[1],sdk,'data.mjs',exercise,f) :
    {engine:'node',version:process.version,...await exercise({moduleURL:pathToFileURL(join(sdk,'data.mjs')).href,fixture:f})};
  console.log(JSON.stringify({wasm_bytes:wasm.length,...outcome}));
} finally {
  rmSync(temp,{recursive:true,force:true});
}
