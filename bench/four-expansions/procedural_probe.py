#!/usr/bin/env python3
"""Prototype whole-module asset experiment; not automatic literal admission.

Both constructors are ordinary checked Ink programs. Exact finite entry outputs
are compared with independent data and the reference evaluator. Decoder/runtime
and generated plan-sidecar bytes are included. No source rewrite is authorised
by this experiment, and no production default is selected here.
"""
import argparse
import brotli
import gzip
import hashlib
import json
from pathlib import Path
import random
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / 'planner'), str(ROOT / 'knowledge')]
from ink_planner.procedural_data import propose

WORKER = r"""import assert from 'node:assert/strict';
import fs from 'node:fs';import{pathToFileURL}from'node:url';
const expected=JSON.parse(fs.readFileSync(process.argv[3],'utf8'));
const before=performance.now();const m=await import(pathToFileURL(process.argv[2]));
const imported=performance.now();const values=m.functions.asset();let checksum=0;
for(const x of values)checksum=(Math.imul(checksum,16777619)^x)>>>0;
const finished=performance.now();assert.deepEqual(values,expected);
if(values.length){values[0]=(values[0]^1)>>>0;assert.deepEqual(m.functions.asset(),expected);}
const consume=xs=>{let hash=0;for(const x of xs)hash=(Math.imul(hash,16777619)^x)>>>0;return hash;};
for(let i=0;i<3;i++)consume(m.functions.asset());
const iterations=Math.max(1,Math.min(32,Math.floor(65536/Math.max(1,expected.length))));
const warm=[];let sink=0;
for(let round=0;round<7;round++){const begin=performance.now();for(let i=0;i<iterations;i++)sink^=consume(m.functions.asset());warm.push((performance.now()-begin)*1e6/iterations);}
assert.deepEqual(m.functions.asset(),expected);
console.log(JSON.stringify({import_ns:(imported-before)*1e6,construction_consume_ns:(finished-imported)*1e6,
 cold_ns:(finished-before)*1e6,checksum,warm_ns:warm,warm_iterations:iterations,sink,
 peak_rss_bytes:process.resourceUsage().maxRSS*1024}));
"""


def run(command, *, timeout=120):
    result = subprocess.run(list(map(str, command)), capture_output=True, text=True, timeout=timeout)
    if result.returncode:
        # The generated input remains in the experiment. Do not bury the error
        # header under thousands of literal words echoed by a parser diagnostic.
        message = result.stderr or result.stdout
        raise ValueError('\n'.join(line[:300] for line in message.splitlines()[:3]))
    return result.stdout


def data(kind, count):
    if kind == 'affine': return [(4294967287 + 13 * i) & 4294967295 for i in range(count)]
    if kind == 'opaque':
        rng = random.Random(1729); return [rng.getrandbits(32) for _ in range(count)]
    value = 0x12345678; result = []
    for _ in range(count):
        result.append(value); value = (value ^ (value << 13)) & 4294967295
        value ^= value >> 17; value = (value ^ (value << 5)) & 4294967295
    return result


