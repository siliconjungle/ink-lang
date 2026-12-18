// Independent Node process per sample. Compare equal, explicit application
// bindings, including complete outputs/checkpoints outside the timed interval.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
const [first,second,extra]=process.argv.slice(2);
const rounds=Number(process.env.INK_APP_ROUNDS??7),frames=Number(process.env.INK_APP_FRAMES??300);
if(!second||![rounds,frames].every(n=>Number.isInteger(n)&&n>=1&&n<=10000))throw Error('usage: node tools/bench_application_transfers.mjs JSON_BUNDLE WORDS_BUNDLE');
const info=path=>JSON.parse(readFileSync(join(path,'app.json')));
function median(xs){return xs.slice().sort((a,b)=>a-b)[Math.floor(xs.length/2)];}
if(first==='--child'){
  const inputs=JSON.parse(readFileSync(new URL('../examples/graphics/input.json',import.meta.url))).slice(1,4);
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
  log.update(await model.checkpoint());model.close();
  costs.sort((a,b)=>a-b);
  console.log(JSON.stringify({startup,p50:median(costs),p95:costs[Math.floor(.95*frames)],digest:log.digest('hex')}));
}else{
  const left=info(first),right=info(second);
  assert.equal(left.web_cpu,'wasm32');assert.equal(right.web_cpu,'wasm32');
  assert.equal(left.web_transfer??'json','json');assert.equal(right.web_transfer,'words');
  for(const key of ['core_sha256','shader_sha256','step','id','assets','frame','sources'])assert.deepEqual(left[key],right[key]);
  let digest;
  const samples={json:[],words:[]};
  for(let i=0;i<rounds;i++){
    for(const dir of i%2?[second,first]:[first,second]){
      const run=spawnSync(process.execPath,[fileURLToPath(import.meta.url),'--child',dir],{encoding:'utf8'});
      if(run.status!==0)throw Error(run.stderr);
      const report=JSON.parse(run.stdout);
      if(digest)assert.equal(report.digest,digest);
      digest=report.digest;samples[dir===first?'json':'words'].push(report);
    }
  }
  const summary=Object.fromEntries(Object.entries(samples).map(([key,rows])=>[key,
    Object.fromEntries(['startup','p50','p95'].map(k=>[k+'_ms',median(rows.map(r=>r[k]))]))]));
  console.log(JSON.stringify({fixture:left.id,node:process.version,rounds,frames,summary,digest,samples}));
}
