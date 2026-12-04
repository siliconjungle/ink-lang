#!/usr/bin/env python3
"""Complete resumed-state graph lifetimes against existing compiled strategies."""
import argparse,hashlib,json,os,platform,random,re,statistics,subprocess,sys,time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
sys.path[:0]=[str(ROOT/'knowledge')]
from producers.composed_graphs import produce
from producers.representations import generate


def run(command,env=None):return subprocess.check_output(list(map(str,command)),cwd=ROOT,env=env,text=True)
def digest(path):return hashlib.sha256(path.read_bytes()).hexdigest()


def source(family):
    text=(ROOT/'examples/two-root-word-join.ink').read_text()
    if family=='inline':
        text=text.replace('keep total:u64=joined_total(Left.values(),Right.values());\n','')
        text=text.replace('reads(total)','reads(Left,Right)').replace('reads(Left,Right,total)','reads(Left,Right)')
        text=text.replace('return total;','return joined_total(Left.values(),Right.values());')
    return text


def trace(count,queries,edits,seed,restore):
    rng=random.Random(seed);steps=[]
    row=lambda:dict(identity=rng.randrange(2**64),amount=rng.randrange(2**64),channel=rng.choice([0,2**63,2**64-1]),enabled=bool(rng.randrange(2)))
    call=lambda name,args:dict(kind='call',name=name,args=args)
    for index in range(edits):
        key=rng.randrange(count)
        if index%11==0:steps.append(call('both',[key,row(),row(),index%22==0]))
        elif index%5==0:steps.append(call('leftRemove'if index%2==0 else'rightRemove',[key]))
        else:steps.append(call('leftPut'if index%2==0 else'rightPut',[key,row(),index%7==0]))
        for query in range(queries):steps.append(call(['stats','joined','leftTotal','rightTotal'][query%4],[]))
        if index%8==3:
            steps.extend([dict(kind='begin'),call('leftPut',[count+1,row(),False]),call('rightPut',[count+2,row(),False]),call('stats',[]),dict(kind='rollback')])
        if restore and index%8==7:steps.append(dict(kind='restore'))
        if index%16==15:steps.append(dict(kind='ack'))
    return steps


def timed(binary,config,record):
    time_args=['/usr/bin/time','-l','-o',str(record)]if platform.system()=='Darwin'else['/usr/bin/time','-v','-o',str(record)]
    start=time.monotonic_ns();result=json.loads(run([*time_args,binary,config]));result['process_ns']=str(time.monotonic_ns()-start)
    report=record.read_text()
    if platform.system()=='Darwin':match=re.search(r'(\d+)\s+maximum resident set size',report);scale=1
    else:match=re.search(r'Maximum resident set size \(kbytes\):\s*(\d+)',report);scale=1024
    result['peak_rss_bytes']=int(match[1])*scale if match else None
    return result


