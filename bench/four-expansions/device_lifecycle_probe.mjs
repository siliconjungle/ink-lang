// Explicit real-WebGPU acquisition; source/bundle construction happens outside.
import {readFile,writeFile,mkdir} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import http from 'node:http';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
const [driver,chrome,bundle,output,mode='pilot']=process.argv.slice(2);
const {chromium}=await import(pathToFileURL(path.resolve(driver)).href),root=process.cwd();
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const inputFiles=[import.meta.filename,'runtime/hosts/device-execution-lifecycle.mjs','runtime/hosts/ink-compute.mjs','lowerings/gpu/devices/compute.mjs',bundle+'/manifest.json',bundle+'/program.mjs',bundle+'/cpu.wasm',bundle+'/ink-gpu.mjs',bundle+'/ink-device.mjs'];
const inputs=Object.fromEntries(await Promise.all(inputFiles.map(async file=>[file,sha(await readFile(file))])));

const server=http.createServer(async(req,res)=>{
 res.setHeader('Cross-Origin-Opener-Policy','same-origin');res.setHeader('Cross-Origin-Embedder-Policy','require-corp');
 try{const file=path.resolve(root,'.'+new URL(req.url,'http://localhost').pathname);if(!file.startsWith(root+path.sep))throw Error('outside root');res.setHeader('Content-Type',file.endsWith('.mjs')?'text/javascript':file.endsWith('.wasm')?'application/wasm':file.endsWith('.html')?'text/html':'application/json');res.end(await readFile(file));}catch(error){res.statusCode=404;res.end(String(error));}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));let browser;
try{
 browser=await chromium.launch({executablePath:chrome,headless:true,args:['--enable-unsafe-webgpu']});
 const rows=[],trials=mode==='pilot'?1:8,cells=mode==='pilot'?[[64,2]]:[[64,1],[64,32],[16384,1],[16384,32],[262144,1],[262144,32]];
 const variants=['cpu','gpu-resident','gpu-transient'];
 const page=await browser.newPage();await page.goto(`http://127.0.0.1:${server.address().port}/${bundle}/manifest.json`);
 const target=await page.evaluate(async()=>{const adapter=await navigator.gpu?.requestAdapter();if(!adapter)throw Error('actual WebGPU adapter unavailable');return {hardware:JSON.stringify({vendor:adapter.info?.vendor,architecture:adapter.info?.architecture,device:adapter.info?.device,description:adapter.info?.description,isFallbackAdapter:adapter.info?.isFallbackAdapter}),driver:navigator.userAgent,toolchain:'Chrome WebGPU/Wasm',backend:'literal compute bundle',bridge:'complete-engine-buffer-timeline-v1'};});await page.close();
 for(const [count,iterations]of cells){
  const samples=[];
  for(let trial=0;trial<trials;trial++){
   const pair={};
   for(const variant of variants.slice(trial%3).concat(variants.slice(0,trial%3))){
    const page=await browser.newPage();await page.goto(`http://127.0.0.1:${server.address().port}/${bundle}/manifest.json`);
    pair[variant]=await page.evaluate(async({bundle,count,iterations,variant,trial})=>{
     const {createDeviceExecutionRecorder}=await import('/runtime/hosts/device-execution-lifecycle.mjs');
     const {loadInk}=await import('/'+bundle+'/ink-gpu.mjs');
     const manifest=await(await fetch('/'+bundle+'/manifest.json')).json();
     const input=Array.from({length:count},(_,i)=>(Math.imul(i+trial*7919,2654435761)+4294967295)>>>0),expected=[...input];
     for(let j=0;j<iterations;j++)for(let i=0;i<count;i++)expected[i]=(Math.imul(expected[i],1664525)+1013904223)>>>0;
     const plan=items=>({inputs:{xs:items},steps:[{id:'next',call:'advance',args:[{input:'xs'}]}],feedback:{xs:'next'},outputs:['next']});
     const recorder=createDeviceExecutionRecorder({scope:variant}),backend=variant==='cpu'?'cpu':'gpu-required';let engine,session,result,counters;
     try{
      await recorder.region({id:'setup',role:'setup'},async()=>{
       engine=await loadInk('/'+bundle+'/',{profileAllocations:true,policy:'static',staticBackend:'cpu'});
       engine.setAllocationRegion('setup');
       if(variant!=='gpu-transient')session=await engine.open(plan(input),{backend,workload:{iterations,readbacks:1}});
      });
      await recorder.region({id:'run',role:'compute',domain:variant==='cpu'?'host':'device'},async()=>{
       engine.setAllocationRegion('run');
       if(variant==='gpu-transient'){
        let items=input;
        for(let i=0;i<iterations;i++){
         const current=await engine.open(plan(items),{backend,workload:{iterations:1,readbacks:1}});
         try{if(current.backend!=='gpu')throw Error('GPU required');await current.step(1);await current.finish();result=await current.read({outputs:['next']});items=result.values.next;}finally{await current.close();}
        }
       }else{
        if(session.backend!==(variant==='cpu'?'cpu':'gpu'))throw Error('wrong actual backend');counters=await session.step(iterations);await session.finish();
       }
      });
      const digest=await recorder.region({id:'output',role:'output'},async()=>{
       engine.setAllocationRegion('output');
       if(session)result=await session.read({outputs:['next']});
       const value=result.values.next;if(value.length!==expected.length)throw Error('output extent');for(let i=0;i<expected.length;i++)if(value[i]!==expected[i])throw Error('exact complete word output '+i);
       const hash=await crypto.subtle.digest('SHA-256',Uint32Array.from(value));return [...new Uint8Array(hash)].map(x=>x.toString(16).padStart(2,'0')).join('');
      });
      await recorder.region({id:'teardown',role:'teardown'},async()=>{engine.setAllocationRegion('teardown');try{await session?.close();}finally{await engine.close();}});
      const trace=engine.allocationTrace(),recording=recorder.finish(trace);
      return {recording,trace,digest,counters,core:manifest.core_sha256,gpu:manifest.gpu_implementation_sha256,host:manifest.runtime_host_sha256,cpu:manifest.cpu_rust_sha256,description:'Actual browser complete engine lifetime after host module import, from existing owned inputs through setup, requested iterations, full output/read/validation/hash and teardown. Source checking/build and browser launch/host-module import excluded. Browser GPU service/driver caches may persist; no cold-GPU claim.',peak_bytes:null};
     }finally{try{await session?.close();}finally{await engine?.close();}}
    },{bundle,count,iterations,variant,trial});
    await page.close();
   }
   if(new Set(Object.values(pair).map(x=>x.digest)).size!==1)throw Error('backend full-output digest mismatch');samples.push(pair);
  }
  rows.push({count,iterations,samples});
  for(const [file,expected]of Object.entries(inputs))if(sha(await readFile(file))!==expected)throw Error('acquisition input changed '+file);
  await mkdir(path.dirname(output),{recursive:true});await writeFile(output,JSON.stringify({schema:1,status:rows.length===cells.length?'complete':'partial',target,browser:await browser.version(),chrome_sha256:sha(await readFile(chrome)),driver_package:JSON.parse(await readFile(path.resolve(driver,'../package.json'),'utf8')).version,inputs,train:mode==='pilot'?1:5,heldout:mode==='pilot'?0:3,rows},null,2)+'\n');
  console.log(JSON.stringify({count,iterations,elapsed_ms:Object.fromEntries(variants.map(v=>[v,samples.map(s=>Number(s[v].recording.elapsed_ns)/1e6)]))}));
 }
}finally{await browser?.close();await new Promise(resolve=>server.close(resolve));}
