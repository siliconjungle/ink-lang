#!/usr/bin/env python3
"""Complete unchanged-module data-image artifacts and construction lifecycles."""
import argparse
import brotli
import gzip
import hashlib
import json
from pathlib import Path
import sys
import time

from procedural_probe import ROOT, WORKER, data, run
sys.path[:0] = [str(ROOT/'planner'), str(ROOT/'knowledge')]
from ink_planner.data_images import produce


def acquire(compiler, output, sizes, families, processes):
    output.mkdir(parents=True, exist_ok=False)
    (output/'worker.mjs').write_text(WORKER)
    (output/'storage-retention.json').write_text(json.dumps(dict(schema=1,
        keep=[dict(path='.',reason='Active integrated exact-data-image acquisition; retain until source/results are durably published and no worker needs outputs.')],
        safe_to_remove=[]),indent=2)+'\n')
    inputs = [compiler, Path(__file__), ROOT/'bench/four-expansions/procedural_probe.py',
              ROOT/'planner/ink_planner/data_images.py', ROOT/'planner/ink_planner/procedural_data.py',
              ROOT/'knowledge/producers/procedural_data.py', ROOT/'knowledge/libraries/procedural_words.ink',
              ROOT/'knowledge/libraries/codecs.ink']
    fingerprint = {str(p):hashlib.sha256(p.read_bytes()).hexdigest() for p in inputs}
    rows = []
    for family in families:
        for count in sizes:
            directory=output/(family+'-'+str(count));directory.mkdir()
            values=data(family,count)
            expected=directory/'expected.json';expected.write_text(json.dumps(values))
            source=directory/'source.ink'
            source.write_text('module asset;fn asset()->List<u32>{return ['+','.join(map(str,values))+'];}'
                              'fn control(x:u32)->u32{return x+1;}\n')
            args=directory/'arguments.json';args.write_text('[]')
            reference_begin=time.monotonic()
            actual=json.loads(run([compiler,'run',source,'asset',args,'--evaluation-budget','1000000000']))
            if actual != values:raise ValueError('complete independent reference mismatch')
            reference_seconds=time.monotonic()-reference_begin
            discovery_begin=time.monotonic()
            index=produce(compiler,source,ROOT/'knowledge/libraries/procedural_words.ink',directory/'proposals')
            row=dict(family=family,count=count,reference_seconds=reference_seconds,
                     discovery_seconds=time.monotonic()-discovery_begin,artifacts={},pairs=[],
                     proposals=len(index['candidates']))
            variants=['baseline']+(['candidate']if index['candidates']else[])
            for variant in variants:
                module=directory/(variant+'.mjs')
                command=[compiler,'build',source,'--target','javascript','-o',module]
                if variant=='candidate':
                    # Candidate order is payload length only. The acquisition
                    # compares it with the retained ordinary baseline; no default
                    # is adopted by making this proposal.
                    command+=['--data-images',directory/'proposals'/index['candidates'][0]['packet']]
                start=time.monotonic();run(command);emission_seconds=time.monotonic()-start
                sidecar=Path(str(module)+'.plan.json');manifest=json.loads(sidecar.read_text())
                files=[module,sidecar]+[directory/f['path']for f in manifest.get('data_images',{}).get('providers',[])]
                if len(set(files)) != len(files):raise ValueError('duplicate artifact accounting')
                contents=[p.read_bytes()for p in files]
                row['artifacts'][variant]=dict(bytes=sum(map(len,contents)),
                    gzip_bytes=sum(len(gzip.compress(b,compresslevel=9,mtime=0))for b in contents),
                    brotli_bytes=sum(len(brotli.compress(b,quality=5))for b in contents),
                    files={p.name:dict(bytes=len(b),sha256=hashlib.sha256(b).hexdigest())for p,b in zip(files,contents)},
                    emission_seconds=emission_seconds)
            if 'candidate'in variants:
                # Complete logical metadata and root exports are observed in
                # addition to the full output/detachment checks in every worker.
                script=("import assert from 'node:assert/strict';import * as a from"+json.dumps((directory/'baseline.mjs').as_uri())+';import * as b from'
                        +json.dumps((directory/'candidate.mjs').as_uri())+';assert.deepEqual(a.metadata,b.metadata);assert.deepEqual(Object.keys(a),Object.keys(b));assert.equal(b.functions.control(4294967295),0);')
                run(['node','--input-type=module','-e',script])
            for process in range(processes):
                pair={}
                for variant in (variants if process%2==0 else list(reversed(variants))):
                    pair[variant]=json.loads(run(['node',output/'worker.mjs',directory/(variant+'.mjs'),expected]))
                row['pairs'].append(pair)
            rows.append(row)
            report=dict(schema=1,rows=rows,inputs=fingerprint,node=run(['node','--version']).strip(),processes=processes,
                        scope='Same unchanged checked source and public interface; complete deployed main/provider modules and sidecars; fresh-process import/construct/consume and warm calls. Reference/discovery/emission separately measured. Shared host, warm filesystem; no production default, browser or game claim.')
            (output/'results.json').write_text(json.dumps(report,indent=2)+'\n')
            print(json.dumps(dict(family=family,count=count,proposals=row['proposals'],
                                 artifacts={v:{k:a[k]for k in ('bytes','gzip_bytes','brotli_bytes')}for v,a in row['artifacts'].items()})),flush=True)
    if any(hashlib.sha256(Path(p).read_bytes()).hexdigest()!=h for p,h in fingerprint.items()):
        raise ValueError('acquisition input changed')


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--sizes',default='64,1024,4096,16384');parser.add_argument('--families',default='affine,shift,opaque')
    parser.add_argument('--processes',type=int,default=5);args=parser.parse_args()
    sizes=list(map(int,args.sizes.split(',')));families=args.families.split(',')
    if not 1<=args.processes<=16 or any(not 1<=n<=32768 for n in sizes) or any(n not in ('affine','shift','opaque')for n in families):
        raise ValueError('integrated acquisition budget/family')
    acquire(args.compiler.resolve(),args.output.resolve(),sizes,families,args.processes)


if __name__=='__main__':main()
