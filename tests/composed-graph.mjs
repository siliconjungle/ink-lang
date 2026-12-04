import fs from 'node:fs';
import assert from 'node:assert/strict';
import {createState as baseline}from'./baseline.mjs';
import {createState as candidate}from'./candidate.mjs';
import {parseExactJSON,StatefulModule}from'./state-wasm.mjs';
const normal=value=>typeof value==='bigint'||typeof value==='number'?String(value):Array.isArray(value)?value.map(normal):value&&typeof value==='object'?Object.fromEntries(Object.entries(value).map(([k,v])=>[k,normal(v)])):value;
const history=parseExactJSON(fs.readFileSync(new URL('./history.json',import.meta.url),'utf8'));
for(const create of [baseline,candidate]){
 const state=create();
 for(const [index,step]of history.entries()){
  assert.deepEqual(normal(await state.invoke_json(step.call,step.args)),step.reply,`reply ${index}`);
  assert.deepEqual([...await state.checkpoint()],step.snapshot.map(Number),`snapshot ${index}`);
  if(index%17===0)await state.restore(new Uint8Array(step.snapshot.map(Number)));
 }
 const saved=await state.checkpoint(),stats=await state.invoke_json('stats',[]);
 const owned=await state.invoke_json('stats',[]);owned.result.left=999n;
 assert.deepEqual(await state.invoke_json('stats',[]),stats);
 state.beginTransaction();await state.invoke_json('leftPut',[77n,{amount:13n,channel:0n,enabled:true},false]);
 await state.invoke_json('rightPut',[78n,{amount:17n,channel:0n,enabled:true},false]);state.acknowledge_through(999999n,999999n);state.rollbackTransaction();
 assert.deepEqual(await state.checkpoint(),saved);assert.deepEqual(await state.invoke_json('stats',[]),stats);
 await assert.rejects(state.restore(new Uint8Array([0])));assert.deepEqual(await state.checkpoint(),saved);
 const migrated=create===baseline?candidate():baseline();await migrated.restore(saved);assert.deepEqual(await migrated.checkpoint(),saved);assert.deepEqual(await migrated.invoke_json('stats',[]),stats);
}
if(process.argv.includes('--wasm')){
 const module=await StatefulModule.instantiate(fs.readFileSync(new URL('./target/wasm32-unknown-unknown/debug/ink_compiled_representation.wasm',import.meta.url)));
 let state=module.create();
 for(const [index,step]of history.entries()){
  assert.deepEqual(normal(state.invoke(step.call,step.args)),step.reply,`Wasm reply ${index}`);
  assert.deepEqual([...state.snapshot()],step.snapshot.map(Number),`Wasm snapshot ${index}`);
  if(index%17===0){state.dispose();state=module.restore(new Uint8Array(step.snapshot.map(Number)));}
 }
 state.dispose();
}
console.log(`composed graph: ${history.length} complete observations and snapshots passed`);
