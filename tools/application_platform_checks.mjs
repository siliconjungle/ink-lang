// Runs in a test browser on the temporary, isolated origin established by the verifier.
export async function platformChecks(){
  const {BrowserStorage,AudioHost,pollPads}=await import('./platform.mjs');
  const {digest,AssetStore}=await import('./assets.mjs');
  const ok=(test,message)=>{if(!test)throw new Error(message);};
  const reject=async(task,message)=>{let caught=false;try{await task();}catch{caught=true;}ok(caught,message);};

  const store=new BrowserStorage();
  await reject(()=>store.store('../remote',[1]),'invalid key accepted');
  await reject(()=>store.store('invalid',[256]),'invalid byte accepted');
  await store.store('demo',[1,2,3]);await store.store('demo',[4,5]);
  ok((await store.load('demo')).bytes.join() ==='4,5','missing current generation');
  ok((await store.load('demo',{previous:true})).bytes.join()==='1,2,3','missing prior generation');
  const db=await store.database();
  await new Promise((ok,fail)=>{
    const tx=db.transaction('records','readwrite');
    const obj=tx.objectStore('records'),req=obj.get('demo');
    req.onsuccess=()=>{
      const damaged=req.result;damaged.current.bytes[0]^=1;obj.put(damaged,'demo');
    };
    tx.oncomplete=ok;tx.onabort=()=>fail(tx.error);
  });
  const recovered=await store.load('demo');
  ok(recovered.recovered && recovered.bytes.join()==='1,2,3','damaged save was accepted');
  await store.store('demo',[7,8,9]);
  ok((await store.load('demo')).bytes.join()==='7,8,9','failed to repair storage');
  await Promise.all([store.store('demo',[10]),store.store('demo',[11])]);
  const pair=[(await store.load('demo')).bytes[0],(await store.load('demo',{previous:true})).bytes[0]];
  ok(pair.sort((a,b)=>a-b).join()==='10,11','lost concurrent save');
  await store.close();

  const original=Uint8Array.from({length:140123},(_,i)=>i%251);
  const chunks=await Promise.all([0,65536,131072].map(start=>digest(original.slice(start,start+65536))));
  const file={name:'audio',kind:'audio',sha256:await digest(original),size:original.length,chunks};
  let network=0,corrupt=false;
  const load=async (url,{headers})=>{
    ++network;
    if(!headers.Range)return new Response(original);
    const [,a,b]=headers.Range.match(/^bytes=(\d+)-(\d+)$/).map(Number);
    const range=original.slice(a,b+1);
    if(corrupt)range[0]^=1;
    return new Response(range,{status:206,headers:{'Content-Range':'bytes '+a+'-'+b+'/'+original.length}});
  };
  const cache=new AssetStore({files:[file],load});
  const data=await cache.stream('audio',65533,8);
  ok(data.join()===original.slice(65533,65541).join(),'incorrect cross-chunk stream');
  corrupt=true;await reject(()=>cache.stream('audio',1,1),'accepted damaged chunk');corrupt=false;
  await reject(()=>cache.stream('audio',original.length-1,2),'read beyond asset');
  await Promise.all([cache.acquire('audio'),cache.acquire('audio')]);
  ok(network===3&&cache.retainedBytes===original.length,'failed to merge reads');
  cache.release('audio');ok(cache.retainedBytes===0,'retained released asset');
  cache.close();await reject(()=>cache.acquire('audio'),'asset read after close');

  const pads=new Map(),seen=[];
  const log=(kind,value)=>seen.push([kind,value]);
  const gamepad={index:0,connected:true,mapping:'standard',axes:[0.5,0,0,0],buttons:[{value:1}]};
  pollPads(pads,[gamepad],log);pollPads(pads,[gamepad],log);pollPads(pads,[],log);
  ok(seen.map(x=>x[0]).join()==='Controller,Axis,PadButton,Controller'&&seen.at(-1)[1].connected===false,'pad changes or ordering');

  // Same isolated transitions as the native gamepad fixture, including half pressure.
  seen.length=0;
  const fixture={...gamepad,axes:[0,0,0,0],buttons:Array.from({length:17},()=>({value:0}))};
  pollPads(pads,[fixture],log);
  let transitions=0;
  function sample(name,index,value){
    if(name==='Axis')fixture.axes[index]=value;
    else fixture.buttons[index].value=value;
    pollPads(pads,[fixture],log);
    pollPads(pads,[fixture],log);
    const [kind,event]=seen.at(-1);
    transitions++;
    ok(seen.length===transitions+1&&kind===name&&event.id===0
      &&event.index===index&&event.value===value,'controller transition '+transitions);
  }
  for(let i=0;i<4;i++)for(const v of [1,0,-1,0])sample('Axis',i,v);
  for(let i=0;i<17;i++){
    if(i===6||i===7)sample('PadButton',i,0.5);
    sample('PadButton',i,1);sample('PadButton',i,0);
  }
  ok(transitions===52,'controller layout');
  pollPads(pads,[],log);

  // A 4-sample PCM16 clip, decoded and mixed without opening a physical output.
  const wav=new Uint8Array(52), view=new DataView(wav.buffer);
  for(const [i,text] of [[0,'RIFF'],[8,'WAVEfmt '],[36,'data']])wav.set(new TextEncoder().encode(text),i);
  for(const [i,n] of [[4,44],[16,16],[24,48000],[28,96000],[40,8]])view.setUint32(i,n,true);
  for(const [i,n] of [[20,1],[22,1],[32,2],[34,16],[44,16384],[46,-16384],[48,8192],[50,-8192]])view.setInt16(i,n,true);
  const audioContext=new OfflineAudioContext(1,256,48000);
  const ended=[];
  const audio=new AudioHost({acquire:async()=>wav},(name,id)=>ended.push([name,id]),audioContext);
  await audio.play({id:7,asset:'tone',gain:0.5,looping:true});audio.stop(7);
  await audio.play({id:8,asset:'tone',gain:1,looping:false});audio.volume({id:8,gain:0.5});
  const result=(await audioContext.startRendering()).getChannelData(0);
  ok(result[0]===0.25 && result[1]===-0.25 && result[2]===0.125 && result[3]===-0.125 && result[4]===0,'PCM mix');
  await new Promise(r=>setTimeout(r,10));
  ok(ended.length===1&&ended[0].join()==='AudioEnded,8','missing or duplicated audio completion');
  await audio.close();
  return {storage:'recovered',range:'verified',controller:'synthetic',controller_transitions:transitions,audio:'offline'};
}