def acquire(compiler, output, sizes, families, processes):
    output.mkdir(parents=True, exist_ok=False)
    (output / 'worker.mjs').write_text(WORKER)
    (output / 'storage-retention.json').write_text(json.dumps(dict(schema=1,
        keep=[dict(path='.', reason='Active required prototype artifact/startup acquisition; source driver is committed separately.')],
        safe_to_remove=[]), indent=2) + '\n')
    rows = []
    initial = {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in
               [compiler, Path(__file__), ROOT/'planner/ink_planner/procedural_data.py',
                ROOT/'knowledge/libraries/procedural_words.ink', ROOT/'knowledge/libraries/codecs.ink']}
    for kind in families:
        for count in sizes:
            values = data(kind, count); directory = output / (kind + '-' + str(count)); directory.mkdir()
            expected = directory/'expected.json'; expected.write_text(json.dumps(values))
            recipes, discovery = propose(values)
            recipe = recipes[0]  # Payload-size proposal only, not whole-artifact selection.
            literal = ','.join(map(str, values))
            baseline = 'module asset_baseline;fn asset()->List<u32>{return [' + literal + '];}\n'
            candidate = 'module asset_candidate;import ' + json.dumps(str(ROOT/'knowledge/libraries/procedural_words.ink')) + ' as g;\nfn asset()->List<u32>{return g.decode(' + json.dumps(recipe,separators=(',',':')) + ',' + str(count) + ').fold(fn(value)=>value,fn(error)=>[]);}\n'
            cell = dict(family=kind, count=count, recipe=recipe if len(recipe)<256 else dict(tag=recipe[0],words=len(recipe)), discovery=discovery, artifacts={}, pairs=[])
            try:
                for variant, source in [('baseline', baseline), ('candidate', candidate)]:
                    ink = directory/(variant+'.ink'); ink.write_text(source)
                    # Full reference outputs are checked before any timing.
                    args = directory/'arguments.json'; args.write_text('[]')
                    reference_begin=time.monotonic()
                    actual = json.loads(run([compiler,'run',ink,'asset',args,'--evaluation-budget','1000000000']))
                    reference_seconds=time.monotonic()-reference_begin
                    if actual != values: raise ValueError('reference asset mismatch')
                    module = directory/(variant+'.mjs'); start=time.monotonic()
                    run([compiler,'build',ink,'--target','javascript','-o',module])
                    files = [module,Path(str(module)+'.plan.json')]
                    contents = [p.read_bytes() for p in files]
                    cell['artifacts'][variant] = dict(bytes=sum(map(len,contents)),
                        gzip_bytes=sum(len(gzip.compress(b,compresslevel=9,mtime=0))for b in contents),
                        brotli_bytes=sum(len(brotli.compress(b,quality=5))for b in contents),
                        files={p.name:hashlib.sha256(b).hexdigest()for p,b in zip(files,contents)},
                        emission_seconds=time.monotonic()-start,reference_seconds=reference_seconds)
                for process in range(processes):
                    pair={}
                    for variant in (['baseline','candidate'] if process%2==0 else ['candidate','baseline']):
                        start=time.monotonic()
                        pair[variant]=json.loads(run(['node',output/'worker.mjs',directory/(variant+'.mjs'),expected]))
                        pair[variant]['process_wall_ns']=(time.monotonic()-start)*1e9
                    cell['pairs'].append(pair)
            except (ValueError,subprocess.TimeoutExpired) as error:
                cell['declined']=str(error)
            rows.append(cell)
            (output/'results.json').write_text(json.dumps(dict(schema=1,rows=rows,inputs=initial,
                node=run(['node','--version']).strip(),processes=processes,
                scope='Designed closed-entry asset prototypes; whole generated module and plan sidecar bytes, fresh-process import/construct/consume, full reference/output checks; no automatic source-rewrite or production adoption claim'),indent=2)+'\n')
            print(json.dumps(dict(family=kind,count=count,
                artifacts={v:{k:a[k]for k in ('bytes','gzip_bytes','brotli_bytes')}for v,a in cell['artifacts'].items()},
                declined=cell.get('declined'))),flush=True)
    if any(hashlib.sha256(Path(p).read_bytes()).hexdigest()!=h for p,h in initial.items()):
        raise ValueError('experiment inputs changed during acquisition')


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--compiler',type=Path,required=True)
    p.add_argument('--output',type=Path,required=True);p.add_argument('--sizes',default='1024,4096,16384')
    p.add_argument('--families',default='affine,shift,opaque');p.add_argument('--processes',type=int,default=5)
    a=p.parse_args();sizes=list(map(int,a.sizes.split(',')));families=a.families.split(',')
    if not 1<=a.processes<=16 or any(not 0<=n<=65536 for n in sizes) or any(n not in ('affine','shift','opaque')for n in families):raise ValueError('probe budgets/families')
    acquire(a.compiler.resolve(),a.output.resolve(),sizes,families,a.processes)


if __name__=='__main__':main()
