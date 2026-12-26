// Whole-path fixture. Launches a fresh browser profile and serves only the named
// trusted local application bundles over a loopback-only HTTP server.
import assert from 'node:assert/strict';
import {platformChecks} from './application_platform_checks.mjs';
import {estuary,estuaryHashes,finalDigest} from './estuary_reference.mjs';
import {createServer} from 'node:http';
import {readFile} from 'node:fs/promises';
import {resolve,join} from 'node:path';
import {createRequire} from 'node:module';
const {chromium,firefox,webkit}=createRequire(new URL('../bench/gpu/package.json',import.meta.url))('playwright-core');
const args=process.argv.slice(2);
const engine=process.env.INK_APP_BROWSER??'chromium';
const headless=process.env.INK_APP_HEADED!=='1';
const engines={chromium,firefox,webkit};
const apis=process.env.INK_APP_API?[process.env.INK_APP_API]:['webgpu','webgl2'];
if(!Object.hasOwn(engines,engine)||!apis.every(name=>['webgpu','webgl2'].includes(name)))throw Error('Invalid test browser or API');
const roots=args.map(p=>resolve(p,'web'));
if(!roots.length)throw Error('usage: node tools/verify_application_browser.mjs APPLICATION_BUNDLE ...');
const frames=Number(process.env.INK_APP_FRAMES??240);
if(!Number.isInteger(frames)||frames<10||frames>20000)throw Error('Invalid INK_APP_FRAMES');
const trace=JSON.parse(await readFile(new URL('../examples/graphics/input.json',import.meta.url)));
const server=createServer(async(req,res)=>{
  const key=/^\/(\d+)\/(index\.html|[a-z-]+\.mjs|model\.wasm|assets\/[0-9a-f]{64}|test)$/.exec(req.url.split('?')[0]);
  if(!key || !roots[key[1]]){res.writeHead(404).end();return;}
  const [,i,name]=key;
  if(name==='test'){res.writeHead(200,{'Content-Type':'text/html'}).end('<link rel="icon" href="data:,"><canvas tabindex="0"></canvas>');return;}
  try{
    const bytes=await readFile(join(roots[i],name));
    const type=name.endsWith('.mjs')?'text/javascript':name==='index.html'?'text/html':name.endsWith('.wasm')?'application/wasm':'application/octet-stream';
    res.writeHead(200,{'Content-Type':type,'Cache-Control':'no-store'}).end(bytes);
  }catch{res.writeHead(404).end();}
});
await new Promise(ok=>server.listen(0,'127.0.0.1',ok));
const base='http://127.0.0.1:'+server.address().port;
let browser;
try {
  browser=await engines[engine].launch(engine==='chromium'?{executablePath:process.env.INK_CHROME??(process.platform==='darwin'?'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome':undefined),
    headless,chromiumSandbox:true,args:['--enable-gpu',...(process.platform==='darwin'?['--use-angle=metal']:[])]}:{headless});
  const checkpoints=new Map(),histories=new Map();
  let coastHashes;
  for(const [index,path] of roots.entries()) for(const api of apis){
    const page=await browser.newPage();
    const errors=[];
    page.on('pageerror',error=>errors.push(error.message));
    page.on('console',m=>{if(m.type()==='error')errors.push(m.text().slice(0,512));});
    await page.goto(base+'/'+index+'/test');
    const effects=await page.evaluate(platformChecks);
    const info=JSON.parse(await readFile(join(path,'..','app.json'),'utf8'));
    const golden=info.id===estuary?(coastHashes??=estuaryHashes()):null;
    const report=await page.evaluate(async({api,trace,frames,golden})=>{
      const {createApplication}=await import('./application.mjs');
      const {digest,AssetStore}=await import('./assets.mjs');
      const {AudioHost,BrowserStorage}=await import('./platform.mjs');
      const {default:manifest}=await import('./manifest.mjs');
      const canvas=document.querySelector('canvas');
      const faults=[],events=[];
      // Actual browser decoders and storage. Never play a sound during QA.
      function hosts(){
        const assets=new AssetStore(),storage=new BrowserStorage();
        const context=new OfflineAudioContext(2,4800,24000);
        const audio=new AudioHost(assets,()=>{},context);
        return {assets,storage,context,audio};
      }
      const initial=hosts();
      const app=await createApplication(canvas,{...initial,api,live:false,onEvent:e=>events.push(e.channel),onFault:e=>faults.push(e)});
      const device=app.device,actual=[],visible=[];
      let hardware;
      if(api==='webgpu'){
        const info=device.hardware.adapterInfo;
        hardware=info?{vendor:info.vendor,architecture:info.architecture,fallback:info.isFallbackAdapter}:{fallback:null};
      }else{
        const gl=device.hardware;
        const ext=gl.getExtension('WEBGL_debug_renderer_info');
        hardware=ext?gl.getParameter(ext.UNMASKED_RENDERER_WEBGL):'WebGL2';
      }
      const sample=new OffscreenCanvas(canvas.width,canvas.height).getContext('2d',{willReadFrequently:true});
      function expected(seed,index){
        let x=(seed+Math.imul(2654435769,index+1))>>>0;
        x=Math.imul(x^(x>>>16),2246822507);
        x=Math.imul(x^(x>>>13),3266489909);
        return (x^(x>>>16))>>>0;
      }
      async function verify(){
        sample.drawImage(canvas,0,0);
        const rendered=sample.getImageData(0,0,canvas.width,canvas.height).data;
        const data=await device.pixels();
        if(rendered.some((x,i)=>x!==data[i]))throw Error('Visible canvas or readback differs');
        if(manifest.id==='org.ink.field') {
          const seed=Math.min(4,actual.length+1);
          for(let i=0;i<data.length;i+=4){
            const pixel=i/4,x=pixel%512,y=Math.floor(pixel/512);
            const word=expected(seed,(y>>>3)*64+(x>>>3));
            if(data[i] !== (word&255) || data[i+1] !== ((word>>>8)&255) ||
                data[i+2] !== ((word>>>16)&255) || data[i+3]!==255)
                throw Error('Independent field pixel differs at '+x+','+y+' seed '+seed+' actual '+data.slice(i,i+4)+' expected '+word);
          }
        } else if(golden){
          if(await digest(data)!==golden[Math.min(actual.length,3)])throw Error('Estuary image differs at frame '+actual.length);
        } else if(data.some((x,i)=>x!==data[i%4]))throw Error('Unexpected swatch pixel');
        actual.push([...data.slice(0,4)]);visible.push(await digest(rendered));
      }
      for(const input of trace.slice(0,4)){await app.step(input);await verify();}
      if(golden){
        const rendered=await initial.context.startRendering();
        const pcm=rendered.getChannelData(0);
        if(!pcm.some(x=>Math.abs(x)>0.01)||pcm.slice(-300).some(x=>x!==0))throw Error('Estuary chime mismatch');
        const {bytes,recovered}=await initial.storage.load('season');
        if(recovered||bytes.length!==1||bytes[0]!==1)throw Error('Estuary save mismatch');
      }
      const before=await digest(await app.checkpoint());
      const old=device.hardware;
      let restored;
      if(api==='webgpu')old.destroy();
      else{
        const ext=old.getExtension('WEBGL_lose_context');
        if(!ext)throw Error('Missing WEBGL_lose_context');
        restored=new Promise(ok=>canvas.addEventListener('webglcontextrestored',ok,{once:true}));
        ext.loseContext();
        setTimeout(()=>ext.restoreContext(),100);
      }
      const deadline=performance.now()+6000;
      if(restored)await Promise.race([restored,new Promise((_,fail)=>setTimeout(()=>fail(Error('WebGL2 restore timed out')),6000))]);
      else while(device.available && performance.now()<deadline && device.hardware===old)await new Promise(r=>setTimeout(r,1));
      while(!device.available && performance.now()<deadline)await new Promise(r=>setTimeout(r,10));
      if(!device.available || (api==='webgpu' && old===device.hardware))throw Error('Device did not recover');
      await device.flush(true);await verify();
      if((await digest(await app.checkpoint()))!==before)throw Error('Rebuilding the renderer moved the model');
      await app.step(trace[4]);
      if(!app.closed)throw Error('Quit ignored');
      const snapshot=await digest(await app.checkpoint());
      await app.close();
      const other=document.createElement('canvas');document.body.append(other);
      const test=await createApplication(other,{...hosts(),api,live:false,onFault:e=>faults.push(e)});
      const packet=i=>({...trace[1+i%3],sequence:i});
      for(let i=0;i<32;i++)await test.step(packet(i));
      await test.device.flush();
      const costs=[];
      const start=performance.now();
      for(let i=0;i<frames;i++){
        const a=performance.now();
        await test.step(packet(i+32));
        costs.push(performance.now()-a);
      }
      await test.device.flush();
      await test.device.pixels();
      const elapsed_ms=performance.now()-start;
      const end=await digest(await test.checkpoint());
      await test.close();
      costs.sort((a,b)=>a-b);
      return {fixture:manifest.id,core:manifest.core_sha256,shader:manifest.shader_sha256,api,cpu:manifest.web_cpu,transfer:manifest.web_transfer,hardware,events,faults,actual,visible,snapshot,benchmark:{
        frames,elapsed_ms,throughput_ms:elapsed_ms/frames,p50_ms:costs[Math.floor(.5*frames)],p95_ms:costs[Math.floor(.95*frames)],
        p99_ms:costs[Math.floor(.99*frames)],max_ms:costs.at(-1),final_state:end}};
    },{api,trace,frames,golden});
    assert.equal(report.fixture,info.id);
    assert.equal(report.core,info.core_sha256);
    assert.equal(report.shader,info.shader_sha256);
    assert.deepEqual(report.faults,[]);
    if(golden){
      assert.deepEqual(report.events,Array(4).fill('weather'));
      assert.deepEqual(report.visible,[...golden,golden[3]]);
      assert.equal(report.snapshot,finalDigest);
    }else if(report.fixture==='org.ink.field')assert.deepEqual(report.events,Array(4).fill('advanced'));
    else {
    assert.equal(report.fixture,'org.ink.swatch');
    assert.deepEqual(report.events,['changed','changed','changed']);
    const blue=[0,0,255,255];
    assert.deepEqual(report.actual,[blue,[255,0,0,255],[0,255,0,255],blue,blue]);
    assert.equal(report.snapshot,'f4b7d8de9fb8291f9b5758056ca8a43149998827a70d4404d98a84f096e82bd2');
    }
    const checkpoint=checkpoints.get(report.fixture);
    if(checkpoint)assert.equal(checkpoint,report.benchmark.final_state);
    checkpoints.set(report.fixture,report.benchmark.final_state);
    if(histories.has(report.fixture))assert.deepEqual(histories.get(report.fixture),[report.visible,report.snapshot]);
    histories.set(report.fixture,[report.visible,report.snapshot]);
    if(report.fixture==='org.ink.swatch'){
    await page.goto(base+'/'+index+'/index.html?api='+api);
    await page.waitForFunction(()=>document.title==='Ink • Swatch' || document.getElementById('error').textContent);
    assert.equal(await page.title(),'Ink • Swatch');
    await page.locator('canvas:focus').waitFor({timeout:5000});
    await page.evaluate(()=>{window.changes=[];document.querySelector('canvas').addEventListener('ink-event',e=>window.changes.push(e.detail));});
    await page.keyboard.press('Space');
    await page.waitForFunction(()=>window.changes.length>0 || document.getElementById('error').textContent,null,{timeout:5000});
    // A WebGPU presentation texture expires at the end of the task. Observe
    // Chromium's composited result after rendering rather than a new texture.
    let red=false;
    for(let probe=0;probe<5&&!red;probe++){
      const image=await page.locator('canvas').screenshot({timeout:5000});
      red=await page.evaluate(async bytes=>{
        const bitmap=await createImageBitmap(new Blob([new Uint8Array(bytes)],{type:'image/png'}));
        const ctx=new OffscreenCanvas(1,1).getContext('2d');
        ctx.drawImage(bitmap,0,0,1,1);bitmap.close();
        const [r,g,b]=ctx.getImageData(0,0,1,1).data;
        return r===255 && g===0 && b===0;
      },Array.from(image));
    }
    assert.ok(red,'Keyboard changes the visible application');
    assert.equal(await page.locator('#error').textContent(),'');
    }
    assert.deepEqual(errors,[]);
    console.log(JSON.stringify({engine,browser:browser.version(),effects,...report}));
    await page.close();
  }
}finally{await browser?.close();server.close();}
