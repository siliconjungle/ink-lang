#!/usr/bin/env python3
"""Compare checked straight-line functions under equal sandbox limits."""
import argparse
import json
from pathlib import Path
from statistics import median
import subprocess
import tempfile


def run(*args):
    return json.loads(subprocess.check_output(args, text=True, timeout=60))


def measure(tools, root, count, rounds, repeat, budget):
    folder = root / str(count)
    folder.mkdir()
    manifest = dict(format=1, name="sample.chain", version="1.0.0", entry="lib.ink",
                    files=["lib.ink"], exports=["chain"])
    (folder / "ink.json").write_text(json.dumps(manifest))
    lines = ["module Chain;", "fn chain(v0:u32)->u32{"]
    lines += [f"let v{i}:u32=v{i-1}+1;" for i in range(1, count + 1)]
    lines += [f"return v{count};", "}"]
    (folder / "lib.ink").write_text("\n".join(lines) + "\n")
    archive, grant, calls = (folder / f for f in ("chain.inkpkg", "host.json", "calls.json"))
    run(tools[0], "package", "lock", folder)
    run(tools[0], "package", "pack", folder, "-o", archive)
    digest = run(tools[0], "sandbox", "inspect", archive)["report"]["package_sha256"]
    policy = {"package_sha256": digest, "entries": {"chain": {}}}
    if budget is not None:
        policy["limits"] = {"call_fuel": budget}
    grant.write_text(json.dumps(policy))
    calls.write_text(json.dumps([{"entry": "chain", "arguments": [1]}]))
    params = [archive, grant, calls]
    reference = None
    samples = {t: [] for t in tools}
    for t in tools:
        output = run(t, "sandbox", "run", *params)["observations"]
        if len(output) != 1 or output[0]["result"] != count + 1 or output[0]["committed"]:
            raise SystemExit(f"unexpected result from {t}")
        if reference is not None and reference != output:
            raise SystemExit(f"observation mismatch for {t}")
        reference = output
    for i in range(rounds):
        for t in tools[::1 if i % 2 == 0 else -1]:
            result = run(t, "sandbox", "bench", *params, "--repeat", str(repeat))
            if result["final_save_sha256"] != reference[0]["save_sha256"]:
                raise SystemExit("warm run changed pure state")
            samples[t].append(result)
    for tool, runs in samples.items():
        usage = [u for r in runs for u in r["usage"]]
        print(json.dumps(dict(
            compiler=str(tool), bindings=count, sessions=len(runs), calls=len(usage),
            call_fuel_limit=budget or run(tool, "sandbox", "status")["limits"]["call_fuel"],
            median_us=median(r["median_us"] for r in runs),
            p95_us=median(r["p95_us"] for r in runs),
            used_fuel=median(u["fuel"] for u in usage),
            allocated=median(u["allocated"] for u in usage),
            result=reference[0]["result"], archive=digest,
        )), flush=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("compiler", nargs="+", type=Path)
    ap.add_argument("--bindings", nargs="+", type=int, default=[4, 16, 28])
    ap.add_argument("--sessions", type=int, default=5)
    ap.add_argument("--repeat", type=int, default=21)
    ap.add_argument("--call-fuel", type=int, help="Same explicit host limit for each compiler")
    args = ap.parse_args()
    if min(args.sessions, args.repeat, *args.bindings) < 1 or args.repeat > 10000:
        ap.error("expected positive counts and at most 10000 calls per session")
    if args.call_fuel is not None and args.call_fuel < 1:
        ap.error("expected a positive fuel limit")
    tools = [t.resolve(strict=True) for t in args.compiler]
    if len(set(tools)) != len(tools) or len(set(args.bindings)) != len(args.bindings):
        ap.error("duplicate compiler or binding count")
    with tempfile.TemporaryDirectory() as root:
        for n in args.bindings:
            measure(tools, Path(root), n, args.sessions, args.repeat, args.call_fuel)


if __name__ == "__main__":
    main()
