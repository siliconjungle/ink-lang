// Independent reference for the public Estuary input trace. This imports no
// generated math, renderers or Ink modules. Use the fixed event sequence to
// check actor state, terrain constraints, neighbours, transfers and all pixels.
import {createHash} from 'node:crypto';
import assert from 'node:assert/strict';

export const estuary='org.ink.estuary';
export const finalDigest='c486525a89895c570581c7de2f16296724aa063160085f7fff0813e6e73c3eb4';
function random(key,index){
  let h=(key+Math.imul(0x9e3779b9,index+1))>>>0;
  h=Math.imul(h^(h>>>16),0x85ebca6b);
  h=Math.imul(h^(h>>>13),0xc2b2ae35);
  return (h^(h>>>16))>>>0;
}
function terrain(key,x,y,noise){
  if(x>=25&&x<=29&&y>=29&&y<=33)return 6;
  if(x>=19&&x<=43&&[31,32].includes(y))return 6;
  if(Math.abs(x-32)<=2)return 0;
  const distance=Math.min((x-16)**2+(y-37)**2,(x-49)**2+(y-23)**2);
  const shore=distance+random(key,Math.floor(x/4)+16*Math.floor(y/4))%64+noise%32;
  return shore>369?0:shore>308?1:shore>265?2:shore>198?3:(noise&768)?4:5;
}
function update(old,tick,season){
  const result=[];
  const key=random(9731,season);
  for(let y=0;y<64;y++)for(let x=0;x<64;x++){
    const i=y*64+x,n=random(key,i),type=terrain(key,x,y,n);
    const height=j=>(old[j]??0)%256;
    const neighbours=[-1,1,-64,64].reduce((s,d)=>s+height(i+d),0);
    const t=random(tick,i);
    let level=(x*y===0||x===63||y===63||t%1024===0)?t%128:Math.floor((4*height(i)+neighbours)/8);
    if(season&&Math.abs(x-32)<=2&&y>=24&&y<=27)level=255;
    const tint=(n>>>8)%16, phase=(tick+(n>>>16))%16;
    result.push((type<2?level:0)+256*type+4096*tint+65536*phase);
  }
  assert.equal((result[31*64+32]>>>8)&15,6);
  assert.equal((result[25*64+32]>>>8)&15,0);
  if(season)assert.equal(result[25*64+32]&255,255);
  return result;
}

export function estuaryFrames(){
  let previous=[];
  const frames=[];
  for(let i=0;i<5;i++){
    const version=String(i+1), events=[], commands=[];
    if(i===4)commands.push({type:'Quit'});
    else {
      previous=update(previous,i+1,i);
      events.push({channel:'weather',commit:version,position:'0',value:i});
      commands.push({type:'Upload',value:{name:'words',words:previous}});
      if(i===1){
        commands.push({type:'Play',value:{id:1,asset:'chime',gain:0.125,looping:false}});
        commands.push({type:'Store',value:{token:1,key:'season',bytes:[1]}});
      }
    }
    frames.push({version,events,commands,present:i!==4});
  }
  return frames;
}

// Fill whole tiles, in contrast to the shader's per-fragment lookup.
export function estuaryImage(frame){
  const image=Buffer.alloc(1024*1024*4);
  const grid=frame.commands[0].value.words;
  for(const [i,tile] of grid.entries()){
    const id=(tile>>>8)&15, fleck=(tile>>>12)&15, phase=tile>>>16;
    const foam=(tile&255)>>>1,half=foam>>>1;
    const colors=[[14+half,57+foam,85+foam],[35+foam,111+foam,128+half],[232,197,143],
      [166,181,112],[83,141,101],[83,141,101],[175,102,64]];
    const originX=(i%64)*16,originY=Math.floor(i/64)*16;
    for(let y=0;y<16;y++)for(let x=0;x<16;x++){
      let [r,g,b]=colors[id];
      if(id<2&&y===fleck&&(x+phase)%16<6){r+=22;g+=17;b+=15;}
      if((id===4||id===5)&&(x+fleck+2*y)%23===0)[r,g,b]=[125,170,105];
      if(id===5){
        if((x-8)**2+(y-7)**2<48)[r,g,b]=[26,77,74];
        if((x-8)**2+(y-5)**2<32)[r,g,b]=[44,110,81];
      }
      if(id===6){
        if(x%4&&y)[r,g,b]=[217,154,88];
        if([416,432].includes(originX)&&[480,496].includes(originY))[r,g,b]=[244,85,56];
      }
      const p=4*((originY+y)*1024+originX+x);
      image[p]=r;image[p+1]=g;image[p+2]=b;image[p+3]=255;
    }
  }
  return image;
}

export function estuaryHashes(){
  return estuaryFrames().slice(0,4).map(f=>createHash('sha256').update(estuaryImage(f)).digest('hex'));
}
