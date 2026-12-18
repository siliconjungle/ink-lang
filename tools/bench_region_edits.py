#!/usr/bin/env python3
"""Compare a cold rebuild with a cold, checkpoint-based edit of the same field."""
import argparse
import hashlib
import json
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1] / "examples"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ink", type=Path)
    parser.add_argument("--sessions", type=int, default=5)
    parser.add_argument("--workers", type=int, default=1)
    parser.add_argument("--isolated", action="store_true")
    parser.add_argument("--side", type=int, help="replace the 4 by 3 window with a square")
    args = parser.parse_args()
    if args.sessions < 1 or not 1 <= args.workers <= 4 or (
        args.side is not None and not 4 <= args.side <= 90
    ):
        parser.error("expected positive sessions, 1..4 workers and optionally a 4..90 side")
    ink = args.ink.resolve()
    with tempfile.TemporaryDirectory() as temp:
        out = Path(temp)
        flags = ["--workers", str(args.workers)]
        if args.isolated:
            flags.append("--isolated")
        for layer, name in enumerate(("fill", "mosaic"), 1):
            source = ROOT / "packages" / name
            archive = out / (name + ".inkpkg")
            subprocess.check_output([ink, "package", "pack", source, "-o", archive])
            flags += ["--bind", str(layer), archive, source / "host-policy.json"]

        def run(name, target, *options):
            dest = out / target
            command = [ink, "sandbox", "generate", out / name, *flags, *options, "--save", dest]
            start = time.perf_counter_ns()
            data = subprocess.check_output(command)
            elapsed = (time.perf_counter_ns() - start) / 1e6
            receipt = json.loads(data)
            if receipt["status"] != "complete" or (
                hashlib.sha256(dest.read_bytes()).hexdigest() != receipt["checkpoint_sha256"]
            ):
                raise SystemExit("invalid or incomplete generation")
            return receipt, elapsed

        original = json.loads((ROOT / "regions/start.json").read_bytes())
        edit = json.loads((ROOT / "regions/edit.json").read_bytes())
        if args.side:
            stop = args.side - 2
            original["demand"][0]["high"] = [stop, stop, 0]
        (out / "start").write_text(json.dumps(original))
        (out / "edit").write_text(json.dumps(edit))
        original["writes"].extend(edit["writes"])
        (out / "fresh").write_text(json.dumps(original))
        first, _ = run("start", "initial")
        previous = ["--resume", out / "initial", first["checkpoint_sha256"]]
        results = {"fresh": [], "edit": []}
        evaluated = {}
        hashes = set()
        for i in range(args.sessions):
            for name in list(results)[::1 if i % 2 == 0 else -1]:
                options = previous if name == "edit" else []
                report, ms = run(name, f"{i}-{name}", *options)
                hashes.add(report["checkpoint_sha256"])
                if len(hashes) != 1 or report["evaluated"] != evaluated.setdefault(name, report["evaluated"]):
                    raise SystemExit("incremental and full generation differ")
                results[name].append(ms)
        print(json.dumps(dict(
            sessions=args.sessions, workers=args.workers, isolated=args.isolated,
            guest_sha256=first["guest_sha256"], checkpoint_sha256=hashes.pop(),
            demanded=first["demanded"], evaluated=evaluated,
            median_ms={name: statistics.median(v) for name, v in results.items()},
            wall_ms=results,
        )))


if __name__ == "__main__":
    main()
