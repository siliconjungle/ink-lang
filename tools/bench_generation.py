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
                results_sha256=hashlib.sha256(json.dumps(
                    expected, sort_keys=True, separators=(",", ":")
                ).encode()).hexdigest(),
                observations_sha256=hashlib.sha256(json.dumps(
                    report["observations"], sort_keys=True, separators=(",", ":")
                ).encode()).hexdigest())


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("compiler", nargs="+", type=Path)
    p.add_argument("--sessions", type=int, default=5)
    p.add_argument("--repeats", type=int, default=25)
    p.add_argument("--call-fuel", type=int, help="host grant for comparing older compilers")
    p.add_argument("--fixture", choices=["fill", "mosaic", "mosaic-pick", "mosaic-pair"], default="fill")
    p.add_argument("--exhaustive", action="store_true", help="also check all 625 mosaic cases")
    args = p.parse_args()
    if min(args.sessions, args.repeats) < 1:
        p.error("expected positive sessions and repeats")
    tools = [tool.resolve() for tool in args.compiler]
    if args.exhaustive and args.fixture == "fill":
        p.error("exhaustive checks require a Mosaic fixture")
    base = Path(__file__).resolve().parents[1] / "examples/packages"
    names = ["mosaic", "mosaic-pick"] if args.fixture == "mosaic-pair" else [args.fixture]
    cases = [(tool, name) for name in names for tool in tools]
    samples = {case: [] for case in cases}
    oracles, archives, params = {}, {}, {}
    with tempfile.TemporaryDirectory() as work:
        for name in names:
            policy = json.loads((base / name / "host-policy.json").read_text())
            if args.call_fuel:
                policy["limits"] = {"call_fuel": args.call_fuel}
            archive = Path(work) / (name + ".inkpkg")
            grant = Path(work) / (name + ".json")
            grant.write_text(json.dumps(policy))
            archives[name] = run(tools[0], "package", "pack", base / name, "-o", archive)
            calls = base / ("mosaic" if name == "mosaic-pick" else name) / "calls.json"
            params[name] = [archive, grant, calls]
        outputs = {}
        for tool, name in cases:
            archive, grant, calls = params[name]
            rows = run(tool, "sandbox", "run", archive, grant, calls)["observations"]
            if rows != outputs.setdefault(name, rows):
                raise SystemExit("different compiler observations for " + name)
            if args.exhaustive:
                oracles[tool, name] = palette(tool, archive, grant, Path(work) / "palette.json")
        if args.exhaustive:
            for name in names:
                if len({oracles[t, name]["observations_sha256"] for t in tools}) != 1:
                    raise SystemExit("palette observations differ between builds for " + name)
            if len({r["results_sha256"] for r in oracles.values()}) != 1:
                raise SystemExit("palette results differ between algorithms")
        if len(names) == 2:
            # Each pure implementation has its own unchanged save. The
            # incoming ports, returned values and effects must match.
            proposals = []
            for name in names:
                saves = {r["save_sha256"] for r in outputs[name]}
                if len(saves) != 1:
                    raise SystemExit("expected a constant save per version")
                proposals.append([{k: v for k, v in row.items() if k != "save_sha256"}
                                  for row in outputs[name]])
            if proposals[0] != proposals[1] or outputs[names[0]] == outputs[names[1]]:
                raise SystemExit("expected matching proposals and distinct package saves")
            if len({r["api_sha256"] for r in archives.values()}) != 1:
                raise SystemExit("example API changed")
        for i in range(args.sessions):
            for tool, name in cases[::1 if i % 2 == 0 else -1]:
                result = run(tool, "sandbox", "bench", *params[name], "--repeat", str(args.repeats))
                samples[tool, name].append(result)
    for (tool, name), runs in samples.items():
        usage = [u for r in runs for u in r["usage"]]
        print(json.dumps(dict(
            compiler=tool.name, compiler_sha256=hashlib.sha256(tool.read_bytes()).hexdigest(),
            fixture=name, package=archives[name], oracle=oracles.get((tool, name)), call_fuel=args.call_fuel,
            calls=len(usage), result=outputs[name],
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
