// Offline acquisition. Actual complete requested executions, never live probes.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import {pathToFileURL}from'node:url';
import {execFileSync}from'node:child_process';
import {createHash}from'node:crypto';
import {createExecutionRecorder}from'../../runtime/hosts/execution-lifecycle.mjs';

const [file,variant,preparation,destination]=process.argv.slice(2);
const config=JSON.parse(fs.readFileSync(file)),{base,compiler,items,keys,frames,scope,artifact_scope}=config;
const expected=keys.map(key=>items.includes(key));
const artifact=variant==='whole'?'whole':variant==='wire'?'object':variant;
const recorder=createExecutionRecorder({scope:scope[variant],preparation,clock:process.hrtime.bigint});
const command=args=>execFileSync(compiler,args,{stdio:['ignore','pipe','pipe']});
let api,libraries,input,handles,outputs,entry;
const start=process.hrtime.bigint();
if(preparation==='cold'){
 recorder.region({id:'check',role:'check'},()=>{
  for(const source of artifact==='whole'?['whole']:['a','b','c'])command(['check',path.join(base,source+'.ink')]);
 });
 recorder.region({id:'compile',role:'compile'},()=>{
  if(artifact==='whole')command(['build',path.join(base,'whole.ink'),'--target','javascript','-o',destination+'.mjs']);
  else command(['build-libraries',path.join(base,artifact+'.json'),'-o',destination]);
 });
 entry=artifact==='whole'?destination+'.mjs':path.join(destination,'entry.mjs');
}else entry=artifact==='whole'?path.join(base,'whole.mjs'):path.join(base,artifact,'entry.mjs');
await recorder.region({id:'setup',role:'setup'},async()=>{
 const loaded=await import(pathToFileURL(entry));
 if(variant==='whole')api=loaded;else libraries=loaded.libraries;
});
recorder.region({id:'capture',role:'convert',allocate:{input:{domain:'host',bytes:null}}},()=>{
 input=(api?api.compiledValues.step.params[0]:libraries.a.compiledValues.pass.params[0]).capture({items});
});
recorder.region({id:'execute',role:'compute',uses:['input'],allocate:{results:{domain:'host',bytes:null}}},()=>{
 handles=[];
 for(let i=0;i<frames;i++){
  const key=keys[i%keys.length];
  if(api){
   const k=api.compiledValues.step.params[1].capture(key);handles.push(api.callCompiled('step',[input,k]));
  }else{
   const {a,b,c}=libraries,first=a.callCompiled('pass',[input]);let second,result;
   if(variant==='linked'){
    second=b.linkedValues.from_a.call(first);
    const k=c.compiledValues.contains.params[1].capture(key);result=c.linkedValues.from_b.call(second,[k]);
   }else{
    const transferred=variant==='wire'?b.compiledValues.copy.params[0].decodeCompact(a.compiledValues.pass.result.encodeCompact(first)):
     b.compiledValues.copy.params[0].capture(a.compiledValues.pass.result.materialize(first));
    second=b.callCompiled('copy',[transferred]);
    const next=variant==='wire'?c.compiledValues.contains.params[0].decodeCompact(b.compiledValues.copy.result.encodeCompact(second)):
     c.compiledValues.contains.params[0].capture(b.compiledValues.copy.result.materialize(second));
    const k=c.compiledValues.contains.params[1].capture(key);result=c.callCompiled('contains',[next,k]);
   }
   handles.push(result);
  }
 }
});
recorder.region({id:'output',role:'output',uses:['results'],allocate:{owned:{domain:'host',bytes:null}}},()=>{
 const codec=api?api.compiledValues.step.result:libraries.c.compiledValues.contains.result;
 outputs=handles.map(handle=>codec.materialize(handle));
 for(let i=0;i<outputs.length;i++)assert.equal(outputs[i],expected[i%keys.length]);
});
recorder.region({id:'teardown',role:'teardown',release:['input','results','owned']},()=>{
 if(variant==='linked'){libraries.b.linkedValues.from_a.clear();libraries.c.linkedValues.from_b.clear();}
 input=null;handles=null;outputs=null;api=null;libraries=null;
});
const recording=recorder.finish({elapsedNs:process.hrtime.bigint()-start});
// Bind measured implementations to complete actual generated contents. Artifact
// validation is outside timing, not an unpriced operation of the requested run.
const files=artifact==='whole'?[entry,entry+'.plan.json']:fs.readdirSync(path.dirname(entry)).sort().map(name=>path.join(path.dirname(entry),name));
const identity=createHash('sha256');for(const name of files)identity.update(path.basename(name)).update('\0').update(fs.readFileSync(name)).update('\0');
assert.equal(identity.digest('hex'),artifact_scope[artifact],'measured artifact mismatch');
process.stdout.write(JSON.stringify({recording,peak_bytes:process.resourceUsage().maxRSS*1024,
 description:'Node self maxRSS converted KiB to bytes; includes host oracle, profiler and module cache, excludes compiler-child RSS. Opaque JS carriers have unknown declared size; no device execution claimed.'}));
