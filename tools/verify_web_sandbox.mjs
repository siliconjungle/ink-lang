// Native ↔ worker conformance. Private test keys are temporary and never served.
// With --browser, only the trusted SDK files are exposed on loopback.
import assert from 'node:assert/strict';
import {execFileSync, spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {inBrowser} from './web_worker_fixture.mjs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
const [binary,dir,...args] = process.argv.slice(2);
if (!dir || ![0,2].includes(args.length) || args.length && args[0]!=='--browser') {
  throw Error('usage: node tools/verify_web_sandbox.mjs INK WORKER_DIRECTORY [--browser chromium|firefox|webkit]');
}
const tmp = mkdtempSync(join(tmpdir(),'ink-browser-sandbox-'));
const file = name => join(tmp,name);
const sdk = resolve(dir);
const ink = (...args) => execFileSync(resolve(binary),args,{encoding:'utf8',timeout:90000}).trim();
const json = path => JSON.parse(readFileSync(path));
const digest = bytes => createHash('sha256').update(bytes).digest('hex');
function fieldBindings(usePick=false) {
  const name = usePick ? 'mosaic-pick' : 'mosaic';
  return ['--bind','1',file('fill.inkpkg'),'examples/packages/fill/host-policy.json',
    '--bind','2',file(name+'.inkpkg'),'examples/packages/'+name+'/host-policy.json'];
}
function fixture() {
  const counter = 'examples/packages/counter';
  const archive = file('counter.inkpkg');
  const key = file('publisher'), root = file('operator'), registry = file('origin');
  const auth = ['--root',root];
  ink('package','pack',counter,'-o',archive);
  const status = JSON.parse(ink('sandbox','status'));
  assert.equal(status.available,true);
  const policy = join(counter,'host-policy.json'), calls = join(counter,'calls.json');
  const native = JSON.parse(ink('sandbox','run',archive,policy,calls,'--state',file('expected.json')));
  ink('registry','keygen',root);
  const publisher = ink('registry','keygen',key);
  ink('registry','init',registry,'--id','org.example.community',...auth,'-o',file('trust'));
  ink('registry','grant',registry,'sample.counter',publisher,...auth);
  ink('registry','sign',archive,'--key',key,'-o',file('proof'));
  ink('registry','publish',registry,archive,'--signature',file('proof'),...auth);
  const fill = 'examples/packages/fill', algorithm = file('fill.inkpkg');
  ink('package','pack',fill,'-o',algorithm);
  ink('registry','grant',registry,'sample.fill',publisher,...auth);
  ink('registry','sign',algorithm,'--key',key,'-o',file('generator-proof'));
  ink('registry','publish',registry,algorithm,'--signature',file('generator-proof'),...auth);
  const [sample] = json(join(fill, 'calls.json'));
  const rows = [{key:7,words:[29,0,4294967295]}];
  const queries = Array.from({length:12},(_,x)=>({
    entry:'generate',arguments:[{...sample.arguments[0],x,ports:[{rows:x===3?rows:[]}]}],
  }));
  writeFileSync(file('queries'),JSON.stringify(queries));
  const answers = JSON.parse(ink('sandbox','run',algorithm,join(fill,'host-policy.json'),file('queries')));
  assert.deepEqual(answers.observations[3].result,rows);
  const generator = {archive:[...readFileSync(algorithm)],queries,answers,policy:json(join(fill,'host-policy.json'))};
  const draw = 'examples/packages/draw', drawArchive = file('draw.inkpkg');
  const drawKey = file('second-publisher');
  const drawPublisher = ink('registry','keygen',drawKey);
  ink('package','pack',draw,'-o',drawArchive);
  ink('registry','grant',registry,'sample.draw',drawPublisher,...auth);
  ink('registry','sign',drawArchive,'--key',drawKey,'-o',file('draw-proof'));
  ink('registry','publish',registry,drawArchive,'--signature',file('draw-proof'),...auth);
  const plan='examples/composition/plan.json', inputs='examples/composition/inputs.json';
  ink('package','api',archive,'-o',file('total.inki'));
  ink('package','api',drawArchive,'-o',file('sample.inki'));
  const preview=JSON.parse(ink('sandbox','plan',plan,'--api','total',file('total.inki'),
      '--api','sample',file('sample.inki'),'--pin',file('linked.json')));
  const graphRun=JSON.parse(ink('sandbox','compose',file('linked.json'),'--bind','sample',drawArchive,
      join(draw,'host-policy.json'),'--bind','total',archive,policy,'--input',inputs,'--state',file('graph.save')));
  const graph={plan:json(file('linked.json')),inputs:json(inputs),expected:[...readFileSync(file('graph.save'))],
    preview,sourcePlan:json(plan),apis:['total','sample'].map(id=>({id,api:[...readFileSync(file(id+'.inki'))]})),
    archive:[...readFileSync(drawArchive)],policy:json(join(draw,'host-policy.json')),
    publisher:drawPublisher,native:graphRun};
  // The two field layers have independent signers. Hold the plan, policies,
  // archive paths and checkpoint digest outside both packages.
  const mosaic = 'examples/packages/mosaic', pattern = file('mosaic.inkpkg');
  ink('package','pack',mosaic,'-o',pattern);
  ink('registry','grant',registry,'sample.mosaic',drawPublisher,...auth);
  ink('registry','sign',pattern,'--key',drawKey,'-o',file('mosaic-proof'));
  ink('registry','publish',registry,pattern,'--signature',file('mosaic-proof'),...auth);
  const faster = 'examples/packages/mosaic-pick', pick = file('mosaic-pick.inkpkg');
  ink('package','pack',faster,'-o',pick);
  ink('package','api',pattern,'-o',file('original.inki'));
  ink('package','api',pick,'-o',file('faster.inki'));
  const api = JSON.parse(ink('package','compare',file('original.inki'),file('faster.inki')));
  assert.deepEqual(api,{compatible:true,breaking:[],added:[]});
  ink('registry','sign',pick,'--key',drawKey,'-o',file('pick-proof'));
  ink('registry','publish',registry,pick,'--signature',file('pick-proof'),...auth);
  const start = 'examples/regions/start.json', edit = 'examples/regions/edit.json';
  const access = ['--trust',file('trust'),'--cache',file('field-cache'),'--source',registry];
  const bindings = fieldBindings();
  const first = JSON.parse(ink('sandbox','generate',start,...bindings,'--budget','21',
    '--save',file('paused'),...access));
  assert.equal(first.status,'pending');
  assert.equal(first.output,null);
  assert.equal(first.provenance[1].release.publisher,publisher);
  assert.equal(first.provenance[2].release.publisher,drawPublisher);
  const complete = JSON.parse(ink('sandbox','generate',start,...bindings,'--workers','2',
    '--save',file('complete'),...access));
  const edited = JSON.parse(ink('sandbox','generate',edit,...bindings,'--resume',file('complete'),
    complete.checkpoint_sha256,'--save',file('edited'),...access));
  const rebuilt = JSON.parse(ink('sandbox','generate',start,...fieldBindings(true),
    '--save',file('rebuilt'),...access));
  assert.deepEqual(rebuilt.output,complete.output);
  assert.notEqual(rebuilt.graph_sha256,complete.graph_sha256);
  assert.notEqual(rebuilt.checkpoint_sha256,complete.checkpoint_sha256);
  const field = {start:json(start),edit:json(edit),first,complete,edited,
    pick:{archive:[...readFileSync(pick)],policy:json(join(faster,'host-policy.json')),
      sha256:digest(readFileSync(pick)),expected:[...readFileSync(file('rebuilt'))]},
    archive:[...readFileSync(pattern)],policy:json(join(mosaic,'host-policy.json')),
    paused:[...readFileSync(file('paused'))],expected:[...readFileSync(file('complete'))],
    expectedEdit:[...readFileSync(file('edited'))]};
  const catalog = [...readFileSync(join(registry,'catalog.json'))];
  ink('registry','revoke',registry,'publisher',publisher,...auth);
  const revoked = [...readFileSync(join(registry,'catalog.json'))];
  const denied = spawnSync(resolve(binary),['sandbox','generate',start,...bindings,
    '--resume',file('paused'),first.checkpoint_sha256,...access],{encoding:'utf8',timeout:30000});
  assert.notEqual(denied.status,0);
  assert.equal(denied.stdout,'');
  assert.match(denied.stderr,/revoked/);
  writeFileSync(file('trust-catalog'),Uint8Array.from(revoked));
  const successor = ink('registry','keygen',file('successor'));
  ink('registry','rotate',registry,...auth,'--new-root',file('successor'),'-o',file('rotation'));
  const rotation = [...readFileSync(file('rotation'))];
  ink('registry','renew',registry,'--root',file('successor'));
  const head = [...readFileSync(join(registry,'catalog.json'))];
  ink('registry','refresh',file('trust-catalog'),'--trust',file('trust'),'--cache',file('cache'));
  ink('registry','adopt',file('rotation'),'--trust',file('trust'),'--cache',file('cache'),
    '--head',join(registry,'catalog.json'),'-o',file('updated'));
  const updated=json(file('updated'));
  assert.equal(updated.authority,successor);
  return {generator,field,graph,archive:[...readFileSync(archive)],policy:json(policy),calls:json(calls),
    trust:json(file('trust')),catalog,revoked,rotation,head,updated,
    guest:status.guest_sha256,publisher,native,expected:[...readFileSync(file('expected.json'))]};
}

async function exercise({moduleURL, fixture:f}) {
  const {createSandbox,createSandboxPool,memoryCheckpoints,indexedDBCheckpoints} = await import(moduleURL);
  const browser = typeof indexedDB !== 'undefined';
  const store = browser ? indexedDBCheckpoints('ink-checkpoint-test') : memoryCheckpoints();
  const assert = (value,message) => { if (!value) throw Error(message); };
  // Diagnostic object key order is incidental. Keep arrays in protocol
  // order and compare the actual committed save as unmodified bytes below.
  const stable=value=>JSON.stringify(value,(_,v)=>v && typeof v==='object' && !Array.isArray(v)
    ? Object.fromEntries(Object.keys(v).sort().map(k=>[k,v[k]])) : v);
  const sameBytes = (a,b) => a.length===b.length && a.every((x,i)=>x===b[i]);
  const fails = async (fn,pattern) => {
    try { await fn(); } catch (e) { if (!pattern.test(String(e))) throw e; return; }
    throw Error('Expected failure matching '+pattern);
  };
  const sessions = [];
  async function launch(options) {
    const session = await createSandbox(options);
    sessions.push(session);
    return session;
  }
  const archive = new Uint8Array(f.archive), catalog = new Uint8Array(f.catalog);
  const revoked = new Uint8Array(f.revoked);
  const start = performance.now();
  try {
    await fails(()=>createSandbox(), /local preview/);
    await fails(()=>createSandbox({trust:f.trust}), /checkpoint store/);
    const session = await launch({trust:f.trust,store});
    const initialized = performance.now();
    assert(session.info.guest_sha256===f.guest, 'Worker and native compiler digests differ');
    await fails(()=>session.inspect(archive),/Refresh/);
    const approved = await session.refresh(catalog);
    assert(approved.active, 'catalog inactive');
    const altered = archive.slice(); altered[altered.length-1]^=1;
    await fails(()=>session.inspect(altered), /absent/);
    const inspected = await session.inspect(archive);
    assert(inspected.provenance.release.publisher===f.publisher,'publisher identity');
    assert(inspected.report.package_sha256===f.policy.package_sha256,'content pin');
    const opened = await session.open(archive,f.policy);
    assert(opened.version===0,'unexpected initial version');
    const ready = performance.now();
    for (const [i,call] of f.calls.entries()) {
      const outcome = await session.invoke(call.entry,call.arguments, async preview=>{
        assert(preview.committed===f.native.observations[i].committed,'preview changed commit flag');
        // An untrusted UI mutating its copy must never affect committed data.
        if(preview.events.length)preview.events[0].value={value:999};
        return true;
      });
      const observation=f.native.observations[i];
      for(const key of ['result','committed','events','version']){
        assert(stable(outcome[key])===stable(observation[key]),'native/worker '+key+' mismatch');
      }
      assert(outcome.usage.fuel===f.native.usage[i].fuel,'instruction budget differs');
    }
    const save = await session.save();
    assert(sameBytes(save,f.expected),'exact native and worker saves differ');
    await fails(()=>session.invoke('add',[1],false), /validation function/);
    await fails(()=>session.invoke('add',[2 ** 55]), /BigInt/);
    assert(sameBytes(await session.save(),save),'invalid request changed state');
    await fails(()=>session.invoke('add',[1],async()=>{
      await fails(()=>session.invoke('clamp',[2]), /pending/);
      return false;
    }), /declined/);
    assert(sameBytes(await session.save(),save),'declined action changed state');
    assert((await session.status()).faults===1,'rejection accounting');
    const timings=[];
    for(let i=0;i<36;i++){
      const t=performance.now();
      const out=await session.invoke('clamp',[100+i]);
      if(i>=4)timings.push(performance.now()-t);
      assert(out.result===100,'unexpected clamp');
    }
    timings.sort((a,b)=>a-b);
    const corrupt=await launch({trust:f.trust,store:{
      ...store,async load(scope){return {...await store.load(scope),signature:'mismatch'};},
    }});
    await fails(()=>corrupt.refresh(),/inconsistent catalog checkpoint/);
    await fails(()=>corrupt.inspect(archive),/Refresh/);
    corrupt.close();
    const gen=await launch({trust:f.trust,store});
    const {archive:source,policy:plan,queries,answers}=f.generator;
    await gen.refresh();
    const loaded=await gen.open(Uint8Array.from(source),plan);
    assert(loaded.provenance.release.publisher===f.publisher,'generator signer');
    const generate=[];
    for(const [i,q] of queries.entries()){
      const t=performance.now();
      const reply=await gen.invoke(q.entry,q.arguments,o=>!o.committed && !o.events.length && o.result.length===1);
      generate.push(performance.now()-t);
      assert(stable(reply.result)===stable(answers.observations[i].result),'generator output '+i);
      assert(reply.usage.fuel===answers.usage[i].fuel,'generator cost '+i);
    }
    assert((await gen.status()).version===0,'pure generator changed state');
    gen.close();
    generate.sort((a,b)=>a-b);
    const region = await launch({trust:f.trust,store,timeoutMs:90000});
    await region.refresh();
    const fieldMembers = [{layer:1,archive:Uint8Array.from(source),policy:plan},
      {layer:2,archive:Uint8Array.from(f.field.archive),policy:f.field.policy}];
    await fails(()=>region.openField(f.field.start,[fieldMembers[0],fieldMembers[0]]),/duplicate/);
    await fails(()=>region.openField(f.field.start,[fieldMembers[0],{...fieldMembers[1],archive:altered}]),/absent/);
    const linked = await region.openField(f.field.start,fieldMembers);
    assert(linked.provenance[1].release.publisher===f.publisher &&
      linked.provenance[2].release.publisher===f.graph.publisher, 'field publishers');
    await fails(()=>region.open(archive,f.policy),/close the field/);
    const resume = Uint8Array.from(f.field.paused), sha256=f.field.first.checkpoint_sha256;
    await fails(()=>region.generate(f.field.start,{resume}),/trusted digest/);
    await fails(()=>region.generate(f.field.start,{budget:257}),/budget/);
    await fails(()=>region.generate(f.field.start,{resume,sha256:'0'.repeat(64)}),/digest/);
    await fails(()=>region.generate(f.field.edit,{resume,sha256}),/pending/);
    await fails(()=>region.generate({...f.field.start,seed:3},{resume,sha256}),/plan changed/);
    const tField = performance.now();
    const paused = await region.generate(f.field.start,{budget:21});
    assert(paused.receipt.output===null && paused.receipt.status==='pending' &&
      sameBytes(paused.checkpoint,resume),'different speculative checkpoint');
    const done = await region.generate(f.field.start,{resume,sha256});
    assert(done.receipt.status==='complete' && done.receipt.evaluated===31 &&
      sameBytes(done.checkpoint,f.field.expected) &&
      stable(done.receipt.output)===stable(f.field.complete.output),'native to web field');
    const delta = await region.generate(f.field.edit,{resume:done.checkpoint,
      sha256:f.field.complete.checkpoint_sha256});
    assert(sameBytes(delta.checkpoint,f.field.expectedEdit) && delta.receipt.evaluated===4 &&
      stable(delta.receipt.output)===stable(f.field.edited.output),'web field edit');
    const fieldMs = performance.now()-tField;
    // Compatible public types do not grant access to an older algorithm's
    // pending or completed state. Rebuild from the host's plan and pins.
    const upgraded = await launch({trust:f.trust,store,timeoutMs:90000});
    await upgraded.refresh();
    const next = await upgraded.openField(f.field.start,[fieldMembers[0],{
      layer:2,archive:Uint8Array.from(f.field.pick.archive),policy:f.field.pick.policy}]);
    const release = next.provenance[2].release;
    assert(release.publisher===f.graph.publisher && release.package.version==='1.1.0' &&
      release.sha256===f.field.pick.sha256,'unexpected field upgrade');
    await fails(()=>upgraded.generate(f.field.start,{resume,sha256}),/graph changed/);
    await fails(()=>upgraded.generate(f.field.start,{resume:done.checkpoint,
      sha256:f.field.complete.checkpoint_sha256}),/graph changed/);
    const fresh = await upgraded.generate(f.field.start);
    assert(sameBytes(fresh.checkpoint,f.field.pick.expected) &&
      stable(fresh.receipt.output)===stable(done.receipt.output),'rebuilt field differs');
    const changed = await upgraded.generate(f.field.edit,{resume:fresh.checkpoint,
      sha256:fresh.receipt.checkpoint_sha256});
    assert(stable(changed.receipt.output)===stable(delta.receipt.output) &&
      changed.receipt.evaluated===4,'upgraded edit differs');
    upgraded.close();
    const graph=await launch({trust:f.trust,store});
    const publicFiles=f.graph.apis.map(({id,api})=>({id,api:Uint8Array.from(api)}));
    const preflight=await graph.plan(f.graph.sourcePlan,publicFiles);
    assert(stable(preflight)===stable(f.graph.preview),'interface preview diverged from native');
    const members=[{id:'sample',archive:Uint8Array.from(f.graph.archive),policy:f.graph.policy},
                   {id:'total',archive,policy:f.policy}];
    await graph.refresh();
    await fails(()=>graph.compose(f.graph.plan,members,{budget:{stages:1}}),/number|limit/);
    const rewired=structuredClone(f.graph.plan);
    rewired.outputs.push('sample');
    await fails(()=>graph.compose(rewired,members),/pin changed/);
    const link=await graph.compose(f.graph.plan,members);
    assert(link.description.interface_sha256===preflight.interface_sha256,'runtime link diverged from reviewed contract');
    assert(link.provenance.sample.release.publisher===f.graph.publisher &&
           link.provenance.total.release.publisher===f.publisher,'composition publisher mismatch');
    assert(link.description.plan_sha256===f.graph.native.plan_sha256,'different link identity');
    await fails(()=>graph.open(archive,f.policy),/one package/);
    const step=await graph.step(f.graph.inputs,async calls=>{
      assert(calls.sample.result===calls.total.result.value,'unlinked records');
      calls.total.result.value=999;
      return true;
    });
    assert(stable(step.outputs)===stable(f.graph.native.receipt.outputs),'preview affected receipt');
    assert(stable(step.stages.total.events)===stable(f.graph.native.receipt.stages.total.events),'event mismatch');
    const graphSave=await graph.save();
    assert(sameBytes(graphSave,f.graph.expected),'exact graph checkpoint differs across hosts');
    await fails(()=>graph.step(f.graph.inputs,()=>false),/declined/);
    assert(sameBytes(await graph.save(),graphSave),'declined graph changed checkpoint');
    graph.close();
    const resumed=await launch({trust:f.trust,store});
    await resumed.refresh();
    await resumed.compose(f.graph.plan,[...members].reverse(),{save:graphSave});
    assert((await resumed.pending('total')).length===1,'graph lost pending event');
    await resumed.acknowledge(1,0,'total');
    await resumed.disable('sample');
    await fails(()=>resumed.step(f.graph.inputs),/disabled/);
    await resumed.recover('sample');
    assert((await resumed.step(f.graph.inputs)).outputs.total.value===2*step.outputs.total.value,
           'reopened composition did not continue from the last accepted state');
    const continued=await resumed.save();
    const restore=await launch({trust:f.trust,store});
    await restore.refresh();
    await restore.open(archive,f.policy,save);
    assert((await restore.pending()).length===2,'outbox lost on restore');
    await restore.acknowledge(1,0);
    assert((await restore.pending()).length===1,'acknowledgement cursor');
    assert((await restore.invoke('add',[2])).result.value===13,'snapshot continuation');
    // Another tab learns about a revoked publisher while this action is held
    // for review. The original host must recheck the shared checkpoint.
    await fails(()=>resumed.step(f.graph.inputs,async()=>{
      await fails(()=>session.invoke('add',[2],async()=>{
        const result=await restore.refresh(revoked);
        assert(!result.active && (await restore.status()).disabled,'live revoke');
        return true;
      }), /checkpoint changed/);
      return true;
    }),/checkpoint changed/);
    assert(sameBytes(await resumed.save(),continued),'catalog change published a graph proposal');
    assert(!(await resumed.refresh()).active,'revoked composition active');
    await fails(()=>region.generate(f.field.start,{resume,sha256}),/checkpoint changed/);
    assert(!(await region.refresh()).active,'revoked field active');
    await fails(()=>region.generate(f.field.start,{resume,sha256}),/revoked|blocked/);
    region.close();
    assert((await resumed.status('total')).disabled && (await resumed.status('sample')).disabled,
      'revocation must suspend entire plan');
    await fails(()=>resumed.recover('sample'),/revoked|blocked/);
    resumed.close();
    assert(sameBytes(await session.save(),save),'race with revocation published a proposal');
    await fails(()=>session.refresh(catalog),/rollback/);
    assert(!(await session.refresh()).active,'revoked checkpoint ignored offline');
    await fails(()=>session.recover(),/revoked|blocked/);
    await fails(()=>session.invoke('clamp',[1]),/revoked|blocked/);
    assert(sameBytes(await session.save(),save),'revocation discarded the accepted state');
    restore.close();session.close();
    const requireBytes=await launch({trust:{...f.trust,max_offline_age_seconds:0},store});
    await fails(()=>requireBytes.refresh(),/offline reuse disabled/);
    await requireBytes.refresh(revoked);
    const newerClock=await launch({trust:f.trust,store:{
      ...store,async load(scope){return {...await store.load(scope),observed:Math.floor(Date.now()/1000)+86400};},
    }});
    await fails(()=>newerClock.refresh(),/clock moved backwards/);
    newerClock.close();
    const rollover=await launch({trust:f.trust,store});
    await rollover.refresh();
    const rotation=Uint8Array.from(f.rotation), latest=Uint8Array.from(f.head);
    const broken=JSON.parse(new TextDecoder().decode(rotation));
    broken.authorization=broken.previous_signature;
    await fails(()=>rollover.rotate(new TextEncoder().encode(JSON.stringify(broken))),/invalid Ed25519 signature/);
    await fails(()=>rollover.inspect(archive),/Refresh/);
    const updated=await rollover.rotate(rotation,latest);
    assert(rollover.closed && stable(updated)===stable(f.updated),'rotation differs from native trust');
    await fails(()=>requireBytes.inspect(archive),/checkpoint changed/);
    requireBytes.close();
    const retry=await launch({trust:f.trust,store});
    await fails(()=>retry.refresh(),/pinned scope/);
    assert(stable(await retry.rotate(rotation,latest))===stable(updated),'rotation retry lost checkpoint');
    const rotated=await launch({trust:updated,store});
    await rotated.refresh();
    await fails(()=>rotated.inspect(archive),/revoked/);
    await fails(()=>rotated.refresh(catalog),/pinned scope/);
    rotated.close();
    await fails(()=>createSandboxPool({total:{byte:1}}),/Invalid/);
    const pool = createSandboxPool({total:{workers:3,memoryBytes:1024*1024*1024,starts:4},
      perPrincipal:{workers:1,starts:2,exchanges:6}});
    const spawn = async id => {
      const w = await pool.spawn(id,{local:true});
      sessions.push(w);
      return w;
    };
    const [a,b]=await Promise.all([spawn(1),spawn(2)]);
    await fails(()=>spawn(1),/capacity/);
    await fails(()=>spawn(3),/capacity/);
    assert(pool.remaining(1).total.memoryBytes===0,'shared memory overcommit');
    await a.open(archive,f.policy);
    const first=await a.save();
    await a.close();
    assert(pool.remaining(1).principal.exchanges===2,'returned spent exchanges');
    const again=await spawn(1);
    await fails(()=>again.open(archive,f.policy,first),/exchange/);
    await again.close();
    assert(again.closed && pool.remaining(1).principal.starts===0,'failed exchange returned a launch');
    await fails(()=>spawn(1),/capacity/);
    await b.open(archive,f.policy);
    assert(sameBytes(first,await b.save()),'peer state isolation');
    await b.close();
    const remaining=pool.remaining(1);
    assert(remaining.total.workers===3 && remaining.total.starts===1 &&
      remaining.total.memoryBytes===1024*1024*1024 && remaining.total.trafficBytes<1024*1024*1024,'pool accounting');
    const tight=createSandboxPool({total:{trafficBytes:48}});
    await fails(()=>tight.spawn(1,{local:true}),/traffic|response limit/);
    const local=await launch({local:true});
    await fails(()=>local.refresh(catalog), /Local preview/);
    await local.open(archive,{...f.policy,limits:{call_fuel:100,disable_after:1}});
    await fails(()=>local.invoke('add',[1]),/fuel/);
    const state=await local.status();
    assert(state.disabled && state.version===0,'fuel failure did not disable');
    await local.recover();
    assert(!(await local.status()).disabled,'recovery failed');
    await local.disable();
    await fails(()=>local.invoke('clamp',[1]),/disabled/);
    local.close();
    await fails(()=>local.status(),/Closed/);
    return {init_ms:initialized-start, admission_inspection_open_ms:ready-initialized,
      p50_ms:timings[16],p95_ms:timings[30],rounds:timings.length,
      exact_save:save.length,exact_graph_save:graphSave.length,interface_preview:true,graph_revoke:true,guest:f.guest,revoked:true,rollback:true,limited:true,
      fieldBytes:[...done.checkpoint],field_ms:fieldMs,field_resume:true,field_revoke:true,
      exact_field_save:done.checkpoint.length,field_edit_cells:delta.receipt.evaluated,
      field_upgrade:release.package.version,cross_version_denials:2,field_rebuild:true,
      generator_cells:generate.length,generator_p50_ms:generate[6],preserved_authored_cell:true,
      rotated:true,offline_age:true,clock_rollback:true,shared_quota:true,
      checkpoints:browser?'indexeddb':'memory'};
  } finally {
    for(const s of sessions)s.close();
    await store.close?.();
  }
}


try {
  const f=fixture();
  if (!args.length) {
    for (const name of ['sandbox.mjs','channel.mjs','worker.mjs','identity.mjs','checkpoints.mjs']) {
      copyFileSync(join(sdk,name),file(name));
    }
    // A minimal valid Wasm module is still the wrong trusted interpreter.
    writeFileSync(file('ink-sandbox.wasm'),Buffer.from('0061736d01000000','hex'));
    const bad = await import(pathToFileURL(file('sandbox.mjs')).href);
    await assert.rejects(bad.createSandbox({local:true}),/runtime digest differs/);
  }
  const outcome=args.length ? await inBrowser(args[1], sdk, 'sandbox.mjs', exercise, f) :
    {engine:'node',version:process.version,...await exercise({moduleURL:pathToFileURL(join(sdk,'sandbox.mjs')).href,fixture:f})};
  // Import only the bytes that already matched the independently generated
  // CLI checkpoint and its trusted hash. The temporary catalog is now revoked,
  // so exercise explicit unsigned local author mode for the return trip.
  const {fieldBytes,...summary}=outcome;
  assert.equal(digest(Buffer.from(fieldBytes)), f.field.complete.checkpoint_sha256);
  writeFileSync(file('from-worker'),Buffer.from(fieldBytes));
  const delta=JSON.parse(ink('sandbox','generate','examples/regions/edit.json',...fieldBindings(),
    '--resume',file('from-worker'),f.field.complete.checkpoint_sha256,'--save',file('returned')));
  assert.deepEqual(delta.output,f.field.edited.output);
  assert.deepEqual(readFileSync(file('returned')),Buffer.from(f.field.expectedEdit));
  console.log(JSON.stringify({...summary,field_return:true,snapshot_sha256:digest(Buffer.from(f.expected))}));
} finally {
  rmSync(tmp,{recursive:true,force:true});
}
