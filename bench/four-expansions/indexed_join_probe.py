#!/usr/bin/env python3
"""Fresh complete-process index comparison; reuse exact source-oracle fixtures only."""
import argparse,hashlib,json,os,platform,statistics,subprocess,sys,time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
sys.path[:0]=[str(ROOT/'knowledge'),str(ROOT/'planner'),str(Path(__file__).parent)]
from two_root_join_probe import timed,digest
from graph_selection_probe import recording
from execution_probe import Observations
from ink_knowledge import canonical
from ink_planner.execution_recordings import import_recordings
from ink_planner.representation_selection import rank

def run(args,env=None):return subprocess.check_output(list(map(str,args)),cwd=ROOT,env=env,text=True,stderr=subprocess.STDOUT)
def acquire(compiler,fixtures,output,pilot,reuse=None):
    output.mkdir(parents=True,exist_ok=False)
    (output/'storage-retention.json').write_text(json.dumps(dict(schema=1,keep=[dict(path='.',reason='Active indexed graph acquisition; preserve through validation and publication.')],safe_to_remove=[])))
    env=dict(os.environ,INK_COMPILER=str(compiler),PYTHONPATH=str(ROOT/'knowledge'),CARGO_PROFILE_DEV_DEBUG='0',CARGO_INCREMENTAL='0',CARGO_BUILD_JOBS='2')
    files=[compiler,Path(__file__),ROOT/'bench/four-expansions/graph-native.rs.txt',ROOT/'bench/four-expansions/graph_selection_probe.py',ROOT/'knowledge/producers/maintained_relations.py',ROOT/'knowledge/producers/join_delta.py',ROOT/'core/src/maintained_relations.rs',ROOT/'core/src/planning.rs',ROOT/'lowerings/rust/src/relational_native.rs',ROOT/'lowerings/rust/src/state_native.rs',ROOT/'lowerings/rust/src/maintained_native.rs']
    inputs={str(p):digest(p)for p in files};old=json.loads((fixtures/'results.json').read_text());rows=[];builds={};binaries={}
    target=dict(hardware=platform.machine()+' '+platform.processor(),driver=platform.platform(),toolchain=run(['rustc','--version']).strip(),backend='native Rust',bridge=digest(ROOT/'bench/four-expansions/graph-native.rs.txt'))
    families=['inline']if pilot else['keeps','inline']
    if reuse:
        previous=json.loads((reuse/'results.json').read_text());builds=previous['builds']
        for family in families:
            binaries[family]={v:reuse/family/(v+'-run')for v in ['literal','indexed']}
            for v,path in binaries[family].items():
                if digest(path)!=builds[family]['variants'][v]['binary_sha256']:raise ValueError('reused artifact changed')
    else:
        for family in families:
            directory=output/family;directory.mkdir();source=directory/'source.ink';source.write_bytes((fixtures/family/'source.ink').read_bytes())
            spec=json.loads((ROOT/'examples/two-root-word-join.relations.json').read_text())
            if family=='inline':spec.update(name='joined',site='query')
            (directory/'spec.json').write_text(json.dumps(spec));start=time.monotonic_ns()
            run(['python3','-m','producers.maintained_relations',source,directory/'spec.json','--compiler',compiler,'-o',directory/'proposal'],env)
            discovery=time.monotonic_ns()-start;package=json.loads((directory/'proposal/relations.json').read_text())
            plan=dict(schema=1,semantics='ink-compiled-plan-v1',input_core_sha256=package['input_core_sha256'],steps=[dict(kind='maintained_relations',package=package)])
            (directory/'plan.json').write_text(json.dumps(plan,separators=(',',':')));builds[family]=dict(discovery_and_check_ns=str(discovery),source=package['input_core_sha256'],variants={});binaries[family]={}
            for variant in ['literal','indexed']:
                project=directory/variant
                args=[compiler,'build',source,'--target','rust','-o',project]if variant=='literal'else[compiler,'emit-plan',source,directory/'plan.json','--target','rust-wasm','-o',project]
                start=time.monotonic_ns();run(args,env);emission=time.monotonic_ns()-start
                (project/'src/main.rs').write_text((ROOT/'bench/four-expansions/graph-native.rs.txt').read_text().replace('@CRATE@','compiled_state'))
                start=time.monotonic_ns();run(['cargo','build','--offline','--release','--quiet','--manifest-path',project/'Cargo.toml','--target-dir',output/'native-target'],env);compilation=time.monotonic_ns()-start
                binary=directory/(variant+'-run');binary.write_bytes((output/'native-target/release/compiled-state').read_bytes());binary.chmod(0o755);binaries[family][variant]=binary
                builds[family]['variants'][variant]=dict(emission_ns=str(emission),compilation_ns=str(compilation),binary_bytes=binary.stat().st_size,binary_sha256=digest(binary))
    for row in old['rows']:
        family=row['family']
        if family not in families or(pilot and(row['count']!=256 or row['queries_per_edit']!=1 or row['restore'])):continue
        variants=['literal','indexed'];folder=fixtures/family;stem=f"{family}-{row['count']}-{row['queries_per_edit']}-{int(row['restore'])}"
        scopes={v:hashlib.sha256(canonical(dict(binary=builds[family]['variants'][v]['binary_sha256'],source=builds[family]['source'],bridge=target['bridge'],variant=v))).hexdigest()for v in variants}
        pairs=[];references=[]
        # Five predefined workloads repeat in independent training/held-out
        # processes. Legacy timings never enter either sample set or selection.
        for trial in range(10):
            seed=trial%5;old_stem=f"{row['count']}-{row['queries_per_edit']}-{int(row['restore'])}-{seed}"
            config=folder/('config-'+old_stem+'.json');oracle=folder/('oracle-'+old_stem+'.json');expected=json.loads(oracle.read_text());assert expected['source']==builds[family]['source']
            paths=json.loads(config.read_text())
            if trial<5:references.append(dict(oracle_sha256=digest(oracle),snapshot_sha256=digest(Path(paths['snapshot'])),trace_sha256=digest(Path(paths['trace']))))
            pair={}
            for v in variants[trial%2:]+variants[:trial%2]:
                sample=timed(binaries[family][v],config,output/(stem+f'-{trial}-{v}-time.txt'))
                if any(sample[k]!=expected[k]for k in ['digest','snapshot_sha256']):raise ValueError('complete source history mismatch '+stem+' '+v)
                pair[v]=sample
            pairs.append(pair)
        train=pairs[:5];heldout=pairs[5:]
        workload=dict(shape={k:row[k]for k in ['family','count','queries_per_edit','edits','restore']},distribution='Five exact independently source-checked mixed edit traces; both-input changes/cancellations, high dynamic keys, zero rows, host rollback, acknowledgements and optional explicit restore',concurrency=1,residency='Complete fresh process from precompiled artifact and owned portable input')
        records=[recording(p[v],scopes[v])for p in train for v in variants]
        profile,observations,declaration=import_recordings(records,builds[family]['source'],list(scopes.values()),target,workload,scopes['literal'])
        selected,costs=rank(Observations(observations),builds[family]['source'],list(scopes.values()),target,workload,profile,scopes['literal'],minimum_gain_ppm=50000)
        chosen=next(v for v in variants if scopes[v]==selected);median=lambda ps,v:statistics.median(int(p[v]['process_ns'])for p in ps)
        result=dict(workload=workload,selected=chosen,scopes=scopes,train=train,heldout=heldout,heldout_ratio=median(heldout,chosen)/median(heldout,'literal'),train_medians_ns={v:median(train,v)for v in variants},heldout_medians_ns={v:median(heldout,v)for v in variants},references=references,profile=profile,observations=observations,declaration=declaration,costs=costs);rows.append(result)
        report=dict(schema=1,inputs=inputs,reused_builds_sha256=digest(reuse/"results.json")if reuse else None,reference_acquisition_sha256=digest(fixtures/'results.json'),builds=builds,target=target,rows=rows,scope='Five training and five independent held-out processes per cell on the same five predeclared source-oracle traces. Fresh binaries and timings for both strategies; no legacy performance samples pooled. All outputs/events/checkpoint hashes match the independent source interpreter. Existing complete-schedule 5% extrema guard, training only; prepared binaries and portable inputs. Full process wall and RSS measured. Private allocation lifetimes unknown; compilation/discovery/startup assessment costs are separately disclosed, not a cold-selection price. No new default or extrapolation.')
        (output/'results.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(dict(cell=stem,selected=chosen,heldout_ratio=result['heldout_ratio'],heldout_ms={v:median(heldout,v)/1e6 for v in variants})),flush=True)
    if any(digest(Path(p))!=h for p,h in inputs.items()):raise ValueError('acquisition input changed')
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--compiler',type=Path,required=True);p.add_argument('--fixtures',type=Path,required=True);p.add_argument('--output',type=Path,required=True);p.add_argument('--pilot',action='store_true');p.add_argument('--reuse',type=Path);a=p.parse_args();acquire(a.compiler.resolve(),a.fixtures.resolve(),a.output.resolve(),a.pilot,a.reuse.resolve()if a.reuse else None)
