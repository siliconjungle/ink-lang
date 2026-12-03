import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';

const [chrome, variant = 'after', output = `${variant}-browser.json`] = process.argv.slice(2);
if (!chrome || !['before', 'after'].includes(variant)) throw Error('Expected CHROME before|after [OUTPUT]');
const root = path.dirname(fileURLToPath(import.meta.url));
const driver = process.env.INK_PLAYWRIGHT_MODULE ?? 'playwright-core';
const {chromium} = await import(driver.startsWith('/') ? pathToFileURL(driver).href : driver);
const server = http.createServer(async (req, res) => {
  res.setHeader('Cross-Origin-Opener-Policy', 'same-origin');
  res.setHeader('Cross-Origin-Embedder-Policy', 'require-corp');
  try {
    const pathname = new URL(req.url, 'http://localhost').pathname;
    if (pathname === '/') { res.setHeader('Content-Type', 'text/html'); res.end('<!doctype html><title>Literal staging conformance</title>'); return; }
    const filename = path.resolve(root, '.' + pathname);
    if (!filename.startsWith(root + path.sep)) throw Error('Outside fixture');
    res.setHeader('Content-Type', filename.endsWith('.mjs') ? 'text/javascript' : filename.endsWith('.wasm') ? 'application/wasm' : 'application/json');
    res.end(await fs.readFile(filename));
  } catch { res.statusCode = 404; res.end(); }
});
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
let browser;
const result = {schema: 1, status: 'failed', variant, platform: process.platform,
  scope: 'Exact original frozen scalar program and 640 independently evaluated full-width binary32 cases on JavaScript, actual Rust-Wasm and required device execution. No full application, training-history, rendered-image, platform export or performance acceptance.'};
try {
  browser = await chromium.launch({executablePath: chrome, headless: true, args: ['--enable-unsafe-webgpu', ...(process.platform === 'linux' ? ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'] : [])]});
  result.browser = browser.version();
  const page = await browser.newPage();
  page.on('console', message => console.error('page:', message.text()));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  Object.assign(result, await page.evaluate(async variant => {
    const cases = await (await fetch('/cases.json')).json();
    if (cases.length !== 640) throw Error('Expected all 640 reference cases');
    const base = new URL(`/${variant}/bundle/`, location.href);
    const {loadInk} = await import(new URL('ink-gpu.mjs', base));
    const host = await loadInk(base);
    const bits = value => {
      if (value && typeof value === 'object' && Object.hasOwn(value, 'F32Bits')) return Number(value.F32Bits);
      const view = new DataView(new ArrayBuffer(4)); view.setFloat32(0, value, true); return view.getUint32(0, true);
    };
    const backends = [], compiledGraphs = host.manifest.functions.map(f => ({name: f.name, nodes: f.graph?.nodes.length ?? 0}));
    try {
      for (const backend of ['javascript', 'cpu', 'gpu-required']) {
        const started = performance.now();
        for (let i = 0; i < cases.length; i++) {
          const entry = cases[i];
          const reply = await host.call(entry.function, entry.args, {backend});
          if (backend === 'gpu-required' && reply.backend !== 'gpu') throw Error('Required device execution fell back');
          const got = bits(reply.value), want = entry.expected.F32Bits;
          if (got !== want) throw Error(`${backend} case ${i}: raw bits ${got} != ${want}`);
          if (i % 160 === 0) console.log(`${backend} ${i}/${cases.length}`);
        }
        backends.push({backend, cases: cases.length, elapsed_ms: performance.now() - started});
      }
    } finally { await host.dispose(); }
    return {status: 'passed', comparisons: cases.length * 3, gpu_calls: cases.length, backends, compiledGraphs};
  }, variant));
  assert.equal(result.status, 'passed');
} catch (error) { result.error = String(error?.stack ?? error); process.exitCode = 1; }
finally {
  await browser?.close(); await new Promise(resolve => server.close(resolve));
  await fs.writeFile(path.resolve(root, output), JSON.stringify(result, null, 2) + '\n');
  console.log(JSON.stringify(result));
}
