#!/usr/bin/env python3
"""Offline complete-session controls for checked separate-library value links."""
import argparse
import gzip
import hashlib
import json
from pathlib import Path
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parents[2]


def run(args):
    return subprocess.check_output(list(map(str,args)),cwd=ROOT,text=True)


WORKER = r'''
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {performance} from 'node:perf_hooks';
import {pathToFileURL} from 'node:url';
const [modulePath,configPath,variant]=process.argv.slice(2);
const config=JSON.parse(fs.readFileSync(configPath));
const {items,keys,frames,churn}=config;
const expected=keys.map(key=>items.includes(key));
let libraries,api,input,original;
const times={},start=performance.now();
const loaded=await import(pathToFileURL(modulePath));
if(variant==='whole')api=loaded;
else libraries=loaded.libraries;
times.import_ms=performance.now()-start;
const ingress=performance.now();
if(api){input=api.compiledValues.step.params[0].capture({items});}
else{input=libraries.a.compiledValues.pass.params[0].capture({items});}
original=input;
times.ingress_ms=performance.now()-ingress;
const results=[];
const invocationStart=performance.now();
for(let i=0;i<frames;i++){
 const keyIndex=i%keys.length,key=keys[keyIndex];
 if(churn){
  // A distinct immutable input per frame; cache exhaustion must keep executing.
  input=api?api.compiledValues.step.params[0].capture({items:[...items]}):
   libraries.a.compiledValues.pass.params[0].capture({items:[...items]});
 }
 let value;
 if(api){
  const k=api.compiledValues.step.params[1].capture(key);
  value=api.compiledValues.step.result.materialize(api.callCompiled('step',[input,k]));
 }else{
  const {a,b,c}=libraries;
  const first=a.callCompiled('pass',[input]);
  let second,output;
  if(variant==='linked'){
   second=b.linkedValues.from_a.call(first);
   const k=c.compiledValues.contains.params[1].capture(key);
   output=c.linkedValues.from_b.call(second,[k]);
  }else{
   const transported=variant==='wire'?
    b.compiledValues.copy.params[0].decodeCompact(a.compiledValues.pass.result.encodeCompact(first)):
    b.compiledValues.copy.params[0].capture(a.compiledValues.pass.result.materialize(first));
   second=b.callCompiled('copy',[transported]);
   const next=variant==='wire'?
    c.compiledValues.contains.params[0].decodeCompact(b.compiledValues.copy.result.encodeCompact(second)):
    c.compiledValues.contains.params[0].capture(b.compiledValues.copy.result.materialize(second));
   const k=c.compiledValues.contains.params[1].capture(key);
   output=c.callCompiled('contains',[next,k]);
  }
  value=c.compiledValues.contains.result.materialize(output);
 }
 assert.equal(value,expected[keyIndex],`frame ${i}`);results.push(value);
 if(i===0)times.first_ms=performance.now()-invocationStart;
}
times.calls_ms=performance.now()-invocationStart;
const stats=variant==='linked'?{
 b:libraries.b.linkedValues.from_a.stats(),c:libraries.c.linkedValues.from_b.stats()}:null;
const teardown=performance.now();
if(variant==='linked'){
 libraries.b.linkedValues.from_a.clear();libraries.c.linkedValues.from_b.clear();
 assert.equal(libraries.b.linkedValues.from_a.stats().admissions,0);
}
input=null;original=null;
times.teardown_ms=performance.now()-teardown;
times.session_ms=performance.now()-start;
// Detachment conformance is outside the measured session.
const codec=api?api.compiledValues.step.params[0]:libraries.a.compiledValues.pass.params[0];
const handle=codec.capture({items}),owned=codec.materialize(handle);owned.items.fill(123);
assert.deepEqual(codec.materialize(handle),{items});
process.stdout.write(JSON.stringify({times,rss:process.resourceUsage().maxRSS,stats,results}));
'''


