// Independent Node process per sample. Compare equal, explicit application
// bindings, including complete outputs/checkpoints outside the timed interval.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {mkdtempSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {fileURLToPath,pathToFileURL} from 'node:url';
const [first,second,extra,...rest]=process.argv.slice(2);
const borrows=extra==='--borrow';
const cycle=JSON.parse(readFileSync(new URL('../examples/graphics/input.json',import.meta.url))).slice(1,4);
const rounds=Number(process.env.INK_APP_ROUNDS??7),frames=Number(process.env.INK_APP_FRAMES??300);
if(!second||rest.length||(extra&&!borrows)||![rounds,frames].every(n=>Number.isInteger(n)&&n>=1&&n<=10000)||frames<10||rounds>50)
  throw Error('usage: node tools/bench_application_transfers.mjs JSON_BUNDLE WORDS_BUNDLE | BASELINE BORROWED --borrow');
const info=path=>JSON.parse(readFileSync(join(path,'app.json')));
function median(xs){return xs.slice().sort((a,b)=>a-b)[Math.floor(xs.length/2)];}
if(first==='--child'){
  const inputs=cycle;
  const start=performance.now();
  const {createModel}=await import(pathToFileURL(resolve(second,'web/model-host.mjs')));
  const model=await createModel({read:readFileSync});
  const startup=performance.now()-start;
  const packet=i=>({...inputs[i%inputs.length],sequence:i});
  for(let i=0;i<32;i++)await model.step(packet(i));
  const costs=[],log=createHash('sha256');
  for(let i=0;i<frames;i++){
    const before=performance.now();
    const reply=await model.step(packet(i+32));
    costs.push(performance.now()-before);
    log.update(JSON.stringify(reply,(_,v)=>typeof v==='bigint'?v.toString():v));
  }
  const save=await model.checkpoint();log.update(save);model.close();
  const snapshot=createHash('sha256').update(save).digest('hex');
  costs.sort((a,b)=>a-b);
  console.log(JSON.stringify({startup,p50:median(costs),p95:costs[Math.floor(.95*frames)],snapshot,digest:log.digest('hex')}));
}else{
  const left=info(first),right=info(second);
  assert.equal(left.web_cpu,'wasm32');assert.equal(right.web_cpu,'wasm32');
  if(borrows){
    assert.equal(left.web_transfer,right.web_transfer);
    assert.equal(left.rust_borrows,undefined);
    assert.ok(right.rust_borrows?.parameters?.length);
    assert.equal(right.rust_borrows.plan.input_core_sha256,left.core_sha256);
    assert.equal(left.native,right.native);
  }else{
    assert.equal(left.web_transfer??'json','json');assert.equal(right.web_transfer,'words');
    assert.deepEqual(left.rust_borrows,right.rust_borrows);
  }
  for(const key of ['core_sha256','shader_sha256','step','id','assets','frame','sources'])assert.deepEqual(left[key],right[key]);
  let digest,snapshot;
  const samples=borrows?{baseline:[],borrowed:[]}:{json:[],words:[]};
  const native=borrows&&left.native;
  const temp=native?mkdtempSync(join(tmpdir(),'ink-cycle-')):null;
  try{
  if(native)writeFileSync(join(temp,'steps.json'),JSON.stringify(cycle));
  for(let i=0;i<rounds;i++){
    for(const dir of i%2?[second,first]:[first,second]){
      const run=spawnSync(process.execPath,[fileURLToPath(import.meta.url),'--child',dir],{encoding:'utf8'});
      if(run.status!==0)throw Error(run.stderr);
      const report=JSON.parse(run.stdout);
      if(digest)assert.equal(report.digest,digest);
      digest=report.digest;snapshot=report.snapshot;
      const key=borrows?(dir===first?'baseline':'borrowed'):(dir===first?'json':'words');
      samples[key].push(report);
      if(native){
        const exe=resolve(dir,'bin',process.platform==='win32'?'ink-application.exe':'ink-application');
        const run=spawnSync(exe,['--benchmark-model',join(temp,'steps.json'),String(frames)],{encoding:'utf8',timeout:300000});
        if(run.status!==0)throw Error(run.stderr);
        const data=JSON.parse(run.stdout);
        assert.equal(data.frames,frames);assert.equal(data.final_state,snapshot);
        (samples['native_'+key]??=[]).push({startup:data.init_ms,p50:data.p50_ms,p95:data.p95_ms,snapshot});
      }
    }
  }
  }finally{if(temp)rmSync(temp,{recursive:true});}
  const summary=Object.fromEntries(Object.entries(samples).map(([key,rows])=>[key,
    Object.fromEntries(['startup','p50','p95'].map(k=>[k+'_ms',median(rows.map(r=>r[k]))]))]));
  console.log(JSON.stringify({fixture:left.id,core:left.core_sha256,node:process.version,rounds,frames,summary,snapshot,digest,samples}));
}
