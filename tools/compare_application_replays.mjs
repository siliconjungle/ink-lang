// Offline fixture assertions, including event-delivery rejection. No browser
// or graphics driver is required for a model-only replay.
import assert from 'node:assert/strict';
import {estuary,estuaryFrames,estuaryImage,finalDigest} from './estuary_reference.mjs';
import {readFileSync} from 'node:fs';
import {readFile as file} from 'node:fs/promises';
import {resolve,join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {createHash} from 'node:crypto';
const [first,...rest]=process.argv.slice(2);
if(!first)throw Error('usage: node tools/compare_application_replays.mjs WEB_BUNDLE [WEB_BUNDLE | NATIVE_REPLAY_DIRECTORY] ...');
const inputs=JSON.parse(await file(new URL('../examples/graphics/input.json',import.meta.url)));
const hash=b=>createHash('sha256').update(b).digest('hex');
const fixture=JSON.parse(await file(join(first,'app.json'))).id;
const field=fixture==='org.ink.field';
const coast=fixture===estuary;
if(!field&&!coast)assert.equal(fixture,'org.ink.swatch');
const basename=field?'advanced':'changed';
const canonical=object=>JSON.parse(JSON.stringify(object,(_,x)=>{
  if(typeof x!=='bigint')return x;
  const number=Number(x);assert.ok(Number.isSafeInteger(number));return number;
}));
function word(seed,index){
  let x=(seed+Math.imul(2654435769,index+1))>>>0;
  x=Math.imul(x^(x>>>16),2246822507);
  x=Math.imul(x^(x>>>13),3266489909);
  return (x^(x>>>16))>>>0;
}
function expectedStep(i){
  const value=field?i+1:i%3;
  const expected=field?Array.from({length:4096},(_,j)=>word(value,j)):[value,i,0,0];
  const events=i<4&&(field||i>0)?[{channel:basename,commit:String(i+1),position:'0',value}]:[];
  const commands=i===4?[{type:'Quit'}]:[{type:'Upload',value:{name:field?'words':'settings',words:expected}}];
  return {version:String(i+1),events,commands,present:i<4};
}
const golden=coast?estuaryFrames():Array.from({length:5},(_,i)=>expectedStep(i));
// VLSTATE covers both compiled identities and saved rows. When identities
// change, compare the complete payload against the previous fixture first.
const snapshotHash=coast?finalDigest:field?'74f5562207cb79406a2825dcb28e7c13e7688c8053b145814ef334f0a2dfc479':'f4b7d8de9fb8291f9b5758056ca8a43149998827a70d4404d98a84f096e82bd2';
let reference;
for(const dir of [first,...rest]) {
  let data;
  try{data=JSON.parse(await file(join(dir,'app.json')));}catch(e){if(e.code!=='ENOENT')throw e;}
  let frames,snapshot,target;
  if(data) {
    assert.equal(data.id,fixture);
    const {replay,createModel}=await import(pathToFileURL(resolve(dir,'web/model-host.mjs')));
    target=data.web_cpu;
    const read=url=>new Uint8Array(readFileSync(url));
    ({frames,snapshot}=await replay(inputs,{read}));
    let tries=0,dispatched=0;
    const live=await createModel({read,onEvent:()=>++tries>1,execute:()=>{++dispatched;}});
    await assert.rejects(live.step(inputs[1]),/declined/);
    assert.equal(dispatched,0);assert.equal(live.version,'1');
    await assert.rejects(live.step(inputs[1]),/Retry/);
    const pending=await live.checkpoint();
    await live.retry();assert.equal(live.version,'1');assert.equal(tries,2);assert.equal(dispatched,coast?3:1);
    const resume=await createModel({read,snapshot:pending,onEvent:()=>{++tries;}});
    await resume.retry();assert.equal(tries,3);assert.equal(resume.version,'1');
    assert.deepEqual([...await resume.checkpoint()],[...await live.checkpoint()]);
    await resume.step(inputs[4]);
    await assert.rejects(resume.step(inputs[0]),/quit/);
    live.close();resume.close();
  }else{
    const replay=JSON.parse(await file(join(dir,'replay.json')));
    frames=replay.frames;
    snapshot=await file(join(dir,'model.snapshot'));
    target=replay.summary.adapter?.backend??'native-model';
    assert.equal(hash(snapshot),replay.summary.snapshot_sha256);
    if(replay.summary.adapter) {
      assert.equal(replay.pixels.length,4);
      for(const [step,entry] of replay.pixels.entries()){
        const expectedPath='frame-'+String(step).padStart(6,'0')+'.rgba';
        assert.equal(entry.path,expectedPath);assert.equal(entry.step,step);
        const pixels=await file(join(dir,expectedPath));
        assert.equal(hash(pixels),entry.sha256);
        if(coast){assert.ok(pixels.equals(estuaryImage(golden[step])),`Estuary pixels at frame ${step}`);continue;}
        assert.equal(pixels.length,field?512*512*4:96*64*4);
        for(let i=0;i<pixels.length;i+=4){
          const x=(i>>>2)%512,y=i>>>11;
          const w=field?word(step+1,(x>>>3)+(y>>>3)*64):[0xff0000,0x0000ff,0x00ff00][step%3];
          if(pixels.readUInt32LE(i)!==((w|0xff000000)>>>0))throw Error('Incorrect native pixel step '+step+' at byte '+i);
        }
      }
    }
  }
  assert.deepEqual(canonical(frames),golden);
  assert.equal(hash(snapshot),snapshotHash);
  if(reference)assert.deepEqual([...snapshot],[...reference]);
  reference=snapshot;
  console.log(JSON.stringify({fixture,target,steps:frames.length,snapshot_sha256:hash(snapshot)}));
}
