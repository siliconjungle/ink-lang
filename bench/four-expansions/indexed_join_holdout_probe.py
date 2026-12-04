#!/usr/bin/env python3
"""Independent new source traces validate, but never choose, trained index policies."""
import argparse,hashlib,json,os,platform,statistics,subprocess,sys
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
sys.path[:0]=[str(ROOT/'planner'),str(ROOT/'knowledge'),str(Path(__file__).parent)]
from two_root_join_probe import trace,timed,digest

def acquire(training,fixtures,compiler,output):
    output.mkdir(parents=True,exist_ok=False);train=json.loads((training/'results.json').read_text())
    if train['target']['driver']!=platform.platform():raise ValueError('held-out target mismatch')
    env=dict(os.environ,INK_COMPILER=str(compiler),PYTHONPATH=str(ROOT/'knowledge'),CARGO_PROFILE_DEV_DEBUG='0',CARGO_PROFILE_TEST_DEBUG='0',CARGO_INCREMENTAL='0',CARGO_BUILD_JOBS='2')
    rows=[];cases=[]
    for index,row in enumerate(train['rows']):
        shape=row['workload']['shape'];folder=fixtures/shape['family'];snapshot=folder/f"prefix-{shape['count']}.bin"
        for trial in range(3):
            stem=f'{index}-{trial}';path=output/(stem+'-trace.json');path.write_text(json.dumps(trace(shape['count'],shape['queries_per_edit'],shape['edits'],105729+trial,shape['restore'])))
            # New traces have distinct normalized typed operation inputs from all
            # five training traces, while preserving each declared workload cell.
            fingerprint=digest(path)
            if any(fingerprint==r['trace_sha256']for r in row['references']):raise ValueError('held-out trace overlaps training')
            oracle=output/(stem+'-oracle.json');config=output/(stem+'-config.json');config.write_text(json.dumps(dict(snapshot=str(snapshot),trace=str(path))))
            cases.append(dict(source=str(folder/'source.ink'),snapshot=str(snapshot),trace=str(path),output=str(oracle),config=str(config),row=index))
    # The source interpreter independently executes every new trace. Its only
    # readonly memo is within an unchanged state epoch; all measured calls run.
    for batch in range(0,len(cases),32):
        path=output/'reference-config.json';path.write_text(json.dumps([{k:v for k,v in c.items()if k not in ['row','config']}for c in cases[batch:batch+32]]))
        subprocess.run(['cargo','test','--locked','--test','composed_graphs','acquire_graph_reference_histories','--','--ignored','--exact'],cwd=ROOT,env=dict(env,INK_GRAPH_REFERENCE_CONFIG=str(path)),check=True,stdout=subprocess.DEVNULL)
    binaries=training if not train.get('reused_builds_sha256')else training.parent/'indexed-join-integrated-v1'
    for index,row in enumerate(train['rows']):
        shape=row['workload']['shape'];folder=binaries/shape['family'];heldout=[]
        for trial,case in enumerate(c for c in cases if c['row']==index):
            expected=json.loads(Path(case['output']).read_text());pair={}
            for name in (['literal','indexed']if trial%2==0 else['indexed','literal']):
                binary=folder/(name+'-run')
                if digest(binary)!=train['builds'][shape['family']]['variants'][name]['binary_sha256']:raise ValueError('held-out artifact changed')
                sample=timed(binary,case['config'],output/(str(index)+f'-{trial}-{name}-time.txt'))
                if any(sample[k]!=expected[k]for k in ['digest','snapshot_sha256']):raise ValueError('held-out source result mismatch')
                pair[name]=sample
            heldout.append(pair)
        median=lambda name:statistics.median(int(p[name]['process_ns'])for p in heldout)
        chosen=row['selected'];ratio=median(chosen)/median('literal')
        result=dict(workload=shape,selected_from_training=chosen,heldout_ratio=ratio,heldout_medians_ns={n:median(n)for n in ['literal','indexed']},heldout=heldout,source_oracles=[dict(oracle_sha256=digest(Path(c['output'])),trace_sha256=digest(Path(c['trace'])))for c in cases if c['row']==index]);rows.append(result)
        (output/'results.json').write_text(json.dumps(dict(schema=1,training_sha256=digest(training/'results.json'),worker_sha256=digest(Path(__file__)),compiler_sha256=digest(compiler),target=train['target'],rows=rows,scope='Three distinct independently source-evaluated held-out traces per cell, with new seeds and exact complete output/event/checkpoint hashes. Trained policies are fixed before these trials; held-out results never choose an alternative. Exact measured executables are retained. Complete fresh process wall/RSS with prepared binaries and portable input; source interpretation/check/build excluded. No generalization beyond declared workload cells.'),indent=2)+'\n')
        print(json.dumps(dict(cell=shape,selected=chosen,heldout_ratio=ratio)),flush=True)
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--training',type=Path,required=True);p.add_argument('--fixtures',type=Path,required=True);p.add_argument('--compiler',type=Path,required=True);p.add_argument('--output',type=Path,required=True);a=p.parse_args();acquire(a.training.resolve(),a.fixtures.resolve(),a.compiler.resolve(),a.output.resolve())
