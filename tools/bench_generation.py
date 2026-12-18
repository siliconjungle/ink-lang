#!/usr/bin/env python3
"""Alternate compiler order. Measure metered calls and compare their actual output."""
from pathlib import Path
import argparse
import hashlib
from itertools import product
import json
from statistics import median
import subprocess
import tempfile


def run(*args):
    return json.loads(subprocess.check_output(args, text=True))


def palette(tool, archive, grant, output):
    """Independent oracle for all four ports with a missing-value case."""
    calls, expected = [], []
    for x, values in enumerate(product([None, 0, 1, 2, 3], repeat=4)):
        excluded, preferred, left, above = values
        ports = [{"rows": []}] + [
            {"rows": [] if v is None else [{"key": 1, "words": [v]}]} for v in values
        ]
        # max returns the first equal item, so ties select the lowest key.
        color = max((v for v in range(4) if v != excluded),
                    key=lambda v: 3*(v == preferred) + 2*(v == left) + 2*(v == above))
        query = dict(seed=42, layer=2, x=x, y=0xffffffff, z=0, ports=ports)
        calls.append(dict(entry="generate", arguments=[query]))
        expected.append([dict(key=1, words=[color])])
    output.write_text(json.dumps(calls))
    report = run(tool, "sandbox", "run", archive, grant, output)
    if [v["result"] for v in report["observations"]] != expected or any(
        o["committed"] or o["version"] or o["events"] for o in report["observations"]
    ):
        raise SystemExit("palette output differs from the independent calculation")
    return dict(cases=len(calls), peak_fuel=max(u["fuel"] for u in report["usage"]),
                peak_allocated=max(u["allocated"] for u in report["usage"]),
                observations_sha256=hashlib.sha256(json.dumps(
                    report["observations"], sort_keys=True, separators=(",", ":")
                ).encode()).hexdigest())


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("compiler", nargs="+", type=Path)
    p.add_argument("--sessions", type=int, default=5)
    p.add_argument("--repeats", type=int, default=25)
    p.add_argument("--call-fuel", type=int, help="host grant for comparing older compilers")
    p.add_argument("--fixture", choices=["fill", "mosaic"], default="fill")
    p.add_argument("--exhaustive", action="store_true", help="also check all 625 mosaic cases")
    args = p.parse_args()
    if min(args.sessions, args.repeats) < 1:
        p.error("expected positive sessions and repeats")
    tools = [tool.resolve() for tool in args.compiler]
    if args.exhaustive and args.fixture != "mosaic":
        p.error("exhaustive checks require --fixture mosaic")
    fixture = Path(__file__).resolve().parents[1] / "examples/packages" / args.fixture
    policy = json.loads((fixture / "host-policy.json").read_text())
    if args.call_fuel:
        policy["limits"] = {"call_fuel": args.call_fuel}
    samples = {tool: [] for tool in tools}
    oracles = {}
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
        if args.exhaustive:
            for tool in tools:
                oracles[tool] = palette(tool, archive, grant, Path(work)/"palette.json")
            if len({r["observations_sha256"] for r in oracles.values()}) != 1:
                raise SystemExit("palette observations differ")
        for i in range(args.sessions):
            for tool in tools[::1 if i % 2 == 0 else -1]:
                result = run(tool, "sandbox", "bench", *params, "--repeat", str(args.repeats))
                samples[tool].append(result)
    for tool, runs in samples.items():
        usage = [u for r in runs for u in r["usage"]]
        print(json.dumps(dict(
            compiler=tool.name, compiler_sha256=hashlib.sha256(tool.read_bytes()).hexdigest(),
            guest_sha256=run(tool, "sandbox", "status")["guest_sha256"],
            fixture=args.fixture, oracle=oracles.get(tool), call_fuel=args.call_fuel,
            sessions=len(runs), calls=len(usage), result=outputs[0],
            session_medians_us=[median(r["us"]) for r in runs],
            median_us=median(median(r["us"]) for r in runs),
            session_p95_us=[r["p95_us"] for r in runs],
            startup_us=median(r["startup_us"] for r in runs),
            fuel=median(u["fuel"] for u in usage),
            allocated=median(u["allocated"] for u in usage),
            peak_linear_bytes=max(u["memory"] for u in usage)
        )))


if __name__ == "__main__":
    main()
