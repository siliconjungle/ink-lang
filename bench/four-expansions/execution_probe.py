#!/usr/bin/env python3
"""Acquire runtime schedules, select offline, and test fresh held-out sessions."""
import argparse
import hashlib
import json
import platform
from pathlib import Path
import random
import statistics
import subprocess
import sys

ROOT=Path(__file__).resolve().parents[2]
sys.path[:0]=[str(ROOT/'planner'),str(ROOT/'knowledge')]
from ink_knowledge import canonical
from ink_planner.execution_recordings import import_recordings
from ink_planner.representation_selection import rank


def digest(path):return hashlib.sha256(path.read_bytes()).hexdigest()


def artifact_scope(files):
    result=hashlib.sha256()
    for file in files:result.update(file.name.encode()+b'\0'+file.read_bytes()+b'\0')
    return result.hexdigest()


class Observations:
    def __init__(self,rows):self.rows=rows
    def observations(self,program,plans,target,workload):
        return [r for r in self.rows if r['program']==program and r['plan']in plans and r['target']==target and r['workload']==workload]


def acquire(compiler,base,output,train=5,heldout=3,cells=None):
    output.mkdir(parents=True,exist_ok=False)
    (output/'storage-retention.json').write_text(json.dumps(dict(schema=1,keep=[dict(path='.',reason='Active complete-cost acquisition; retain until sources/results are durable and workers finish.')],safe_to_remove=[]),indent=2)+'\n')
    files=[compiler,Path(__file__),ROOT/'bench/four-expansions/lifecycle_worker.mjs',ROOT/'runtime/hosts/execution-lifecycle.mjs',ROOT/'planner/ink_planner/execution_lifecycle.py',ROOT/'planner/ink_planner/execution_recordings.py',ROOT/'planner/ink_planner/representation_selection.py']+[base/(n+'.ink')for n in ['a','b','c','whole']]+[ROOT/'knowledge/libraries/invariant-values.ink',ROOT/'knowledge/libraries/sorted_word_queries.ink']
    inputs={str(file):digest(file)for file in files}
    artifacts={name:artifact_scope(sorted((base/name).iterdir()))for name in ['object','linked']}
    artifacts['whole']=artifact_scope([base/'whole.mjs',base/'whole.mjs.plan.json'])
    variants=['object','wire','linked','whole']
    scopes={variant:hashlib.sha256(canonical(dict(artifact=artifacts['object'if variant=='wire'else variant],variant=variant,inputs=inputs))).hexdigest()for variant in variants}
    reverse={value:key for key,value in scopes.items()}
    program=json.loads((base/'whole.mjs.plan.json').read_text())['backend']['core_sha256']
    node=subprocess.check_output(['node','--version'],text=True).strip()
    target=dict(hardware=platform.machine()+' '+platform.processor(),driver=platform.platform(),toolchain=node+' compiler-sha256:'+inputs[str(compiler)],backend='Node.js JavaScript',bridge=inputs[str(ROOT/'bench/four-expansions/lifecycle_worker.mjs')]+':'+inputs[str(ROOT/'runtime/hosts/execution-lifecycle.mjs')])
    rows=[]
    for count,frames in cells or [(64,32),(16384,1),(16384,32),(16384,1024)]:
        items=sorted([i//2*3 for i in range(count-1)]+[4294967295])
        for preparation in ['prepared','cold']:
            workload=dict(shape=dict(words=count,frames=frames),distribution='Fixed duplicate sorted model; keys alternate uniform members and uniform unsigned words; independent held-out seeds',concurrency=1,residency=preparation+' complete library lifetime')
            acquired=[]
            for trial in range(train+heldout):
                generator=random.Random(290713+trial)
                keys=[generator.choice(items)if i%2==0 else generator.randrange(2**32)for i in range(32)]
                config=output/f'config-{count}-{frames}-{preparation}-{trial}.json'
                config.write_text(json.dumps(dict(base=str(base),compiler=str(compiler),items=items,keys=keys,frames=frames,scope=scopes,artifact_scope=artifacts)))
                pair={}
                for variant in variants[trial%4:]+variants[:trial%4]:
                    destination=output/f'build-{count}-{frames}-{preparation}-{trial}-{variant}'/('whole'if variant=='whole'else variant)
                    command=['node',ROOT/'bench/four-expansions/lifecycle_worker.mjs',config,variant,preparation,destination]
                    result=json.loads(subprocess.check_output(list(map(str,command)),cwd=ROOT,text=True))
                    # Child compiler RSS is not observed by Node's self high-water
                    # metric. Preserve unknown complete-cold memory explicitly.
                    if preparation=='cold':result['peak_bytes']=None
                    pair[variant]=result
                acquired.append(pair)
            plans=[scopes[name]for name in variants]
            records=[sample for pair in acquired[:train]for sample in pair.values()]
            profile,observations,disclosure=import_recordings(records,program,plans,target,workload,scopes['object'])
            library_plans=[scopes[name]for name in ['object','wire','linked']]
            selected,costs=rank(Observations(observations),program,library_plans,target,workload,profile,scopes['object'],minimum_gain_ppm=50000)
            unconstrained,whole_costs=rank(Observations(observations),program,plans,target,workload,profile,scopes['object'],minimum_gain_ppm=50000)
            chosen=reverse[selected]
            missing_phase=[row for row in observations if not(row['plan']==selected and row['workload']['distribution']['phase'].endswith(':output'))]
            if selected!=scopes['object']:
                fallback,_=rank(Observations(missing_phase),program,[scopes['object'],selected],target,workload,profile,scopes['object'])
                if fallback!=scopes['object']:raise ValueError('incomplete-evidence fallback failed')
            median=lambda data,variant:statistics.median(int(pair[variant]['recording']['elapsed_ns'])for pair in data)
            row=dict(count=count,frames=frames,preparation=preparation,selected=chosen,unconstrained=reverse[unconstrained],
                heldout_candidate_over_baseline=median(acquired[train:],chosen)/median(acquired[train:],'object'),
                train_medians_ns={v:median(acquired[:train],v)for v in variants},heldout_medians_ns={v:median(acquired[train:],v)for v in variants},
                profile=profile,costs=costs,unconstrained_costs=whole_costs,observations=observations,samples=acquired,
                declaration=disclosure,workload=workload)
            rows.append(row)
            report=dict(schema=1,rows=rows,program=program,target=target,inputs=inputs,artifact_scope=artifacts,plans=scopes,train=train,heldout=heldout,
                scope='Explicit offline complete-region acquisition over pure stateless libraries. Prepared boundaries exclude checking/compilation explicitly; cold includes actual checks and builds. Every phase/gap is priced. Selection uses training observations only and existing empirical extrema guard; held-out keys/processes do not train. Separate-library and whole-source constraints reported separately. Unknown carrier sizes and cold memory stay unknown. No GPU/residency or production default claim.')
            (output/'results.json').write_text(json.dumps(report,indent=2)+'\n')
            print(json.dumps({key:row[key]for key in ['count','frames','preparation','selected','unconstrained','heldout_candidate_over_baseline']}),flush=True)
    if any(digest(Path(file))!=value for file,value in inputs.items()):raise ValueError('acquisition input changed')


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--base',type=Path,required=True);parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--train',type=int,default=5);parser.add_argument('--heldout',type=int,default=3);parser.add_argument('--pilot',action='store_true');args=parser.parse_args()
    if not 3<=args.train<=8 or not 1<=args.heldout<=8:raise ValueError('acquisition sample bounds')
    acquire(args.compiler.resolve(),args.base.resolve(),args.output.resolve(),args.train,args.heldout,[(64,2)]if args.pilot else None)