def acquire(compiler,output,sizes,processes):
    output.mkdir(parents=True,exist_ok=False)
    (output/'worker.mjs').write_text(WORKER)
    (output/'storage-retention.json').write_text(json.dumps(dict(schema=1,keep=[dict(path='.',reason='Active complete-library acquisition; retain until durable sources/results and all workers finish.')],safe_to_remove=[]),indent=2)+'\n')
    inputs=[compiler,Path(__file__),ROOT/'knowledge/libraries/invariant-values.ink',ROOT/'knowledge/libraries/sorted_word_queries.ink']
    fingerprints={str(p):hashlib.sha256(p.read_bytes()).hexdigest()for p in inputs}
    library=(ROOT/'knowledge/libraries/invariant-values.ink').resolve()
    queries=(ROOT/'knowledge/libraries/sorted_word_queries.ink').resolve()
    sources={
     'a':f'module a;import {json.dumps(str(library))} as shared;fn pass(model:shared.SortedWords)->shared.SortedWords{{return model;}}',
     'b':f'module b;import {json.dumps(str(library))} as shared;fn copy(model:shared.SortedWords)->shared.SortedWords{{return model;}}',
     'c':f'module c;import {json.dumps(str(library))} as shared;import {json.dumps(str(queries))} as queries;fn contains(model:shared.SortedWords,key:u32)->Bool{{return queries.contains(model,key);}}',
    }
    for name,source in sources.items():(output/(name+'.ink')).write_text(source+'\n')
    (output/'whole.ink').write_text(f'module whole;import {json.dumps(str(library))} as shared;import "a.ink" as a;import "b.ink" as b;import "c.ink" as c;fn step(model:shared.SortedWords,key:u32)->Bool{{return c.contains(b.copy(a.pass(model)),key);}}\n')
    builds={}
    for variant in ['object','linked','whole']:
        destination=output/variant
        if variant=='whole':command=[compiler,'build',output/'whole.ink','--target','javascript','-o',str(destination)+'.mjs']
        else:
            packet=dict(schema=1,libraries=[dict(name=n,source=n+'.ink')for n in sources],links=[])
            if variant=='linked':packet['links']=[
                dict(name='from_a',source='a',source_endpoint=dict(function='pass',parameter=None),target='b',target_function='copy',target_parameter=0),
                dict(name='from_b',source='b',source_endpoint=dict(function='copy',parameter=None),target='c',target_function='contains',target_parameter=0)]
            packet_path=output/(variant+'.json');packet_path.write_text(json.dumps(packet))
            command=[compiler,'build-libraries',packet_path,'-o',destination]
        before=time.monotonic();run(command);seconds=time.monotonic()-before
        files=[Path(str(destination)+'.mjs'),Path(str(destination)+'.mjs.plan.json')]if variant=='whole'else sorted(destination.iterdir())
        blobs=[p.read_bytes()for p in files]
        builds[variant]=dict(seconds=seconds,bytes=sum(map(len,blobs)),gzip_bytes=sum(len(gzip.compress(b,compresslevel=9,mtime=0))for b in blobs),files={p.name:dict(bytes=len(b),sha256=hashlib.sha256(b).hexdigest())for p,b in zip(files,blobs)})
    builds['wire']=builds['object']
    rows=[]
    for count in sizes:
        # Duplicate values, absent gaps, empty input and the maximum word.
        items=sorted([i//2*3 for i in range(max(0,count-1))]+([4294967295]if count else[]))
        keys=[0,1,3,7,4294967295,4294967294,(items[len(items)//2]if items else 4)]
        for frames,churn in [(0,False),(1,False),(32,False)]+([(300,True)]if count==64 else[]):
            config=output/f'config-{count}-{frames}-{int(churn)}.json';config.write_text(json.dumps(dict(items=items,keys=keys,frames=frames,churn=churn)))
            # The independent reference checks all distinct expected outputs;
            # workers also check every invocation against host membership.
            args=output/'arguments.json'
            for key in keys:
                args.write_text(json.dumps([dict(items=items),key]))
                actual=json.loads(run([compiler,'run',output/'whole.ink','step',args,'--evaluation-budget','1000000000']))
                if actual != (key in items):raise ValueError('independent complete reference mismatch')
            row=dict(count=count,frames=frames,churn=churn,pairs=[])
            for process in range(processes):
                pair={}
                variants=['object','wire','linked','whole']
                # Rotate ordering across fresh-process rounds.
                variants=variants[process%4:]+variants[:process%4]
                for variant in variants:
                    module=Path(str(output/'whole')+'.mjs')if variant=='whole'else output/('object'if variant=='wire'else variant)/'entry.mjs'
                    pair[variant]=json.loads(run(['node',output/'worker.mjs',module,config,variant]))
                row['pairs'].append(pair)
            rows.append(row)
            report=dict(schema=1,rows=rows,builds=builds,inputs=fingerprints,node=run(['node','--version']).strip(),processes=processes,
                        scope='Offline pure immutable libraries, whole-source linking control, object/compact-wire controls; complete import/capture/call/consume/clear sessions. Host oracle allocation and post-session detachment outside timing. Shared host and warm filesystem; RSS includes input/oracle. Build acquisitions are single observations. No automatic selection or universal performance claim.')
            (output/'results.json').write_text(json.dumps(report,indent=2)+'\n')
            print(json.dumps(dict(count=count,frames=frames,churn=churn,median_session_ms={v:statistics.median(p[v]['times']['session_ms']for p in row['pairs'])for v in ['object','wire','linked','whole']})),flush=True)
    if any(hashlib.sha256(Path(p).read_bytes()).hexdigest()!=h for p,h in fingerprints.items()):raise ValueError('acquisition input changed')


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--sizes',default='0,4,64,4096,16384');parser.add_argument('--processes',type=int,default=5)
    args=parser.parse_args();sizes=list(map(int,args.sizes.split(',')))
    if not 1<=args.processes<=16 or any(not 0<=n<=16384 for n in sizes):raise ValueError('acquisition bounds')
    acquire(args.compiler.resolve(),args.output.resolve(),sizes,args.processes)
