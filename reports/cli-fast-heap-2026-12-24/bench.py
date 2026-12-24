#!/usr/bin/env python3
"""Paired alternating benchmark: bench.py N label=binary [label=binary ...]"""
import os, sys, time, statistics, json, glob, subprocess
root = os.getcwd()
big = 'examples/crdts/persistent_causal_batches_tail_cursor.ink'
mid = 'examples/json/main.ink'
W = {
 'check-big':  lambda b: [b, 'check', big, '--json'],
 'check-json': lambda b: [b, 'check', mid, '--json'],
 'mir-big':    lambda b: [b, 'emit-mir', big, '-o', '/tmp/bench.mir.json'],
 'js-big':     lambda b: [b, 'build', big, '--target', 'javascript', '-o', '/tmp/bench.mjs'],
 'js-json':    lambda b: [b, 'build', mid, '--target', 'javascript', '-o', '/tmp/bench2.mjs'],
 'targets-big':lambda b: [b, 'targets', big],
 'test-all':   lambda b: [b, 'test', '.'],
}
def run(argv):
    dn = os.open(os.devnull, os.O_WRONLY)
    t = time.perf_counter()
    pid = os.fork()
    if pid == 0:
        os.chdir(root); os.dup2(dn, 1); os.dup2(dn, 2); os.execv(argv[0], argv)
    _, st, ru = os.wait4(pid, 0)
    dt = time.perf_counter() - t
    os.close(dn)
    return dt, ru.ru_maxrss, st
n = int(sys.argv[1]); bins = [a.split('=', 1) for a in sys.argv[2:]]
only = os.environ.get('ONLY'); out = {}
for name, mk in W.items():
    if only and name not in only.split(','): continue
    res = {l: [] for l, _ in bins}; rss = {l: 0 for l, _ in bins}; bad = {l: 0 for l, _ in bins}
    for l, b in bins: run(mk(b))            # warm
    for i in range(n):
        order = bins if i % 2 == 0 else bins[::-1]
        for l, b in order:
            dt, m, st = run(mk(b)); res[l].append(dt); rss[l] = max(rss[l], m); bad[l] += st != 0
    base = statistics.median(res[bins[0][0]])
    line = [name.ljust(12)]
    for l, _ in bins:
        med = statistics.median(res[l]); mn = min(res[l])
        line.append('%s med %7.1fms min %7.1fms rss %6.1fMB x%.3f%s' % (l, med*1e3, mn*1e3, rss[l]/1024, base/med, ' FAIL%d' % bad[l] if bad[l] else ''))
        out.setdefault(name, {})[l] = dict(median_ms=med*1e3, min_ms=mn*1e3, rss_mb=rss[l]/1024, samples_ms=[x*1e3 for x in res[l]], failures=bad[l])
    print('  |  '.join(line), flush=True)
json.dump(out, open(os.environ.get('OUT', '/tmp/bench.json'), 'w'), indent=1)
