import subprocess, glob, hashlib, sys, time, os
A, B = sys.argv[1], sys.argv[2]
files = sorted(glob.glob('examples/**/*.ink', recursive=True) + glob.glob('knowledge/libraries/*.ink') + glob.glob('stdlib/*.ink'))
def run(b, f, mode):
    out = '/tmp/eq.out'
    if os.path.exists(out): os.remove(out)
    if mode == 'check': args = [b, 'check', f, '--json']
    elif mode == 'js': args = [b, 'build', f, '--target', 'javascript', '-o', out]
    else: args = [b, 'emit-mir', f, '-o', out]
    t = time.perf_counter(); p = subprocess.run(args, capture_output=True); dt = time.perf_counter() - t
    data = open(out, 'rb').read() if os.path.exists(out) else b''
    return dt, (p.returncode, hashlib.sha256(p.stdout + b'|' + p.stderr + b'|' + data).hexdigest())
for mode in sys.argv[3:]:
    ta = tb = 0; diff = []; ok = 0
    for i, f in enumerate(files):
        (da, ra), (db, rb) = (run(A, f, mode), run(B, f, mode)) if i % 2 == 0 else (run(A, f, mode), run(B, f, mode))[::1]
        ta += da; tb += db; ok += ra[0] == 0
        if ra != rb: diff.append(f)
    print('%-5s files %d  succeed %d  differing %d  total A %.2fs  B %.2fs  x%.3f' % (mode, len(files), ok, len(diff), ta, tb, ta / tb), diff[:5], flush=True)
