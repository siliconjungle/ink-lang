#!/usr/bin/env python3
"""Replay a trusted generated binary against a user-supplied time budget.

Measurements describe this host, input, build and hardware. They never participate
in compiler decisions. Browser reports must be from verify_application_browser.mjs.
"""
import argparse
from collections import defaultdict
import json
import math
from pathlib import Path
import statistics
import subprocess
import tempfile


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("bundle", type=Path, help="trusted native bundle")
    cli.add_argument("--trace", type=Path, default=Path(__file__).resolve().parents[1] / "examples/graphics/input.json")
    cli.add_argument("--executable", type=Path, help="explicit trusted executable from the same project")
    cli.add_argument("--browser", type=Path, action="append", default=[], help="one JSONL per independent run")
    cli.add_argument("--frames", type=int, default=600)
    cli.add_argument("--rounds", type=int, default=3)
    cli.add_argument("--max-p95-ms", type=float, required=True)
    cli.add_argument("--max-mean-ms", type=float, required=True)
    args = cli.parse_args()
    if not (10 <= args.frames <= 20_000 and 1 <= args.rounds <= 25):
        cli.error("expected 10..20000 frames and 1..25 rounds")
    if any(not math.isfinite(t) or t <= 0 for t in [args.max_mean_ms, args.max_p95_ms]):
        cli.error("thresholds must be finite and positive")
    if args.browser and len(args.browser) != args.rounds:
        cli.error("one browser report per round is required")
    if len(set(p.resolve() for p in args.browser)) != len(args.browser):
        cli.error("repeated browser report")
    manifest = json.loads((args.bundle / "app.json").read_bytes())
    exe = args.executable or args.bundle / "bin" / "ink-application"
    records = defaultdict(list)
    snapshots = set()

    def record(key, data):
        if data["frames"] != args.frames:
            raise ValueError(f"frame count mismatch for {key}")
        for field in ["p50_ms", "p95_ms", "throughput_ms", "elapsed_ms"]:
            value = data[field]
            if not math.isfinite(value) or value < 0:
                raise ValueError(f"invalid timing {field} in {key}")
        if data["elapsed_ms"] <= 0 or not math.isclose(
            data["elapsed_ms"] / args.frames, data["throughput_ms"], rel_tol=1e-6
        ):
            raise ValueError(f"inconsistent elapsed measurement for {key}")
        snapshots.add(data["final_state"])
        records[key].append(data)

    with tempfile.TemporaryDirectory() as work:
        # Match the exact keyboard, controller and pointer cycle, skipping quit.
        inputs = json.loads(args.trace.read_bytes())[1:4]
        if len(inputs) != 3:
            raise ValueError("expected a full five-packet fixture")
        cycle = Path(work) / "cycle.json"
        cycle.write_text(json.dumps(inputs))
        for i in range(args.rounds):
            modes = ["--benchmark-model", "--benchmark"]
            for mode in (reversed(modes) if i % 2 else modes):
                report = json.loads(subprocess.check_output(
                    [str(exe.resolve()), mode, str(cycle), str(args.frames)], timeout=300
                ))
                if mode == "--benchmark-model":
                    record("native/model", report)
                else:
                    record("native/" + report["adapter"]["backend"], report)
    for path in args.browser:
        seen = set()
        for line in path.read_text().splitlines():
            report = json.loads(line)
            if report["fixture"] != manifest["id"]:
                continue
            key = "/".join(report[k] for k in ("engine", "api", "cpu", "transfer"))
            if key in seen or report["faults"]:
                raise ValueError(f"duplicate or faulty browser run for {key}")
            seen.add(key)
            record(key, report["benchmark"])
        if not seen:
            raise ValueError(f"no matching fixture in {path}")
    if len(snapshots) != 1:
        raise ValueError(f"final snapshots diverged across paths or trials {sorted(snapshots)}")
    failed = []
    for key, trials in sorted(records.items()):
        if len(trials) != args.rounds:
            raise ValueError(f"incomplete trials for {key}")
        medians = {
            field: statistics.median(trial[field] for trial in trials)
            for field in ("p50_ms", "p95_ms", "throughput_ms")
        }
        passed = medians["p95_ms"] <= args.max_p95_ms and medians["throughput_ms"] <= args.max_mean_ms
        if not passed:
            failed.append(key)
        print(json.dumps(dict(
            fixture=manifest["id"], core=manifest["core_sha256"], path=key, frames=args.frames,
            max_p95_ms=args.max_p95_ms, max_mean_ms=args.max_mean_ms, passed=passed,
            medians=medians, trials=trials,
        ), separators=(",", ":"), allow_nan=False))
    if failed:
        raise SystemExit("Application budget exceeded on " + ", ".join(failed))


if __name__ == "__main__":
    main()
