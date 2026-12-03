// Replay an existing reference history through JavaScript, Rust/Wasm and WebGPU.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import {checkSourceTraining} from './source-training-browser.mjs';
const playwright=process.env.INK_PLAYWRIGHT_MODULE??'playwright-core';
const {chromium}=await import(playwright.startsWith('/')?pathToFileURL(playwright).href:playwright);
const [chrome,fixture='build/source-reverse-parity',output='build/source-reverse-browser.json',mode,artifact]=process.argv.slice(2);
if(mode&&!(mode==='--initialized'&&artifact))throw Error('Expected --initialized ARTIFACT');
if(!chrome)throw Error('Chrome executable required');
const root=process.cwd();let browser;
const overlayBinding=JSON.parse(await fs.readFile(new URL('./history-inputs.json',import.meta.url),'utf8'));
const overlays=new Map(Object.entries(overlayBinding.replacements).map(([key,value])=>[path.resolve(root,key),path.resolve(root,value.replacement)]));

const server=http.createServer(async(req,res)=>{
 res.setHeader('Cross-Origin-Opener-Policy','same-origin');res.setHeader('Cross-Origin-Embedder-Policy','require-corp');
 try{let file=path.resolve(root,'.'+new URL(req.url,'http://localhost').pathname);file=overlays.get(file)??file;if(!file.startsWith(root+path.sep))throw Error('outside fixture');
  const bytes=await fs.readFile(file);res.setHeader('Content-Type',file.endsWith('.mjs')?'text/javascript':file.endsWith('.wasm')?'application/wasm':'application/json');res.end(bytes);
 }catch{res.statusCode=404;res.end();}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
try{
 browser=await chromium.launch({executablePath:chrome,headless:true,args:['--enable-unsafe-webgpu',...(process.platform==='linux'?['--use-angle=swiftshader','--enable-unsafe-swiftshader']:[])]});
 const page=await browser.newPage();page.on('pageerror',e=>console.error(e));
 await page.goto(`http://127.0.0.1:${server.address().port}/${fixture}/script.json`);
 const replay=(fixture,artifact)=>page.evaluate(async ({fixture,artifact})=>{
  const base=new URL('/',location.href),folder=new URL(fixture+'/',base),bundle=artifact?new URL(artifact+'/program/',base):new URL('gpu-module/',folder);
  const {parseExactJSON}=await import(new URL('state-wasm.mjs',folder));
  const read=async name=>parseExactJSON(await(await fetch(new URL(name,folder))).text());
  const steps=await read('script.json'),expected=await read('expected.json');
  const program=await import(new URL('program.mjs',bundle));
  const {loadInk}=await import(new URL('ink-gpu.mjs',bundle));const host=await loadInk(bundle);
  const normal=v=>typeof v==='bigint'?v.toString():typeof v==='number'&&Number.isInteger(v)?(Object.is(v,-0)?'negative zero':String(v)):Array.isArray(v)?v.map(normal):v&&typeof v==='object'?Object.fromEntries(Object.entries(v).sort(([a],[b])=>a.localeCompare(b)).map(([k,x])=>[k,normal(x)])):v;
  const exact=(a,b,label)=>{
   const numeric=v=>typeof v==='number'||typeof v==='bigint';
   if(numeric(a)&&numeric(b)){
    if(typeof a==='bigint'||Number.isInteger(a)){
     if(!(typeof b==='bigint'||Number.isInteger(b))||BigInt(a)!==BigInt(b)||Object.is(a,-0)!==Object.is(b,-0))throw Error(label+' numeric value');
    }else if(!Object.is(a,b))throw Error(label+' floating value');return;
   }
   if(typeof a!==typeof b||Array.isArray(a)!==Array.isArray(b))throw Error(label+' value kind');
   if(a&&typeof a==='object'){
    if(!b||JSON.stringify(Object.keys(a).sort())!==JSON.stringify(Object.keys(b).sort()))throw Error(label+' keys');
    for(const key of Object.keys(a))exact(a[key],b[key],label+'/'+key);
   }else if(a!==b)throw Error(label+' value');
  };
  const equal=(a,b,label)=>{if(JSON.stringify(normal(a))!==JSON.stringify(normal(b)))throw Error(label);exact(a,b,label);};
  const capture=(v,t)=>{
   if(t.kind==='ref')return capture(v,program.metadata.named_types[t.name]);
   if(t.kind==='u32'||t.kind==='i32')return Number(v);
   if(t.kind==='f32')return typeof v==='object'?{F32Bits:Number(v.F32Bits)}:Number(v);
   if(t.kind==='f64')return typeof v==='object'?v:Number(v);
   if(t.kind==='list'||t.kind==='vector')return v.map(x=>capture(x,t.element));
   if(t.kind==='record')return Object.fromEntries(t.fields.map(f=>[f.name,capture(v[f.name],f.type)]));
   if(t.kind==='option')return Object.hasOwn(v,'Some')?{Some:capture(v.Some,t.element)}:v;
   if(t.kind==='result')return Object.hasOwn(v,'Ok')?{Ok:capture(v.Ok,t.ok)}:{Err:capture(v.Err,t.error)};
   return v;
  };
  const seed=artifact?new Uint8Array(await(await fetch(new URL(artifact+'/deployment.snapshot',base))).arrayBuffer()):null;
  let initializedChecks=0,comparisons=0,restores=0,gpuCalls=0,requiredErrors=0,restoreRejections=0;const results=[];
  try{for(const backend of ['javascript','cpu','gpu']){
   let state=await(backend==='javascript'?host.createJavaScriptState():host.createState());let index=0;
   if(seed){equal(Array.from(backend==='javascript'?await state.checkpoint():state.snapshot()),Array.from(seed),`${backend} initialized checkpoint`);initializedChecks++;}
   try{for(const step of steps){
    if(step.restore){const bytes=new Uint8Array(step.restore.map(Number));if(backend==='javascript')await state.restore(bytes);else{const restored=host.restoreState(bytes);state.dispose();state=restored;}restores++;continue;}
    if(step.reject_restore){
     const snapshot=()=>backend==='javascript'?state.checkpoint():state.snapshot();
     const before=Array.from(await snapshot()),bytes=new Uint8Array(step.reject_restore.map(Number));let rejected=false;
     try{if(backend==='javascript')await state.restore(bytes);else{const unexpected=host.restoreState(bytes);unexpected.dispose?.();}}
     catch(error){if(!String(error).includes(step.restore_error??'frozen'))throw error;rejected=true;}
     if(!rejected)throw Error('invalid frozen checkpoint was accepted');
     equal(Array.from(await snapshot()),before,`${backend} rejected restore changed state`);restoreRejections++;continue;
    }
    const decl=step.pure?program.metadata.functions.find(f=>f.name===step.pure):program.metadata.state.actions.find(a=>a.name===step.call);
    const args=step.args.map((v,i)=>capture(v,decl.params[i].type));let reply;
    if(step.pure){
     const result=await host.call(step.pure,args,{backend:backend==='gpu'&&step.expect_gpu?'gpu-required':backend});
     if(backend==='gpu'&&step.expect_gpu){if(result.backend!=='gpu')throw Error('eligible call fell back');gpuCalls++;}
     reply={value:result.value};
     if(backend==='gpu'&&!host.manifest.functions.find(f=>f.name===step.pure).gpu){
      let rejected=false;try{await host.call(step.pure,args,{backend:'gpu-required'});}catch{rejected=true;}
      if(!rejected)throw Error('unsupported required GPU call fell back');requiredErrors++;
     }
    }else reply={outcome:await state.invoke(step.call,args)};
    equal(reply,expected[index].reply,`${backend} reply ${index}`);
    equal(Array.from(backend==='javascript'?await state.checkpoint():state.snapshot()),expected[index].snapshot,`${backend} checkpoint ${index}`);index++;comparisons++;
   }}finally{state.dispose?.();}
   if(seed){const fresh=await(backend==='javascript'?host.createJavaScriptState():host.createState());try{equal(Array.from(backend==='javascript'?await fresh.checkpoint():fresh.snapshot()),Array.from(seed),`${backend} fresh checkpoint`);initializedChecks++;}finally{fresh.dispose?.();}}
   results.push({backend,observations:index});
  }}finally{await host.dispose();}
  if(gpuCalls===0)throw Error('actual WebGPU dispatch required');
  return {status:'passed',comparisons,restores,gpuCalls,requiredErrors,results,...(restoreRejections?{restoreRejections}:{}),...(seed?{initializedChecks}:{}),scope:'complete values, outcomes, ordered events and exact portable snapshots; CPU-host computation, separate actual device computation'};
 },{fixture,artifact});
 const receipt=await replay(fixture,artifact);
 assert.equal(receipt.status,'passed');
 if(fixture==='build/source-reverse-parity'&&!artifact){
  receipt.resident_training=await checkSourceTraining(page,
   `http://127.0.0.1:${server.address().port}/build/resident-source-training/bundle/`,
   'build/resident-source-training/validation');
  receipt.private_helpers=await replay('build/device-private-helpers');
 }
 await fs.writeFile(output,JSON.stringify(receipt,null,2)+'\n');console.log(JSON.stringify(receipt));
}finally{await browser?.close();await new Promise(resolve=>server.close(resolve));}
