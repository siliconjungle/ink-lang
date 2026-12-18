// Trusted local example only. No registry, remote code, or user data.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {readFileSync, writeFileSync, mkdtempSync, rmSync} from 'node:fs';
import {join,resolve,dirname} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath,pathToFileURL} from 'node:url';

const [exe, sdk, variant, length = '128', flag] = process.argv.slice(2);
const distance = Number(length);
if (!exe || !sdk || !['pick','ranking'].includes(variant) ||
    !Number.isSafeInteger(distance) || distance<4 || distance>10000 ||
    (flag && flag!=='--isolated') || process.argv.length>7) {
  throw Error('usage: node walk.mjs INK EXECUTABLE_SDK pick|ranking [DISTANCE [--isolated]]');
}
const binary = resolve(exe);
const root = resolve(dirname(fileURLToPath(import.meta.url)), '../../..');
const local = (...args) => join(root, ...args);
const json = (...args) => JSON.parse(readFileSync(local(...args)));
const digest = bytes => createHash('sha256').update(bytes).digest('hex');
const {createSandbox} = await import(pathToFileURL(resolve(sdk,'sandbox.mjs')));
const plan = json('examples/regions/start.json');
const status = JSON.parse(execFileSync(binary,['sandbox','status'],{cwd:root,timeout:120000}));
assert(status.available);
const names = ['fill',variant==='pick'?'mosaic-pick':'mosaic'];
const compareNative = flag==='--isolated';
const workspace = mkdtempSync(join(tmpdir(),'ink-walk-'));
const members = [];
let seq = 0, nativeChecks = 0;
function checkFresh(request, result) {
  const id = String(++seq);
  const path = join(workspace,id+'.json'), data = join(workspace,id+'.field');
  writeFileSync(path, JSON.stringify(request), {flag:'wx'});
  const bindings = names.flatMap((n,i) => ['--bind',String(i+1),join(workspace,n+'.inkpkg'),
    local('examples/packages',n,'host-policy.json')]);
  const report = JSON.parse(execFileSync(binary,['sandbox','generate',path,...bindings,
    '--isolated','--workers','2','--save',data],{cwd:root,timeout:120000}));
  assert(report.isolated);
  assert.equal(report.evaluated,31);
  assert.equal(report.checkpoint_sha256,result.receipt.checkpoint_sha256);
  assert.deepEqual(readFileSync(data),Buffer.from(result.checkpoint));
  nativeChecks++;
}

