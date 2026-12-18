// Replay the Rust portable_worker example in both web profiles.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {parseArgs} from 'node:util';
import {inBrowser} from './web_worker_fixture.mjs';
import {publicFixture} from './transfer_fixture.mjs';

const {positionals,values} = parseArgs({allowPositionals:true,
  options:{browser:{type:'string'},native:{type:'string'}}});
const [binary,root] = positionals;
if (positionals.length!==2) {
  throw Error('usage: node tools/verify_transfers.mjs INK SDK_ROOT [--native RUST_REPORT] [--browser chromium|firefox|webkit]');
}
const expected = JSON.parse(readFileSync('examples/transfers/reference.json'));
if (values.native) {
  const actual = JSON.parse(readFileSync(values.native));
  for (const [key,value] of Object.entries(expected)) assert.equal(actual[key],value,key);
}
const sha = data => createHash('sha256').update(data).digest('hex');


// Runs unchanged in Node and each browser. Always require a review, even
// for data-only proposals. Changing a preview must not change the answer.
async function exercise({moduleURL,fixture:f}) {
  const sdk=await import(moduleURL);
  const asBytes=b=>Uint8Array.from(atob(b),c=>c.charCodeAt(0));
  const hash=async data=>Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',data)),
    b=>b.toString(16).padStart(2,'0')).join('');
  const browser=typeof indexedDB!=='undefined';
  const name='ink-transfer-test-'+crypto.randomUUID();
  const saved=browser?sdk.indexedDBCheckpoints(name):sdk.memoryCheckpoints();
  const other=browser?sdk.indexedDBCheckpoints(name):saved;
  let beforeCommit;
  const store={...saved,async commitDocument(scope,slot,change){
    const action=beforeCommit;
    beforeCommit=undefined;
    if (action) await action(change);
    return saved.commitDocument(scope,slot,change);
  }};
  const data=typeof sdk.createDataReader==='function';
  const open=(storage=store)=>data?sdk.createDataReader({trust:f.trust,store:storage,api:asBytes(f.input),policy:asBytes(f.policy)}):
    sdk.createSandbox({trust:f.trust,store:storage});
  const n=f.expected.migrations_per_transfer;
  const check=(ok,label)=>{if(!ok) throw Error('Transfer mismatch: '+label);};
  const rejected=[];
  async function deny(name,op,reason) {
    try {await op();} catch(e) {
      check(reason.test(e.message),name+' ('+e.message+')');
      rejected.push(name);
      return;
    }
    throw Error('Unexpected approval: '+name);
  }
  const client=await open();
  const pack=asBytes(f.pack), pin=f.expected.pack_sha256;
  const interfaces=[asBytes(f.input),asBytes(f.next)];
  const edge={type_id:f.id,from:1,archive:asBytes(f.archive),
    policy:{package_sha256:f.expected.package_sha256,entries:{upgrade:{}}}};
  let peer;
  try {
    await client.refresh(asBytes(f.catalog));
    const ready=await client.refresh();
    check(ready.active,'offline checkpoint');
    const accept=()=>true;
    let base;
    if (data) {
      check(!client.openTransfer && !client.invoke,'data only');
      const fresh=await client.transfer(asBytes(f.base),{pin:f.basePin,roots:['local'],previous:null},r=>
        r.previous_sha256===null && r.records===1 && r.revision==='1' && r.items[0].value.value===0);
      base=fresh.document;
    } else {
      base=asBytes(f.destination);
      const local=await sdk.createSandbox({local:true});
      try {
        await deny('unsigned worker',()=>local.openTransfer(f.config,interfaces,[edge]),/signed catalog/);
      } finally {await local.close();}
      await deny('duplicate edge',()=>client.openTransfer(f.config,interfaces,[edge,edge]),/duplicate transfer edge/);
      await deny('unknown version',()=>client.openTransfer(f.config,interfaces.slice(0,1),[edge]),/destination schema/);
      const modified=structuredClone(edge);
      modified.policy.entries.upgrade.writes=['secret'];
      await deny('extra grant',()=>client.openTransfer(f.config,interfaces,[modified]),/effect-free/);
      const wrong=structuredClone(edge);
      wrong.policy.package_sha256=pin;
      await deny('wrong code pin',()=>client.openTransfer(f.config,interfaces,[wrong]),/differs from host pin/);
      const damaged=structuredClone(edge);
      damaged.archive[4]^=1;
      await deny('damaged source',()=>client.openTransfer(f.config,interfaces,[damaged]),/absent|digest/);
      const linked=await client.openTransfer(f.config,interfaces,[edge]);
      check(linked.converters===1 && linked.guest_sha256===client.info.guest_sha256,'converter admission');
      await deny('mixed workers',()=>client.open(edge.archive,edge.policy),/close the transfer/);
    }
    const baseHash=await hash(base);
    const args={pin,roots:['item-0'],previous:base};
    const call=(changes={},review=accept,input=pack)=>client.transfer(input,{...args,...changes},review);
    const preview=await client.preflightTransfer(pack,args);
    check(preview.items.length===n+1 && !('document_sha256' in preview) && !('upgraded' in preview) &&
      preview.source.release.sha256===pin && preview.previous_sha256===baseHash,'preflight');
    check(data?preview.plan===null:preview.plan.steps===n && !preview.plan.blocked.length,'initial steps');
    preview.items.length=0;
    await deny('preflight missing root',()=>client.preflightTransfer(pack,{...args,roots:['x']}),/missing record/);
    if (!data) {
      const limited=await open();
      try {
        await limited.refresh();
        await limited.openTransfer({...f.config,step_budget:n-1},interfaces,[edge]);
        const denied=await limited.preflightTransfer(pack,args);
        check(denied.plan.blocked.some(v=>/budget/.test(v)) && denied.plan.steps===n,'step budget preflight');
        await deny('step budget',()=>limited.transfer(pack,args,()=>{throw Error('review should not run');}),/step budget/);
      } finally {await limited.close();}
    }
    await deny('absent review',()=>client.transfer(pack,args),/review required/);
    await deny('missing pin',()=>call({pin:undefined}),/exact data pack pin/);
    await deny('wrong pin',()=>call({pin:f.basePin}),/pin mismatch/);
    const damaged=pack.slice();damaged[damaged.length-1]^=1;
    await deny('damaged data',()=>call({},accept,damaged),/pin mismatch|digest|absent/);
    await deny('absent root',()=>call({roots:['missing']}),/missing record/);
    await deny('empty selection',()=>call({roots:[]}),/transfer roots/);
    await deny('missing destination',()=>call({previous:undefined}),/bounded Uint8Array/);
    await deny('empty destination',()=>call({previous:new Uint8Array()}),/Empty destination/);
    const bad=base.slice();bad[0]^=1;
    await deny('bad destination',()=>call({previous:bad}),/checksum/);
    await deny('veto',()=>call({},()=>false),/declined/);
    await deny('review error',()=>call({},()=>{throw Error('host policy');}),/host policy/);
    const cancelled=new AbortController();
    cancelled.abort();
    await deny('cancel before preflight',()=>client.preflightTransfer(pack,{...args,signal:cancelled.signal}),/cancelled/);
    const abort=new AbortController();
    await deny('cancel during review',()=>call({signal:abort.signal},()=>{abort.abort();return true;}),/cancelled/);
    const start=performance.now();
    let checks=0;
    const review=async (r,bytes)=>{
      check(await hash(bytes)===r.document_sha256 && bytes.length===r.document_bytes,'proposed bytes');
      check(r.source.release.publisher===f.dataAuthor && r.source.release.sha256===pin,'origin');
      check(r.items.length===n+1 && r.records===n+2 && r.revision==='2' && r.previous_sha256===baseHash,'selection');
      check(r.items.every(i=>i.key!=='unselected' && i.key!=='local'),'leaked record');
      check(r.items.find(i=>i.key==='tag').links[0]==='item-0','cyclic link');
      if (data) {
        check(r.converters.length===0 && !r.plan && !r.upgraded.length,'unexpected migration');
      } else {
        const converter=r.converters[0];
        check(r.converters.length===1 && converter.receipt.release.publisher===f.codeAuthor &&
          converter.receipt.release.sha256===f.transport && converter.package_sha256===f.expected.package_sha256 &&
          converter.type_id===f.id && converter.entry==='upgrade' && converter.from===1,'converter');
        check(r.plan.steps===n && r.plan.decisions.tag==='preserve' && !r.plan.blocked.length,'decisions');
        check(r.upgraded.length===n && r.upgraded.every(i=>i.schema===2 && i.value.archived===false &&
          i.value.total===Number(i.key.slice(5))+1),'converted values');
        check(r.document_sha256===f.expected.published_sha256 && bytes.length===f.expected.published_bytes,'native result');
      }
      checks++;
      r.revision='0';r.items.length=0;bytes.fill(0);
      return true;
    };
    const first=await call({},review);
    const ms=performance.now()-start;
    check(first.receipt.revision==='2' && first.receipt.items.length===n+1 &&
      await hash(first.document)===first.receipt.document_sha256,'mutated preview');
    await deny('ID collision',()=>call({previous:first.document}),/collision/);
    const repeat=await call({},review);
    check(await hash(repeat.document)===first.receipt.document_sha256 && checks===2,'retained replay');
    peer=await open(other);
    await peer.refresh();
    if(!data) await peer.openTransfer(f.config,interfaces,[edge]);
    // Try the optional document store on a real database in browsers and
    // in memory on Node. Use separate connections for the browser writers.
    const slot='trial';
    const one={pin,roots:['unselected'],previous:null};
    const read=()=>client.loadDocument(slot);
    const backup=()=>client.loadDocument(slot,{backup:true});
    const create=(key=slot)=>client.transferAndSave(key,pack,one,accept);
    await deny('unnamed slot',()=>create(''),/document slot/);
    await deny('missing slot',()=>client.transferAndSave(undefined,pack,one,accept),/document slot/);
    check(await read()===null && await backup()===null,'unexpected existing save');
    const initial=await create();
    const old=initial.receipt.document_sha256;
    initial.document.fill(0);
    check(await hash(await read())===old && await backup()===null,'first document');
    await deny('existing destination',()=>create(),/Destination changed/);
    await deny('different previous',()=>client.transferAndSave(slot,pack,args,accept),/Destination changed/);
    await deny('absent previous',()=>client.transferAndSave('absent',pack,args,accept),/Destination changed/);
    const local=await read();
    const extend={...args,previous:local};
    const save=(edit={},approve=accept)=>client.transferAndSave(slot,pack,{...extend,...edit},approve);
    await deny('decline before save',()=>save({},()=>false),/declined/);
    const controller=new AbortController();
    beforeCommit=()=>controller.abort();
    await deny('cancel at write',()=>save({signal:controller.signal}),/cancelled/);
    beforeCommit=change=>{change.guard=()=>{throw Error('denied at transaction');};};
    await deny('late transaction abort',()=>save(),/denied at transaction/);
    check(await hash(await read())===old && await backup()===null,'rejected write changed the save');
    const frozen=await create('frozen');
    check(await hash(frozen.document)===old,'independent slot');
    // Synchronize reviews so neither worker sees the other's result.
    let reviews=0, release;
    const both=new Promise(ok=>{release=ok;});
    const rendezvous=async(r,bytes)=>{
      bytes.fill(0);
      r.items.length=0;
      if (++reviews===2) release();
      let timeout;
      try {
        await Promise.race([both, new Promise((_,fail)=>{
          timeout=setTimeout(()=>fail(Error('Timed out waiting for the other writer')),15000);
        })]);
      } finally {clearTimeout(timeout);}
      return true;
    };
    const race=await Promise.allSettled([
      save({},rendezvous),peer.transferAndSave(slot,pack,extend,rendezvous),
    ]);
    const winners=race.filter(r=>r.status==='fulfilled');
    const losers=race.filter(r=>r.status==='rejected');
    check(winners.length===1 && losers.length===1 && /Destination changed/.test(losers[0].reason.message),'one writer');
    const committed=winners[0].value.receipt.document_sha256;
    check(await hash(await read())===committed && await hash(await backup())===old,'committed save and recovery');
    local.fill(0);
    (await read()).fill(0);
    check(await hash(await peer.loadDocument(slot))===committed &&
      await hash(await peer.loadDocument(slot,{backup:true}))===old,'aliasing on load');
    if(browser){
      const reopened=sdk.indexedDBCheckpoints(name);
      const probe=await open(reopened);
      try {
        check(await hash(await probe.loadDocument(slot))===committed &&
          await hash(await probe.loadDocument(slot,{backup:true}))===old,'reopen');
      } finally {await probe.close();await reopened.close();}
    }
    // Commit a revocation between the last admission and the actual
    // database write. Only the store can reject this race.
    beforeCommit=async()=>{
      const revoker=await open(other);
      try {
        await deny('refresh during review',()=>peer.transfer(pack,args,async()=>{
          await revoker.refresh(asBytes(f.dataRevoked));
          return true;
        }),/checkpoint changed/i);
      } finally {await revoker.close();}
    };
    const after=await client.loadDocument('frozen');
    await deny('revoked at write',()=>client.transferAndSave('frozen',pack,{...args,previous:after},accept),
      /checkpoint changed before saving/i);
    check(await hash(await client.loadDocument('frozen'))===old,'revoked publication');
    await deny('stale checkpoint',()=>call(),/checkpoint changed/i);
    await client.refresh();
    await deny('revoked data',()=>call(),/revoked|blocked/i);
    await deny('revoked preflight',()=>client.preflightTransfer(pack,args),/revoked|blocked/i);
    if(!data){
      const latest=await client.refresh(asBytes(f.codeRevoked));
      check(!latest.active,'converter still active');
      await deny('revoked converter',()=>call(),/revoked|blocked/i);
    }
    check(await hash(base)===baseHash && await hash(pack)===pin,'mutated input');
    return {
      ...(data?{destination:btoa(String.fromCharCode(...base))}:{guest_sha256:client.info.guest_sha256}),
      previous_sha256:baseHash,document_sha256:first.receipt.document_sha256,
      published_bytes:first.document.length,records:first.receipt.records,approved:checks,
      storage:{kind:browser?'IndexedDB':'memory',writers:race.length,commits:winners.length,
        document_sha256:committed,previous_sha256:old,revoked_preserved:await hash(await client.loadDocument('frozen'))},
      first_transfer_ms:ms,rejected,
    };
  } finally {
    await client.close();
    if(peer) await peer.close();
    if(browser){await saved.close();await other.close();}
  }
}

async function run(profile,f) {
  const dir=resolve(root,profile);
  const manifest=JSON.parse(readFileSync(join(dir,'ink-sandbox.json')));
  assert.equal(manifest.data_only,profile==='data');
  for (const [name,digest] of Object.entries(manifest.files)) {
    assert.equal(sha(readFileSync(join(dir,name))),digest);
  }
  const engine=values.browser;
  if (engine) return inBrowser(engine,dir,manifest.entry,exercise,f);
  return {engine:'node',version:process.version,
    ...await exercise({moduleURL:pathToFileURL(join(dir,manifest.entry)).href,fixture:f})};
}
const f=publicFixture(binary,expected);
const {destination,...reader}=await run('data',f);
const executable=await run('executable',{...f,destination});
assert.equal(executable.document_sha256,expected.published_sha256);
assert.equal(executable.previous_sha256,reader.previous_sha256);
console.log(JSON.stringify({format:'ink-transfer-conformance-v1',reader,executable}));
