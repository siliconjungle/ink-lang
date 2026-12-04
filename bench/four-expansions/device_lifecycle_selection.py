#!/usr/bin/env python3
"""Import actual device lifetimes and rank using training observations only."""
import hashlib,json,statistics,sys
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
sys.path[:0]=[str(ROOT/'planner'),str(ROOT/'knowledge'),str(Path(__file__).parent)]
from execution_probe import Observations
from ink_knowledge import canonical
from ink_planner.execution_recordings import import_recordings
from ink_planner.representation_selection import rank


def analyse(source,output):
    report=json.loads(source.read_text());rows=[]
    if report.get('status')!='complete':raise ValueError('complete frozen-input acquisition required')
    if report['train']<3 or report['heldout']<1:raise ValueError('full acquisition required')
    for row in report['rows']:
        variants=['cpu','gpu-resident','gpu-transient'];scopes={name:hashlib.sha256(canonical(dict(inputs=report['inputs'],browser=report['browser'],chrome=report['chrome_sha256'],variant=name))).hexdigest()for name in variants}
        for pair in row['samples']:
            for name,sample in pair.items():
                # Preserve the actual complete timeline; replace only the
                # acquisition label with its full artifact/strategy identity.
                sample['recording']['scope']=scopes[name]
        training=row['samples'][:report['train']];heldout=row['samples'][report['train']:]
        if len(heldout)!=report['heldout']:raise ValueError('held-out count')
        program=training[0]['cpu']['core'];target=report['target']
        workload=dict(shape=dict(elements=row['count'],iterations=row['iterations'],output='full owned final list'),distribution='Uniform wrapping input words; independent held-out offsets, full exact integer outputs; CPU, device-resident and per-iteration host-materialized strategies',concurrency=1,residency='Complete fresh engine after cached host module import; source check/build/browser launch excluded; shared browser GPU service/driver caches may persist')
        records=[{key:sample[key]for key in ['recording','peak_bytes','description']}for pair in training for sample in pair.values()]
        profile,observations,declaration=import_recordings(records,program,list(scopes.values()),target,workload,scopes['cpu'])
        chosen,costs=rank(Observations(observations),program,list(scopes.values()),target,workload,profile,scopes['cpu'],minimum_gain_ppm=50000)
        name=next(v for v in variants if scopes[v]==chosen)
        median=lambda pairs,v:statistics.median(int(pair[v]['recording']['elapsed_ns'])for pair in pairs)
        row_result=dict(count=row['count'],iterations=row['iterations'],selected=name,
            train_medians_ns={v:median(training,v)for v in variants},heldout_medians_ns={v:median(heldout,v)for v in variants},
            heldout_ratio=median(heldout,name)/median(heldout,'cpu'),profile=profile,costs=costs,declaration=declaration,observations=observations,workload=workload,plans=scopes)
        # A missing final-output phase must retain the ordinary CPU baseline.
        if name!='cpu':
            phase_suffixes={step['phase']for step in profile['variants'][chosen]['steps']if step['role']=='output'}
            incomplete=[o for o in observations if not(o['plan']==chosen and o['workload']['distribution']['phase'].split(':')[-1]in phase_suffixes)]
            fallback,_=rank(Observations(incomplete),program,list(scopes.values()),target,workload,profile,scopes['cpu'])
            if fallback!=scopes['cpu']:raise ValueError('missing-output fallback')
        rows.append(row_result);print(json.dumps({key:row_result[key]for key in ['count','iterations','selected','heldout_ratio']}))
    output.write_text(json.dumps(dict(schema=1,source_sha256=hashlib.sha256(source.read_bytes()).hexdigest(),target=report['target'],rows=rows,scope='Explicit offline actual-device buffer timelines; all complete regions/gaps priced; train-only existing extrema guard at 5%; independent held-out full-output verification; no default or cold-GPU claim.'),indent=2)+'\n')


if __name__=='__main__':analyse(Path(sys.argv[1]),Path(sys.argv[2]))
