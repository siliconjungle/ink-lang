import fs from 'node:fs';import assert from 'node:assert/strict';import * as program from './program.mjs';const {call,metadata}=program;
import {parseExactJSON} from './state-wasm.mjs';
const steps=parseExactJSON(fs.readFileSync(new URL('script.json',import.meta.url),'utf8')),expected=parseExactJSON(fs.readFileSync(new URL('expected.json',import.meta.url),'utf8'));
function capture(v,t){
 if(t.kind==='ref')return capture(v,metadata.named_types[t.name]);
 if(t.kind==='u64')return v;
 if(t.kind==='u32'||t.kind==='i32')return Number(v);
 if(t.kind==='f32')return typeof v==='object'?{F32Bits:Number(v.F32Bits)}:Number(v);
 if(t.kind==='f64')return typeof v==='object'?{F64Bits:v.F64Bits}:Number(v);
 if(t.kind==='list'||t.kind==='vector')return v.map(x=>capture(x,t.element));
 if(t.kind==='record')return Object.fromEntries(t.fields.map(f=>[f.name,capture(v[f.name],f.type)]));
 if(t.kind==='option')return Object.hasOwn(v,'Some')?{Some:capture(v.Some,t.element)}:v;
 if(t.kind==='result')return Object.hasOwn(v,'Ok')?{Ok:capture(v.Ok,t.ok)}:{Err:capture(v.Err,t.error)};
 return v;
}
const normalize=v=>typeof v==='bigint'?v.toString():typeof v==='number'&&Number.isInteger(v)?(Object.is(v,-0)?'negative zero':String(v)):Array.isArray(v)?v.map(normalize):v&&typeof v==='object'?Object.fromEntries(Object.entries(v).map(([k,x])=>[k,normalize(x)])):v;
import {canonical} from './number-results.mjs';
const digest=32,nanAt=(b,i,n)=>i>=0&&i+n<=b.length&&Number.isNaN(n===4?new DataView(b.buffer,b.byteOffset+i).getFloat32(0,true):new DataView(b.buffer,b.byteOffset+i).getFloat64(0,true));
function sameState(actual,wanted,label){
 const b=Uint8Array.from(wanted,Number),differs=actual.map((x,i)=>x===b[i]?0:1);
 if(actual.length===b.length&&differs.includes(1)){
  const x=actual.subarray(0,-digest),y=b.subarray(0,-digest);
  // Each differing byte must sit inside a value that is NaN on both sides.
  const nan=i=>[4,8].some(n=>Array.from({length:n},(_,k)=>i-k).some(j=>nanAt(x,j,n)&&nanAt(y,j,n)));
  if(differs.subarray(0,-digest).includes(1)&&x.every((_,i)=>!differs[i]||nan(i)))return;
 }
 assert.deepEqual(Array.from(actual),Array.from(b),label);
}
const state=program.createState?.();let index=0;
for(const step of steps){
 if(step.reject_restore){const before=await state.checkpoint();await assert.rejects(state.restore(step.reject_restore.map(Number)),new RegExp(step.restore_error??'invariant'));assert.deepEqual(await state.checkpoint(),before);continue;}
 if(step.restore){await state.restore(step.restore.map(Number));continue;}
 const decl=step.pure?metadata.functions.find(f=>f.name===step.pure):metadata.state.actions.find(a=>a.name===step.call);
 const before=program.parallelStatistics?.();
 const args=step.args.map((v,i)=>capture(v,decl.params[i].type));let reply;
 try{if(step.async){const pending=step.pure?program.callAsync(step.pure,args):state.invokeAsync(step.call,args);if(!step.pure){assert.throws(()=>state.invoke(step.call,args),/operation already in progress/);assert.throws(()=>state.checkpoint(),/transaction boundary/);}reply=step.pure?{value:await pending}:{outcome:await pending};}else reply=step.pure?{value:call(step.pure,args)}:{outcome:state.invoke(step.call,args)};}catch(e){reply={host_error:e.message};}
 if(step.expect_workers){const after=program.parallelStatistics();assert.ok(after.workers-before.workers>=2);assert.ok(after.lastWorkerIds.length>=2);}
 // Only explicit f32_bits/f64_bits probes carry this marker. Keep ordinary
 // integers exact, even if they coincide with a NaN bit pattern. Convert
 // the reference only, so a noncanonical target result still fails.
 const row=expected[index],reference=canonical(row.reply);
 if(row.nativeNumberWords!==undefined){
  if(row.nativeNumberWords==='f32-list'){
   assert.ok(step.pure);
   assert.equal(metadata.f32_computation,'native-number');
   assert.equal(decl.result.kind,'list');
   assert.equal(decl.result.element.kind,'u32');
   reference.value=reference.value.map(word=>canonical({F32Bits:word}).F32Bits);
  }else if(row.nativeNumberWords==='f64'){
   assert.ok(step.pure);
   assert.equal(decl.result.kind,'u64');
   reference.value=canonical({F64Bits:reference.value}).F64Bits;
  }else{
   // A mixed query result can contain a binary64 word alongside plain
   // integers and exact F32 words. Only the declared F64 positions change.
   assert.ok(step.call);
   assert.equal(decl.result.kind,'list');
   assert.equal(decl.result.element.kind,'u64');
   const words=reference.outcome.result;
   for(const position of row.nativeNumberWords.f64Indices){
    const i=Number(position);
    assert.ok(Number.isSafeInteger(i)&&i>=0&&i<words.length);
    words[i]=canonical({F64Bits:words[i]}).F64Bits;
   }
  }
 }
 assert.deepEqual(normalize(reply),normalize(reference),`step ${index} ${step.pure??step.call}`);
 if(state)sameState(await state.checkpoint(),expected[index].snapshot,`snapshot ${index}`);index++;
}
// Failure must leave the stateful instance intact and restore must capture input bytes.
if(state){
const before=await state.checkpoint();const corrupt=before.slice();corrupt[corrupt.length-1]^=1;await assert.rejects(state.restore(corrupt));assert.deepEqual(await state.checkpoint(),before);
const captured=before.slice();const restoring=state.restore(captured);captured.fill(0);await restoring;assert.deepEqual(await state.checkpoint(),before);
assert.throws(()=>state.invoke('__unknown_action__',[]),/unknown action __unknown_action__/);assert.deepEqual(await state.checkpoint(),before);
if(steps.some(s=>s.async)){await assert.rejects(state.invokeAsync('__unknown_action__',[]));assert.deepEqual(await state.checkpoint(),before);await assert.rejects(state.invokeAsync('batch',['invalid',false]));assert.deepEqual(await state.checkpoint(),before);}
}
console.log(`${index} JS outcomes matched${state?" with exact portable snapshots":" (stateless value ABI)"}`);
