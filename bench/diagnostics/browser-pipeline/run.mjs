// Exact failing WGSL, isolated from the preceding application history.
import fs from 'node:fs/promises';
import http from 'node:http';
import {createHash} from 'node:crypto';
import {pathToFileURL} from 'node:url';

const [chrome, output = 'pipeline.json'] = process.argv.slice(2);
if (!chrome) throw Error('Chrome executable required');
const modulePath = process.env.INK_PLAYWRIGHT_MODULE ?? 'playwright-core';
const {chromium} = await import(modulePath.startsWith('/') ? pathToFileURL(modulePath).href : modulePath);
const code = await fs.readFile(new URL('f8.wgsl', import.meta.url), 'utf8');
const binding = JSON.parse(await fs.readFile(new URL('inputs.json', import.meta.url), 'utf8'));
const digest = createHash('sha256').update(code).digest('hex');
if (digest !== binding.shader_sha256) throw Error('Frozen shader input changed');
const server = http.createServer((req, res) => {
  if (req.url === '/f8.wgsl') { res.setHeader('Content-Type', 'text/plain'); res.end(code); }
  else if (req.url === '/') { res.setHeader('Content-Type', 'text/html'); res.end('<!doctype html><title>Pipeline diagnostic</title>'); }
  else { res.statusCode = 404; res.end(); }
});
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
const args = ['--enable-unsafe-webgpu', ...(process.platform === 'linux' ? ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'] : [])];
let browser;
const result = {schema: 1, status: 'failed', shader_sha256: digest, platform: process.platform, args,
  scope: 'Isolated compilation of the exact retained failing shader. No full history, correctness, FPS, CI-gate or driver-fix acceptance.'};
try {
  browser = await chromium.launch({executablePath: chrome, headless: true, args});
  result.browser = browser.version();
  const page = await browser.newPage();
  page.on('console', message => console.error('page:', message.text()));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  result.pipeline = await page.evaluate(async () => {
    const adapter = await navigator.gpu.requestAdapter();
    if (!adapter) throw Error('WebGPU adapter unavailable');
    const limits = adapter.limits;
    const device = await adapter.requestDevice({requiredLimits: {
      maxStorageBufferBindingSize: Math.min(limits.maxStorageBufferBindingSize, 268435456),
      maxBufferSize: Math.min(limits.maxBufferSize, 268435456),
      maxStorageBuffersPerShaderStage: limits.maxStorageBuffersPerShaderStage,
    }});
    try {
      device.lost.then(info => console.error('device lost:', info.reason, info.message));
      const info = adapter.info;
      console.log('adapter:', JSON.stringify({vendor: info.vendor, architecture: info.architecture, device: info.device, description: info.description}));
      const code = await (await fetch('/f8.wgsl')).text();
      device.pushErrorScope('validation'); device.pushErrorScope('out-of-memory');
      const layout = device.createBindGroupLayout({entries: [true, true, false].map((readonly, binding) => ({
        binding, visibility: GPUShaderStage.COMPUTE, buffer: {type: readonly ? 'read-only-storage' : 'storage'},
      }))});
      const started = performance.now();
      const pipeline = await device.createComputePipelineAsync({
        layout: device.createPipelineLayout({bindGroupLayouts: [layout]}),
        compute: {module: device.createShaderModule({code}), entryPoint: 'main'},
      });
      const oom = await device.popErrorScope(), validation = await device.popErrorScope();
      if (oom || validation) throw Error(oom?.message ?? validation.message);
      if (!pipeline) throw Error('Missing compiled pipeline');
      return {compiled: true, elapsed_ms: performance.now() - started,
        adapter: {vendor: info.vendor, architecture: info.architecture, device: info.device, description: info.description}};
    } finally { device.destroy(); }
  });
  result.status = 'compiled';
} catch (error) {
  result.error = String(error?.stack ?? error);
  process.exitCode = 1;
} finally {
  await browser?.close();
  await new Promise(resolve => server.close(resolve));
  await fs.writeFile(output, JSON.stringify(result, null, 2) + '\n');
  console.log(JSON.stringify(result));
}
