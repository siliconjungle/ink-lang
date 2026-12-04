"""Compare bounded ordinary-prefix and independent-query discovery.

Uses existing generic source producers and existing example laws, unchanged.
This development module is separate from the frozen planning corpus.
"""
import argparse,json,os,subprocess,sys,time
from pathlib import Path
from ink_knowledge import Store,semantic_entry,canonical
from ink_knowledge.recipes import load
from producers.semantic_laws import examples

p=argparse.ArgumentParser();p.add_argument('--compiler',type=Path,required=True)
p.add_argument('--output',type=Path,required=True);args=p.parse_args()
args.output.mkdir(parents=True,exist_ok=True)
records=[]
for independent in [False,True]:
    case=args.output/('independent'if independent else'prefixes');case.mkdir(exist_ok=True)
    database=case/'knowledge'
    Store.publish(database,[semantic_entry(l)for l in examples()])
    registry,_=load();registry['recipes']=[r for r in registry['recipes']if r['id']=='modular-semantic-laws']
    registry['recipes'][0]['parameters']['independent']=independent
    path=case/'registry.json';path.write_bytes(canonical(registry))
    command=[sys.executable,'-m','ink_planner.compiled_planning','--compiler',str(args.compiler.resolve()),
        '--source',str(Path(__file__).with_name('pipelines.ink').resolve()),'--target','javascript',
        '--knowledge-root',str(database.resolve()),'--planning-effort','balanced','--registry',str(path.resolve()),
        '--time-seconds','30','--semantic-seconds','25','--semantic-budget','128','--state-limit','16',
        '--budget','16','--expansion-limit','8','--cache','off','--measurement-mode','off',
        '--keep-candidates',str((case/'plans').resolve()),'-o',str((case/'selected.json').resolve())]
    started=time.monotonic()
    result=subprocess.run(command,capture_output=True,text=True,timeout=120)
    (case/'stdout.log').write_text(result.stdout);(case/'stderr.log').write_text(result.stderr)
    if result.returncode:raise RuntimeError(result.stderr[-2500:])
    receipt=json.loads((case/'selected.json.receipt.json').read_text())
    records.append(dict(independent=independent,seconds=time.monotonic()-started,
        candidates=len(receipt['candidates']),attempts=receipt['attempts'],stop=receipt['stop_reason'],
        proposals=[dict(recipe=n.get('recipe'),status=n.get('status'),reason=n.get('reason'))for n in receipt['recipes']if n.get('status')=='declined']))
    print(json.dumps(records[-1]),flush=True)
(args.output/'discovery.json').write_text(json.dumps(records,indent=2)+'\n')
