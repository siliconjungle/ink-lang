#!/usr/bin/env python3
"""Compare full metered sessions. Startup, guest work and save identity are separate."""
import argparse
import hashlib
import json
from pathlib import Path
from statistics import median
import subprocess
import tempfile


def run(args):
    return json.loads(subprocess.check_output(args, text=True))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("compiler", nargs="+", type=Path)
    p.add_argument("--sessions", type=int, default=5)
    p.add_argument("--repeats", type=int, default=25)
    args = p.parse_args()
    fixture = Path(__file__).resolve().parents[1] / "examples/packages/counter"
    calls = fixture / "calls.json"
    policy = fixture / "host-policy.json"
    tools = [path.resolve() for path in args.compiler]
    samples = {t: [] for t in tools}
    checks = set()
    with tempfile.TemporaryDirectory() as temp:
        archive = Path(temp) / "example.inkpkg"
        run([tools[0], "package", "pack", fixture, "-o", archive])
        for i in range(args.sessions):
            for tool in tools[::1 if i % 2 == 0 else -1]:
                r = run([tool, "sandbox", "bench", archive, policy, calls, "--repeat", str(args.repeats)])
                checks.add(r["final_save_sha256"])
                samples[tool].append(r)
    if len(checks) != 1:
        raise SystemExit("benchmark failed: different final saves")
    for tool, runs in samples.items():
        # The checked fixture has one pure call followed by two changes.
        times = [v for r in runs for v in r["us"]]
        changes = [v for r in runs for i, v in enumerate(r["us"]) if i % 3]
        usage = [v for r in runs for i, v in enumerate(r["usage"]) if i % 3]
        print(json.dumps(dict(
            compiler=tool.name, compiler_sha256=hashlib.sha256(tool.read_bytes()).hexdigest(),
            sessions=len(runs), calls=len(times), median_us=median(times),
            startup_us=median(r["startup_us"] for r in runs),
            pure_us=median(times[::3]), change_us=median(changes),
            change_fuel=median(v["fuel"] for v in usage),
            change_allocated=median(v["allocated"] for v in usage),
            peak_linear_memory=max(v["memory"] for v in usage),
            final_save_sha256=runs[0]["final_save_sha256"],
            session_medians_us=[r["median_us"] for r in runs],
        )))


if __name__ == "__main__":
    main()
