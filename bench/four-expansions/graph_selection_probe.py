#!/usr/bin/env python3
"""Select from complete graph lifetimes, then validate fresh held-out traces."""
import argparse,hashlib,json,os,platform,statistics,subprocess,sys
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
sys.path[:0]=[str(ROOT/'planner'),str(ROOT/'knowledge'),str(Path(__file__).parent)]
from graph_probe import trace,timed,digest
from execution_probe import Observations
from ink_knowledge import canonical
from ink_planner.execution_recordings import import_recordings
from ink_planner.representation_selection import rank


def recording(sample,scope):
    fields=[('setup','restore_ns'),('compute','history_ns'),('output','snapshot_ns'),('teardown','drop_ns')]
    elapsed=int(sample['process_ns']);gap=elapsed-sum(int(sample[key])for _,key in fields)
    if gap<0:raise ValueError('process interval does not cover internal phases')
    steps=[dict(id=role,role=role,domain='host',phase=role,count=0,uses=[],allocate=[],release=[])for role in ['check','compile']]
    samples=[]
    for role,key in fields:
        steps.append(dict(id=role,role=role,domain='host',phase=role,count=1,
            uses=['private']if role!='setup'else[],allocate=['private']if role=='setup'else[],release=['private']if role=='teardown'else[]))
        samples.append(dict(phase=role,ns=sample[key]))
    steps.append(dict(id='process-overhead',role='dispatch',domain='host',phase='process-overhead',count=1,uses=[],allocate=[],release=[]))
    samples.append(dict(phase='process-overhead',ns=str(gap)))
    return dict(recording=dict(schema=1,kind='ink-execution-recording-v1',scope=scope,preparation='prepared',
        variant=dict(resources=dict(private=dict(domain='host',bytes=None)),steps=steps),samples=samples,elapsed_ns=str(elapsed),
        disclosure='Complete fresh process from precompiled binary and owned portable input; checking/build excluded. Internal restore, full history/output hashing, checkpoint and state drop measured once; all remaining process wall charged as overhead. Private host allocations unknown; no device allocations declared.'),
        peak_bytes=sample['peak_rss_bytes'],description='Actual complete child process RSS high-water from /usr/bin/time; not a buffer lifetime estimate.')


