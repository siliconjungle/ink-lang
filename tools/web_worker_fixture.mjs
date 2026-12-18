// Test-only loopback host. Only allowlisted public SDK files are served.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createServer} from 'node:http';
import {createRequire} from 'node:module';
import {join} from 'node:path';

export async function inBrowser(engine, sdk, entry, exercise, f) {
  const engines = createRequire(new URL('../bench/gpu/package.json',import.meta.url))('playwright-core');
  assert(['chromium','firefox','webkit'].includes(engine));
  const files = new Map([entry,'channel.mjs','checkpoints.mjs','worker.mjs','identity.mjs','ink-sandbox.wasm']
    .map(name=>['/'+name,readFileSync(join(sdk,name))]));
  const server=createServer((req,res)=>{
    if(req.url==='/'){
      res.writeHead(200,{'Content-Type':'text/html',
        'Content-Security-Policy':"default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; img-src data:"})
        .end('<link rel="icon" href="data:,"><title>Ink worker check</title>');
    }else if(files.has(req.url)){
      res.writeHead(200,{'Content-Type':req.url.endsWith('.wasm')?'application/wasm':'text/javascript'})
        .end(files.get(req.url));
    }else res.writeHead(404).end();
  });
  await new Promise((ok,error)=>server.on('error',error).listen(0,'127.0.0.1',ok));
  const base='http://127.0.0.1:'+server.address().port+'/';
  let browser;
  try {
    const launch = {headless:true};
    if(engine==='chromium'){
      launch.chromiumSandbox=true;
      launch.executablePath=process.env.INK_CHROME??(process.platform==='darwin'?'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome':undefined);
    }
    browser=await engines[engine].launch(launch);
    const page=await browser.newPage();
    const errors=[];
    page.on('pageerror',e=>errors.push(e.message));
    await page.goto(base);
    const result=await page.evaluate(exercise,{moduleURL:base+entry,fixture:f});
    assert.deepEqual(errors,[]);
    return {engine,version:browser.version(),...result};
  } finally {
    await browser?.close();
    server.close();
  }
}
