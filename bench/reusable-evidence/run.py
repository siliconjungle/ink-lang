"""Fresh-process acquisition controls and exact-cohort reuse; never live probes."""
import argparse,copy,gzip,hashlib,json,os,statistics,subprocess,sys,tempfile,time
from pathlib import Path
from types import SimpleNamespace
from ink_knowledge import Store,canonical
from ink_knowledge.selection_probes import create,policy
from ink_planner.compiled_planning import Planner
from ink_planner.measured_selection import shortlist,choose
from ink_planner.offline_measurements import acquire,independent_workloads


def worker(args):
    started=time.monotonic();root=args.output.resolve();root.mkdir(parents=True,exist_ok=True)
    database=root/'knowledge'
    store=Store(database)if Store.is_published(database)else Store.publish(database,[])
    options=SimpleNamespace(target='javascript',time_seconds=60,check_timeout=120,measure_timeout=120,
        measure_processes=3,memory_bytes=512_000_000,reference_budget=100_000_000,
        measurement_cache=args.mode)
    receipt=json.loads((args.discovery/'selected.json.receipt.json').read_text())
    packages=[json.loads((args.discovery/'plans'/(c['measurement']+'.plan.json')).read_text())for c in receipt['candidates']]
    with tempfile.TemporaryDirectory(prefix='invocation-',dir=root)as scratch:
        scratch=Path(scratch);core=scratch/'source.json'
        subprocess.run([str(args.compiler.resolve()),'emit-core',str(Path(__file__).with_name('pipelines.ink')),
                        '-o',str(core)],check=True,capture_output=True)
        planner=Planner(args.compiler.resolve(),core,database,scratch,[],'unused',options)
        try:
            states=[planner.check(p)for p in packages]
            entries=[f['name']for f in json.loads(core.read_text())['program']['functions']]
            indices=shortlist(states,lambda _:0,policy()['candidates'],entries=entries)
            spec,probes=create(json.loads(core.read_text()),target='javascript')
            if args.holdout:
                original=copy.deepcopy(spec)
                types={f['name']:[t for _,t in f['params']]for f in json.loads(core.read_text())['program']['functions']}
                for calls in spec['phases'].values():
                    for call in calls:
                        for i,ty in enumerate(types[call['function']]):
                            if ty=='U32':call['args'][i]=(call['args'][i]+97)&0xffffffff
                            elif ty=='F32':call['args'][i]+=0.125
                training=scratch/'training.json';training.write_text(json.dumps(original))
                workload=scratch/'calls.json';workload.write_text(json.dumps(spec))
                independent_workloads(training,workload)
                fixed=json.loads(args.holdout.read_text())
                indices=fixed['selected_indices'];options.measurement_cache='off'
            else:
                workload=scratch/'calls.json';workload.write_text(json.dumps(spec))
            selected_packages=[packages[i]for i in indices]
            measurements=[receipt['candidates'][i]['measurement']for i in indices]
            target,shape,profile,result=acquire(planner,store,selected_packages,[states[i]for i in indices],
                measurements,workload,policy(),automatic_inputs=True,
                disjoint_inputs=fixed['input_fingerprints']if args.holdout else ())
            setup={}
            for row in result['acquisition']['module_load']:
                setup.setdefault(row['measurement'],{})[row['process']]=int(float(row['module_load_ms'])*1_000_000)
            selected,decision=choose(result['acquisition'],profile,measurements[0],policy(),setup)
            # A selected whole proof chain is replayed once more before output.
            selected_index=measurements.index(selected)
            packet=scratch/'final.json';packet.write_bytes(canonical(selected_packages[selected_index]))
            planner.invoke('check-plan',core,packet,'--core','--target','javascript')
            value=dict(mode=args.mode,seconds=time.monotonic()-started,indices=indices,
                selected=selected,selected_indices=[0]if selected==measurements[0]else[0,indices[selected_index]],
                input_fingerprints=result['acquisition']['input_fingerprints'],
                decision=decision,acquisition=result,profile=profile,target=target,workload=shape,
                source_sha256=hashlib.sha256(Path(__file__).with_name('pipelines.ink').read_bytes()).hexdigest(),
                compiler_sha256=planner.compiler_hash,producer_sha256=planner.code_hash)
            args.result.write_text(json.dumps(value,separators=(',',':'))+'\n')
        finally:planner.close()