def acquire(inputs,compiler,output):
    output.mkdir(parents=True,exist_ok=False)
    env=dict(os.environ,INK_COMPILER=str(compiler),PYTHONPATH=str(ROOT/'knowledge'),CARGO_PROFILE_DEV_DEBUG='0',CARGO_PROFILE_TEST_DEBUG='0',CARGO_INCREMENTAL='0',CARGO_BUILD_JOBS='2')
    target=dict(hardware=platform.machine()+' '+platform.processor(),driver=platform.platform(),toolchain=subprocess.check_output(['rustc','--version'],text=True).strip(),backend='native Rust',bridge=digest(ROOT/'bench/four-expansions/graph-native.rs.txt'))
    rows=[]
    for base in inputs:
        report=json.loads((base/'results.json').read_text())
        for file,expected in report['inputs'].items():
            if digest(Path(file))!=expected:
                archived=ROOT/'bench/four-expansions/graph_probe_v1.py'
                if Path(file).name!='graph_probe.py' or digest(archived)!=expected:raise ValueError('training source changed '+file)
        for row in report['rows']:
            family=row['family'];folder=base/family
            variants=['literal','refresh','graph']
            scopes={name:hashlib.sha256(canonical(dict(binary=report['builds'][family]['variants'][name]['binary_sha256'],source=digest(folder/'source.ink'),worker=target['bridge'],variant=name))).hexdigest()for name in variants}
            for name in variants:
                if digest(folder/(name+'-run'))!=report['builds'][family]['variants'][name]['binary_sha256']:raise ValueError('training executable changed')
            program=json.loads((folder/'proposal/request-1.json').read_text())['input_core_sha256']
            workload=dict(shape=dict(count=row['count'],queries_per_edit=row['queries_per_edit'],edits=row['edits'],restore=row['restore'],family=family),distribution='32 mixed checked edits, both-input failures, four query consumers, host rollback/ack; independent uniform word/channel/enable seeds',concurrency=1,residency='Complete resumed-state process; precompiled binary and validated portable input')
            records=[recording(sample,scopes[name])for pair in row['pairs']for name,sample in pair.items()]
            profile,observations,declaration=import_recordings(records,program,list(scopes.values()),target,workload,scopes['literal'])
            selected,costs=rank(Observations(observations),program,list(scopes.values()),target,workload,profile,scopes['literal'],minimum_gain_ppm=50000)
            chosen=next(name for name in variants if scopes[name]==selected)
            if chosen=='refresh':raise ValueError('unexpected refresh selection requires held-out worker')
            stem=f'{base.name}-{family}-{row["count"]}-{row["queries_per_edit"]}-{int(row["restore"])}'
            cases=[];snapshot=folder/f'prefix-{row["count"]}.bin'
            for trial in range(3):
                trace_path=output/(stem+f'-{trial}-trace.json');trace_path.write_text(json.dumps(trace(row['count'],row['queries_per_edit'],row['edits'],105729+trial,row['restore'])))
                oracle=output/(stem+f'-{trial}-oracle.json');config=output/(stem+f'-{trial}-config.json');config.write_text(json.dumps(dict(snapshot=str(snapshot),trace=str(trace_path))))
                cases.append(dict(source=str(folder/'source.ink'),snapshot=str(snapshot),trace=str(trace_path),output=str(oracle),config=str(config)))
            reference_config=output/'reference-config.json';reference_config.write_text(json.dumps([{k:v for k,v in case.items()if k!='config'}for case in cases]))
            subprocess.run(['cargo','test','--locked','--test','composed_graphs','acquire_graph_reference_histories','--','--ignored','--exact'],cwd=ROOT,env=dict(env,INK_GRAPH_REFERENCE_CONFIG=str(reference_config)),check=True,stdout=subprocess.DEVNULL)
            heldout=[]
            for trial,case in enumerate(cases):
                expected=json.loads(Path(case['output']).read_text());pair={}
                for name in (['literal','graph']if trial%2==0 else['graph','literal']):
                    value=timed(folder/(name+'-run'),case['config'],output/(stem+f'-{trial}-{name}-time.txt'))
                    if any(value[key]!=expected[key]for key in ['digest','snapshot_sha256']):raise ValueError('held-out source interpreter mismatch')
                    pair[name]=value
                heldout.append(pair)
            median=lambda pairs,name:statistics.median(int(pair[name]['process_ns'])for pair in pairs)
            result=dict(family=family,count=row['count'],queries_per_edit=row['queries_per_edit'],restore=row['restore'],selected=chosen,train_medians_ns={name:median(row['pairs'],name)for name in variants},heldout_medians_ns={name:median(heldout,name)for name in ['literal','graph']},heldout_ratio=median(heldout,chosen)/median(heldout,'literal'),heldout=heldout,profile=profile,costs=costs,declaration=declaration,observations=observations,workload=workload,plans=scopes)
            rows.append(result)
            (output/'results.json').write_text(json.dumps(dict(schema=1,training=[str(p/'results.json')for p in inputs],training_sha256=[digest(p/'results.json')for p in inputs],target=target,worker_sha256=digest(Path(__file__)),rows=rows,train=5,heldout=3,scope='Existing schedule selector; training only; conservative extrema guard at 5%; no extrapolation or runtime probes. All held-out outputs/events/checkpoints independently checked. No general relational join or cold-build selection claim.'),indent=2)+'\n')
            print(json.dumps({k:result[k]for k in ['family','count','queries_per_edit','restore','selected','heldout_ratio']}),flush=True)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--training',type=Path,nargs='+',required=True);parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--output',type=Path,required=True);args=parser.parse_args()
    acquire([p.resolve()for p in args.training],args.compiler.resolve(),args.output.resolve())