def acquire(compiler,output,processes,pilot,query_counts):
    output.mkdir(parents=True,exist_ok=False)
    (output/'storage-retention.json').write_text(json.dumps(dict(schema=1,keep=[dict(path='.',reason='Active graph lifecycle acquisition; preserve through source/result publication and worker completion.')],safe_to_remove=[]),indent=2)+'\n')
    env=dict(os.environ,INK_COMPILER=str(compiler),PYTHONPATH=str(ROOT/'knowledge'),CARGO_PROFILE_DEV_DEBUG='0',CARGO_PROFILE_TEST_DEBUG='0',CARGO_INCREMENTAL='0',CARGO_BUILD_JOBS='2')
    inputs=[compiler,Path(__file__),ROOT/'bench/four-expansions/graph-native.rs.txt',ROOT/'examples/two-root-word-join.ink',ROOT/'knowledge/producers/join_delta.py',ROOT/'knowledge/producers/composed_graphs.py',ROOT/'knowledge/producers/maintained_graphs.py',ROOT/'knowledge/producers/representations.py',ROOT/'tests/composed_graphs.rs']
    fingerprints={str(p):digest(p)for p in inputs};rows=[];builds={};fixtures=[]
    families=['inline']if pilot else['keeps','inline']
    for family in families:
        directory=output/family;directory.mkdir();program=directory/'source.ink';program.write_text(source(family))
        begin=time.monotonic_ns();graph=produce(compiler,program,directory/'proposal','stats');discovery=time.monotonic_ns()-begin
        model=json.loads((directory/'proposal/model.json').read_text())
        begin=time.monotonic_ns();old=generate(model,directory/'old-database',cache_query='stats',preserve_cache=True)
        old_path=directory/'refresh.json';old_path.write_text(json.dumps(old['requests'][1],separators=(',',':')));old_discovery=time.monotonic_ns()-begin
        builds[family]=dict(graph=graph,graph_discovery_ns=str(discovery),refresh_discovery_ns=str(old_discovery),variants={})
        variants=['literal','refresh','graph'];binaries={}
        for variant in variants:
            project=directory/variant
            command=[compiler,'build',program,'--target','rust','-o',project]if variant=='literal'else[compiler,'emit-representation',program,old_path if variant=='refresh'else directory/'proposal/request-1.json','--target','rust-wasm','-o',project]
            start=time.monotonic_ns();run(command,env);emission=time.monotonic_ns()-start
            body=(ROOT/'bench/four-expansions/graph-native.rs.txt').read_text().replace('@CRATE@','compiled_state'if variant=='literal'else'ink_compiled_representation')
            (project/'src/main.rs').write_text(body)
            start=time.monotonic_ns();run(['cargo','build','--release','--offline','--quiet','--manifest-path',project/'Cargo.toml','--target-dir',output/'native-target'],env);compilation=time.monotonic_ns()-start
            built=output/'native-target/release'/('compiled-state'if variant=='literal'else'ink-compiled-representation')
            binary=directory/(variant+'-run');binary.write_bytes(built.read_bytes());binary.chmod(0o755);binaries[variant]=binary
            builds[family]['variants'][variant]=dict(emission_ns=str(emission),compilation_ns=str(compilation),binary_bytes=binary.stat().st_size,binary_sha256=digest(binary))
        for count in ([32]if pilot else[64,256]):
            prefix=[]
            for index in range(count):
                for side in ['leftPut','rightPut']:prefix.append(dict(call=side,args=[index,dict(identity=index*29+11,amount=0 if index%16==0 else index*17+3,channel=[0,2**63,2**64-1][index%3],enabled=index%4!=0),False]))
            prefix_path=directory/f'prefix-{count}.json';prefix_path.write_text(json.dumps(prefix));snapshot=directory/f'prefix-{count}.bin'
            run([compiler,'execute',program,prefix_path,'--portable','--snapshot-out',snapshot],env)
            for queries in ([4]if pilot else query_counts):
                for restore in ([False]if pilot else[False,True]):
                    cases=[]
                    for trial in range(processes):
                        stem=f'{count}-{queries}-{int(restore)}-{trial}'
                        trace_path=directory/('trace-'+stem+'.json');trace_path.write_text(json.dumps(trace(count,queries,8 if pilot else 32,7919+trial,restore)))
                        oracle=directory/('oracle-'+stem+'.json');config=directory/('config-'+stem+'.json')
                        config.write_text(json.dumps(dict(snapshot=str(snapshot),trace=str(trace_path))))
                        case=dict(source=str(program),snapshot=str(snapshot),trace=str(trace_path),output=str(oracle));fixtures.append(case)
                        cases.append(dict(config=config,oracle=oracle,stem=stem))
                    reference_config=directory/'reference-config.json';reference_config.write_text(json.dumps([fixture for fixture in fixtures if fixture['output']in {str(case['oracle'])for case in cases}]))
                    reference_env=dict(env,INK_GRAPH_REFERENCE_CONFIG=str(reference_config))
                    run(['cargo','test','--locked','--test','composed_graphs','acquire_graph_reference_histories','--','--ignored','--exact'],reference_env)
                    pairs=[]
                    for trial,case in enumerate(cases):
                        expected=json.loads(case['oracle'].read_text());pair={}
                        for variant in variants[trial%3:]+variants[:trial%3]:
                            result=timed(binaries[variant],case['config'],directory/(variant+'-time-'+case['stem']+'.txt'))
                            if result['digest']!=expected['digest']or result['snapshot_sha256']!=expected['snapshot_sha256']:raise ValueError('complete reference history mismatch '+variant)
                            pair[variant]=result
                        pairs.append(pair)
                    row=dict(family=family,count=count,queries_per_edit=queries,edits=8 if pilot else 32,restore=restore,pairs=pairs)
                    rows.append(row)
                    report=dict(schema=1,inputs=fingerprints,builds=builds,rows=rows,processes=processes,
                        scope='Same two-root arbitrary-pair word join source per strategy; dynamic high keys and zero rows; complete resumed-state lifetimes from a common validated portable input. Original literal native compiler and existing full-refresh query cache are controls. All requested outputs/events and checkpoint digests match the independent source interpreter, whose repeated parameterless readonly oracle calls are cached only in unchanged reference epochs. All measured execution calls run. Process wall includes startup, input load and protocol; internal restore/history/checkpoint/drop are separate. Build/discovery are single acquisitions, not guarded cold-selection prices. No default, indexed-controller or materialized-row join claim.')
                    (output/'results.json').write_text(json.dumps(report,indent=2)+'\n')
                    print(json.dumps(dict(family=family,count=count,queries=queries,restore=restore,median_process_ms={v:statistics.median(int(p[v]['process_ns'])for p in pairs)/1e6 for v in variants})),flush=True)
    if any(digest(Path(p))!=h for p,h in fingerprints.items()):raise ValueError('graph acquisition input changed')


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--output',type=Path,required=True);parser.add_argument('--processes',type=int,default=5);parser.add_argument('--pilot',action='store_true');parser.add_argument('--queries',default='1,64');args=parser.parse_args()
    query_counts=list(map(int,args.queries.split(',')))
    if not 1<=args.processes<=8 or not 1<=len(query_counts)<=4 or any(not 0<=n<=512 for n in query_counts):raise ValueError('graph acquisition process bounds')
    acquire(args.compiler.resolve(),args.output.resolve(),args.processes,args.pilot,query_counts)