def main():
    p=argparse.ArgumentParser();p.add_argument('--compiler',type=Path,required=True)
    p.add_argument('--discovery',type=Path,required=True);p.add_argument('--output',type=Path,required=True)
    p.add_argument('--worker',action='store_true');p.add_argument('--mode',choices=['auto','off'],default='auto')
    p.add_argument('--result',type=Path);p.add_argument('--holdout',type=Path);a=p.parse_args()
    if a.worker:return worker(a)
    a.output.mkdir(parents=True,exist_ok=True);records=[]
    for index,mode in enumerate(['auto','auto','off','auto','off','auto']):
        result=a.output/f'{index}.json'
        command=[sys.executable,str(Path(__file__).resolve()),'--worker','--compiler',str(a.compiler.resolve()),
            '--discovery',str(a.discovery.resolve()),'--output',str((a.output/'shared').resolve()),
            '--mode',mode,'--result',str(result.resolve())]
        started=time.monotonic();run=subprocess.run(command,capture_output=True,text=True,timeout=240)
        if run.returncode:raise RuntimeError(run.stderr[-4000:])
        record=json.loads(result.read_text());record['whole_process_seconds']=time.monotonic()-started
        records.append(record)
        print(json.dumps(dict(round=index,mode=mode,seconds=record['whole_process_seconds'],
            reused=record['acquisition']['timing_reuse']['hit'],measured=len(record['indices']),
            selection=record['decision']['reason'])),flush=True)
    prime=records[0]
    for record in records:
        if record['acquisition']['timing_reuse']['hit']:
            assert record['selected']==prime['selected']
            assert record['acquisition']['acquisition']==prime['acquisition']['acquisition']
    holdout=a.output/'holdout.json'
    command=[sys.executable,str(Path(__file__).resolve()),'--worker','--compiler',str(a.compiler.resolve()),
        '--discovery',str(a.discovery.resolve()),'--output',str((a.output/'heldout').resolve()),
        '--mode','off','--result',str(holdout.resolve()),'--holdout',str((a.output/'0.json').resolve())]
    run=subprocess.run(command,capture_output=True,text=True,timeout=240)
    if run.returncode:raise RuntimeError(run.stderr[-4000:])
    held=json.loads(holdout.read_text());assert not set(held['input_fingerprints'])&set(prime['input_fingerprints'])
    fresh=[r['whole_process_seconds']for r in records if not r['acquisition']['timing_reuse']['hit']]
    reused=[r['whole_process_seconds']for r in records if r['acquisition']['timing_reuse']['hit']]
    summary=dict(fresh_seconds=fresh,reused_seconds=reused,
        median_fresh=statistics.median(fresh),median_reused=statistics.median(reused)if reused else None,
        heldout_accepts_fixed_choice=held['selected']==prime['selected'],
        scope='Development module, shared macOS host, prebuilt compiler and prepared source assets. Fresh Python processes include whole proof admission, source reference calls, emission, acquisition/revalidation and guarded selection. No application speedup is inferred from cheaper planning.')
    (a.output/'summary.json').write_text(json.dumps(summary,indent=2)+'\n')
    discovery_receipt=json.loads((a.discovery/'selected.json.receipt.json').read_text())
    exact_plans={discovery_receipt['candidates'][i]['measurement']:json.loads((a.discovery/'plans'/
        (discovery_receipt['candidates'][i]['measurement']+'.plan.json')).read_text())for i in prime['indices']}
    raw=json.dumps(dict(summary=summary,records=records,holdout=held,
                       discovery=discovery_receipt,plans=exact_plans),separators=(',',':')).encode()
    (a.output/'results.json.gz').write_bytes(gzip.compress(raw,mtime=0))
    print(json.dumps(summary),flush=True)


if __name__=='__main__':main()
