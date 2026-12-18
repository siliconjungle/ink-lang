#!/usr/bin/env python3
"""Alternate compiler order. Measure metered calls and compare their actual output."""
from pathlib import Path
import argparse
import hashlib
import json
from statistics import median
import subprocess
import tempfile


def run(*args):
    return json.loads(subprocess.check_output(args, text=True))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("compiler", nargs="+", type=Path)
    p.add_argument("--sessions", type=int, default=5)
    p.add_argument("--repeats", type=int, default=25)
    p.add_argument("--call-fuel", type=int, help="host grant for comparing older compilers")
    args = p.parse_args()
    if min(args.sessions, args.repeats) < 1:
        p.error("expected positive sessions and repeats")
    tools = [tool.resolve() for tool in args.compiler]
    fixture = Path(__file__).resolve().parents[1] / "examples/packages/fill"
    policy = json.loads((fixture / "host-policy.json").read_text())
    if args.call_fuel:
        policy["limits"] = {"call_fuel": args.call_fuel}
    samples = {tool: [] for tool in tools}
    outputs = []
    with tempfile.TemporaryDirectory() as work:
        archive = Path(work) / "example.inkpkg"
        grant = Path(work) / "policy.json"
        grant.write_text(json.dumps(policy))
        run(tools[0], "package", "pack", fixture, "-o", archive)
        params = [archive, grant, fixture / "calls.json"]
        for tool in tools:
            outputs.append(run(tool, "sandbox", "run", *params)["observations"])
        if any(item != outputs[0] for item in outputs):
            raise SystemExit("different generated outputs")
        for i in range(args.sessions):
            for tool in tools[::1 if i % 2 == 0 else -1]:
                result = run(tool, "sandbox", "bench", *params, "--repeat", str(args.repeats))
                samples[tool].append(result)
    for tool, runs in samples.items():
        usage = [u for r in runs for u in r["usage"]]
        print(json.dumps(dict(
            compiler=tool.name, compiler_sha256=hashlib.sha256(tool.read_bytes()).hexdigest(),
            sessions=len(runs), calls=len(usage), result=outputs[0],
            session_medians_us=[median(r["us"]) for r in runs],
            median_us=median(median(r["us"]) for r in runs),
            startup_us=median(r["startup_us"] for r in runs),
            fuel=median(u["fuel"] for u in usage),
            allocated=median(u["allocated"] for u in usage),
            peak_linear_bytes=max(u["memory"] for u in usage)
        )))


if __name__ == "__main__":
    main()
