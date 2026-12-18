// Local, fresh-process catalog verification. Node independently authors
// signatures over compact typed JSON. No key material is written to disk.
import assert from 'node:assert/strict';
import {createHash,generateKeyPairSync,sign} from 'node:crypto';
import {mkdtempSync,readFileSync,rmSync,writeFileSync,statSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {execFileSync} from 'node:child_process';
const binaries=process.argv.slice(2).map(path=>resolve(path));
if(!binaries.length)throw Error('usage: node tools/bench_package_registry.mjs INK [INK...]');
const workers=(process.env.INK_SIGNATURE_WORKERS??binaries.map(()=>1).join(',')).split(',').map(Number);
if(workers.length!==binaries.length||!workers.every(n=>Number.isInteger(n)&&n>=1&&n<=16))throw Error('one worker count per binary is required');
const runs=Number(process.env.INK_REGISTRY_ROUNDS??9);
if(!Number.isSafeInteger(runs)||runs<1||runs>200)throw Error('invalid rounds');
const tmp=mkdtempSync(join(tmpdir(),'ink-catalog-'));
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
function signer(){
  const {privateKey,publicKey}=generateKeyPairSync('ed25519');
  const id=publicKey.export({type:'spki',format:'der'}).subarray(-32).toString('hex');
  const signature=(kind,payload)=>sign(null,Buffer.from('ink.'+kind+'.v1\0'+JSON.stringify(payload)),privateKey).toString('hex');
  return {id,signature};
}
const run=(binary,...args)=>execFileSync(binary,args,{timeout:60000,encoding:'utf8'});
try {
  const root=signer(),author=signer(),issued=Math.floor(Date.now()/1000);
  const trust=i=>join(tmp,'trust-'+i+'.json'),sample=join(tmp,'sample.inkpkg'),head=join(tmp,'catalog.json');
  run(binaries[0],'package','pack','examples/packages/counter','-o',sample);
  const archive=JSON.parse(readFileSync(sample));
  const name=archive.root.manifest.name,registry='ephemeral.test';
  for(const [i,n] of workers.entries()){
    const policy={format:1,registry,authority:root.id,min_sequence:1,max_age_seconds:3600,max_archive_bytes:8388608};
    if(n!==1)policy.signature_workers=n;
    writeFileSync(trust(i),JSON.stringify(policy));
  }
  const catalog={format:1,registry,authority:root.id,sequence:1,issued,expires:issued+3600,grants:[{package:name,publisher:author.id}],releases:[],revoked_publishers:[],revoked_archives:[]};
  let expected;
  for(const size of [1,32,512,2048]){
    while(catalog.releases.length<size){
      const version='1.0.'+catalog.releases.length;
      archive.root.manifest.version=version;
      const bytes=Buffer.from(JSON.stringify(archive));
      const ref={name,version,unit_sha256:hash(JSON.stringify(archive.root))};
      const release={format:1,publisher:author.id,package:ref,sha256:hash(bytes),bytes:bytes.byteLength,dependencies:[]};
      if(!catalog.releases.length){writeFileSync(sample,bytes);expected=release;}
      catalog.releases.push({release,signature:author.signature('release',release)});
    }
    catalog.sequence++;
    writeFileSync(head,JSON.stringify({catalog,signature:root.signature('catalog',catalog)}));
    const records=binaries.map(()=>[]);
    for(let round=0;round<=runs;round++)for(let j=0;j<binaries.length;j++){
      const i=(j+round)%binaries.length;
      const start=performance.now();
      const out=run(binaries[i],'registry','verify',sample,'--source',tmp,'--trust',trust(i),'--cache',join(tmp,'cache'+i));
      const ms=performance.now()-start;
      const verified=JSON.parse(out);
      assert.equal(verified.sequence,catalog.sequence);assert.deepEqual(verified.release,expected);
      if(round)records[i].push(ms);
    }
    const trials=records.map(hist=>{
      const sorted=hist.slice().sort((a,b)=>a-b);
      return {p50_ms:sorted[Math.floor(.5*runs)],p95_ms:sorted[Math.floor(.95*runs)],samples_ms:hist};
    });
    console.log(JSON.stringify({size,catalog_bytes:statSync(head).size,runs,workers,sha256:expected.sha256,trials}));
  }
} finally {
  rmSync(tmp,{recursive:true,force:true});
}
