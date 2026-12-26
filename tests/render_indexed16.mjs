// Exercise the actual WebGPU frame host with CPU-provided indexed packets.
// No GPU or game dependency is needed for checks of draw order and bounds.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';

const source=await readFile(new URL('../hosts/render/webgpu.mjs',import.meta.url),'utf8');
const draw={vertices:0,instances:0,packed_count:'packets',index16:'mesh'};
const pass={draw,bindings:[],vertex:'meshCorner',fragment:'paint',topology:'Triangles',
    attachments:[{load:false,target:'surface',rgba:255,clear_parameter:null}]};
const frame={textures:[],passes:[pass,{...pass,draw:{vertices:3,instances:1,packed_count:null}}]};
const src='const frame='+JSON.stringify(frame)+',shader="";\n'+source;
const {validateIndexed16,createRenderFrame}=await import('data:text/javascript;base64,'+Buffer.from(src).toString('base64'));

test('an indexed draw validates firstIndex in halfwords, baseVertex and aggregate work',()=>{
  for(const invalid of [
    [],[4097],[1,3,1,0,0],[1,3,2,2,0,0],[1,0,2,1,0,0],[1,3,0,1,0,0],
    [1,4,1,0,0,0],[1,3,1,0,2147418113,0],[1,3,1,0,0,1],
    [2,3,20000000,0,0,0,3,3000000,0,0,0]
  ])assert.throws(()=>validateIndexed16(Uint32Array.from(invalid),2),RangeError);
  validateIndexed16(Uint32Array.of(1,3,2,1,2147418112,0),2);
  validateIndexed16(Uint32Array.of(0),0);
  const full=new Uint32Array(1+4096*5);
  full[0]=4096;
  for(let i=1;i<full.length;i+=5)full.set([3,1,0,0,0],i);
  validateIndexed16(full,2);
});

test('a resident u16 index stream accepts short packet updates and ordered views',async t=>{
  const old=Object.getOwnPropertyDescriptor(globalThis,'GPUBufferUsage');
  Object.defineProperty(globalThis,'GPUBufferUsage',{value:{INDEX:16},configurable:true});
  t.after(()=>old?Object.defineProperty(globalThis,'GPUBufferUsage',old):delete globalThis.GPUBufferUsage);
  const device={
    limits:{maxTextureDimension2D:4096},
    createShaderModule(){},createBindGroupLayout(){},createPipelineLayout(){},
    createRenderPipelineAsync(){},createBindGroup(){},
  };
  const renderer=await createRenderFrame(device,'rgba8unorm',960,540);
  t.after(()=>renderer.close());
  const mesh={size:16,usage:16},packets=Uint32Array.of(2,3,1,1,65536,0,3,4,5,131072,0);
  assert.throws(()=>renderer.bind({mesh}),/Missing indexed/);
  assert.throws(()=>renderer.bind({mesh:{usage:0,size:16}},{packets}),/Missing indexed/);
  const bindings=renderer.bind({mesh},{packets}),out=[];
  const encoder={beginRenderPass(){
    return {
      setViewport(){},setScissorRect(){},setPipeline(){},setBindGroup(){},end(){},
      setIndexBuffer(buffer,format){assert.equal(buffer,mesh);assert.equal(format,'uint16');},
      drawIndexed(...args){out.push(args);},draw(...args){out.push(args);},
    };
  }};
  renderer.draw(encoder,{},bindings);
  packets[0]=0;
  renderer.draw(encoder,{},bindings);
  packets.set([1,6,2,0,0,0]);
  renderer.draw(encoder,{},bindings);
  assert.deepEqual(out,[[3,1,1,65536,0],[3,4,5,131072,0],[3,1],[3,1],[6,2,0,0,0],[3,1]]);
  packets[3]=3;
  assert.throws(()=>renderer.draw(encoder,{},bindings),/indexed triangle/);
  assert.equal(out.length,6);
});