// Independent, unsigned arithmetic for random sequence 1 and the four scores.
function mix(x) {
  let a = Math.imul(x ^ (x>>>16),2246822507);
  let b = Math.imul(a ^ (a>>>13),3266489909);
  return (b ^ (b>>>16))>>>0;
}
const word = (seed,c) => mix(seed+Math.imul(2654435769,c+1));
let hash = 2166136261 ^ mix(plan.seed);
for (const byte of Buffer.from('fill')) hash = Math.imul(hash^byte,16777619);
const stream = mix(hash);
function fill(x,y,z) {
  if (x===0 && y===0 && z===0) return 77;
  const key = word(word(word(word(stream,x),y),z),0);
  for (let i=0; i<64; i++) {
    const raw = word(key,i);
    if (raw < 2**32%100) continue;
    const draw = raw%100;
    return draw<50?0:draw<80?1:draw<95?2:3;
  }
  throw Error('exhausted reference draw');
}
function mosaic(x,y,z) {
  const preferred = fill(x,y,z), left = fill(x-1,y,z), up = fill(x,y-1,z);
  if (preferred===77) return 77;
  let best = -1, answer;
  for (let i=0; i<4; i++) {
    if (i===0 && x===1 && y===0 && z===0) continue;
    const score = 3*(i===preferred)+2*(i===left)+2*(i===up);
    if (score>best) { best=score; answer=i; }
  }
  return answer;
}
const index = id => [id.address.layer,...id.address.cell,id.key].join('/');
const sizes = [], moveMs = [];
let previous = new Map(), evictions = 0, rowChecks = 0, pauses = 0, calls = 0;
let cells = 0, noops = 0, rejected = 0, pendingMax = 0;
const history = createHash('sha256');
const outputs = createHash('sha256');
function inspect(request, result, expectedWork) {
  const report = result.receipt;
  assert.equal(report.status,'complete');
  assert.equal(report.guest_sha256,status.guest_sha256);
  assert.equal(digest(result.checkpoint),report.checkpoint_sha256);
  assert.equal(report.evaluated,expectedWork);
  const next = new Map();
  for (const {low:[x,y,z],high} of request.demand) {
    for (let i=x;i<=high[0];i++) for (let j=y;j<=high[1];j++) {
      for (const [layer,a,b] of [[1,i,j],[1,i-1,j],[1,i,j-1],[2,i,j]]) {
        const value = layer===1 ? fill(a,b,z) : mosaic(a,b,z);
        next.set([layer,a,b,z,value===77?17:1].join('/'),value);
      }
    }
  }
  assert.equal(report.demanded,next.size);
  assert.equal(report.output.rows.length,next.size);
  const seen = new Set();
  for (const row of report.output.rows) {
    const key = index(row.id);
    assert(next.has(key) && !seen.has(key));
    seen.add(key);
    assert.deepEqual(row.words,[next.get(key)]);
    assert.equal(row.changed,previous.get(key)!==next.get(key));
    rowChecks++;
  }
  const gone = [...previous.keys()].filter(k => !next.has(k)).sort();
  assert.deepEqual(report.output.removed.map(index).sort(),gone);
  evictions += gone.length;
  previous = next;
  cells += expectedWork;
  history.update(result.checkpoint);
  outputs.update(JSON.stringify(report.output)+'\n');
}
const make = (x, y=-1, z=0) => ({...plan, demand:[{layer:2,low:[x,y,z],high:[x+3,y+2,z]}]});
const resume = result => ({resume:result.checkpoint,sha256:result.receipt.checkpoint_sha256});
const ordered = a => [...a].sort((x,y)=>x-y);
const stats = a => ({min:Math.min(...a),median:ordered(a)[a.length>>1],p95:ordered(a)[Math.ceil(a.length*.95)-1],max:Math.max(...a)});
let worker;
async function boot() {
  const w = await createSandbox({local:true,timeoutMs:60000});
  try { await w.openField(plan,members); return w; }
  catch (err) { await w.close(); throw err; }
}
async function evaluate(p, options={}) {
  calls++;
  return worker.generate(p,options);
}
try {
  for(const [i,name] of names.entries()) {
    const file=join(workspace,name+'.inkpkg');
    const src=local('examples/packages',name);
    execFileSync(binary,['package','pack',src,'-o',file],{cwd:root,timeout:120000});
    const policy=json('examples/packages',name,'host-policy.json');
    members.push({layer:i+1,archive:Uint8Array.from(readFileSync(file)),policy});
  }
  worker = await boot();
  const start = await evaluate(plan);
  inspect(plan,start,31);
  if (compareNative) checkFresh(plan,start);
  let last = start;
  for (let n=1; n<=distance*2; n++) {
    const x = Math.min(n,2*distance-n)-1;
    const p = make(x);
    const checkpoint = last;
    const pause = n%61===0 || n===distance;
    const before = performance.now();
    let current = await evaluate(p,{...resume(last),budget:pause?2:7});
    if (pause) {
      assert.equal(current.receipt.status,'pending');
      assert.equal(current.receipt.output,null);
      assert.equal(current.receipt.evaluated,2);
      pendingMax = Math.max(pendingMax,current.checkpoint.length);
      assert.equal(digest(current.checkpoint),current.receipt.checkpoint_sha256);
      if (n===distance) {
        await worker.close();
        worker = await boot();
        await assert.rejects(evaluate(make(x+1),resume(current)),/pending/);
        rejected++;
      }
      current = await evaluate(p,{...resume(current),budget:5});
      pauses++;
    } else moveMs.push(performance.now()-before);
    assert.equal(digest(checkpoint.checkpoint),checkpoint.receipt.checkpoint_sha256);
    inspect(p,current,7);
    sizes.push(current.checkpoint.byteLength);
    if (n%127===0 || n===1) {
      const again = await evaluate(p,resume(current));
      inspect(p,again,0);
      assert.deepEqual(again.checkpoint,current.checkpoint);
      noops++;
    }
    if (compareNative && (n===distance || n===distance+1 || n===2*distance)) checkFresh(p,current);
    last = current;
  }
  assert.deepEqual(last.checkpoint,start.checkpoint);
  const leave = {...plan,demand:[]};
  let empty = await evaluate(leave,resume(last)); inspect(leave,empty,0);
  for (const x of [-(2**31)+1,2**31-4]) {
    const p = make(x,x,-13);
    const edge = await evaluate(p,resume(empty));
    inspect(p,edge,31);
    if (compareNative) checkFresh(p,edge);
    const again = await evaluate(leave,resume(edge));
    inspect(leave,again,0);
    assert.deepEqual(again.checkpoint,empty.checkpoint);
    empty = again;
  }
  await assert.rejects(evaluate(make(-(2**31)),resume(empty)),/overflow|range|bound/i);
  rejected++;
  const returned = await evaluate(plan,resume(empty));
  inspect(plan,returned,31);
  assert.deepEqual(returned.checkpoint,start.checkpoint);
  console.log(JSON.stringify({
    format:'ink-moving-window-v1',host:process.platform+'-'+process.arch,node:process.version,
    variant,packages:members.map(m=>m.policy.package_sha256),guest:status.guest_sha256,seed:plan.seed,
    distance,moves:sizes.length,maxRetainedCells:31,visible:12,sourceCells:2,
    calls,cells,rowChecks,evictions,noops,pauses,wrongRequestsDenied:rejected,
    nativeChecks,moveMs:stats(moveMs),saveBytes:stats(sizes),pendingMax,
    emptyBytes:empty.checkpoint.byteLength,roundTrip:start.receipt.checkpoint_sha256,
    history:history.digest('hex'),outputs:outputs.digest('hex')
  }));
} finally {
  if (worker) await worker.close();
  rmSync(workspace,{recursive:true,force:true});
}
