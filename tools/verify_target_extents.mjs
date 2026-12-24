// ink build-app tests/target_extents.ink configuration step --frame frame --target all -o <bundle>
// node tools/verify_target_extents.mjs <bundle> (after installing bench/gpu dependencies)
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';

const {chromium}=createRequire(new URL('../bench/gpu/package.json',import.meta.url))('playwright-core');
if (!process.argv[2]) throw Error('Expected a target_extents application bundle');
const app=resolve(process.argv[2]);
const meta=JSON.parse(await readFile(join(app,'app.json')));
assert.equal(meta.id,'org.ink.extents');
const dir=await mkdtemp(join(tmpdir(),'ink-target-extents-'));
const expected=Buffer.alloc(64*48*4,255);
try {
  const trace=join(dir,'inputs.json');
  const replay=join(dir,'replay');
  await writeFile(trace,JSON.stringify([{sequence:0,dt:0,events:[]},{sequence:1,dt:0.016,events:[]}]));
  const file=process.platform==='win32'?'ink-application.exe':'ink-application';
  const log=execFileSync(join(app,'bin',file),['--replay-recovery',trace,replay],{encoding:'utf8'});
  assert.equal(JSON.parse(log).recovered,true);
  for (const name of ['frame-000000.rgba','frame-000001.rgba']) {
    assert.ok((await readFile(join(replay,name))).equals(expected),'Native render did not preserve both depth layers');
  }
  console.log('Native replay and recovery passed');
} finally {
  await rm(dir,{recursive:true,force:true});
}
const args=process.platform==='darwin'?['--enable-gpu','--use-angle=metal']:[];
const browser=await chromium.launch({args});
try {
  for (const api of ['webgpu','webgl2']) {
    const page=await browser.newPage();
    const origin='http://127.0.0.1';
    await page.route('**/*',async route=>{
      const url=new URL(route.request().url());
      if(url.origin!==origin) return route.abort();
      if(url.pathname==='/') return route.fulfill({contentType:'text/html',body:'<canvas></canvas>'});
      if(!/^\/[a-z-]+\.mjs$/.test(url.pathname)) return route.abort();
      return route.fulfill({contentType:'text/javascript',path:join(app,'web',url.pathname.slice(1))});
    });
    await page.goto(origin+'/');
    const differences=await page.evaluate(async api=>{
      const {createDevice}=await import('./device.mjs');
      const canvas=document.querySelector('canvas');
      const device=await createDevice(canvas,null,{api});
      try {
        const out=[];
        for(let i=0;i<2;i++){
          await device.flush(true);
          const pixels=await device.pixels();
          if(pixels.length!==64*48*4) throw Error('Invalid dimensions');
          out.push(pixels.reduce((n,v)=>n+Number(v!==255),0));
        }
        return out;
      } finally {device.close();}
    },api);
    assert.deepEqual(differences,[0,0],api);
    console.log(api,'both frames matched');
    await page.close();
  }
} finally {await browser.close();}
