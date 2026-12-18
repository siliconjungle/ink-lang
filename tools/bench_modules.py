#!/usr/bin/env python3
"""Measure fresh processes. Reject a false 'speedup' if a graph no longer loads."""
import argparse
import hashlib
import json
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


def graph(directory, count, width=1, padding=0, chain=False):
    imports = []
    for i in range(count):
        name = f"leaf{i}"
        dep = f'import "leaf{i+1}.ink" as d;' if chain and i + 1 < count else ""
        body = "".join(f"fn read{j}()->u32 {{ return {i+j}; }}\n" for j in range(width))
        (directory / f"{name}.ink").write_text(
            f"module {name};\n{dep}{body}//" + "x" * padding + "\n"
        )
        if not chain or i == 0:
            imports.append(f'import "{name}.ink" as {name};')
    root = directory / "root.ink"
    # Force the namespace resolver to process substantial local work.
    calls = [f"fn local{i}()->u32 {{return leaf{i}.read0();}}" for i in range(len(imports))]
    root.write_text("\n".join(["module entry;"] + imports + calls))
    return root


def measure(tool, entry, n, expected):
    times = []
    for trial in range(n + 1):
        start = time.perf_counter_ns()
        run = subprocess.run([tool, "modules", entry], capture_output=True, text=True)
        ms = (time.perf_counter_ns() - start) / 1e6
        if run.returncode:
            return {"exit": run.returncode, "error": run.stderr.strip()[:256]}
        files = json.loads(run.stdout)["files"]
        assert len(files) == expected, len(files)
        hashes = "".join(f["sha256"] for f in files)
        digest = hashlib.sha256(hashes.encode()).hexdigest()
        if trial:
            assert digest == first
            times.append(round(ms, 3))
        else:
            first = digest
    return {"files": expected, "digest": first, "median_ms": statistics.median(times), "ms": times}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path, nargs="+")
    parser.add_argument("--runs", type=int, default=7)
    args = parser.parse_args()
    for case, options in [
        ("small", dict(count=8)),
        ("wide", dict(count=127, width=8)),
        ("many", dict(count=1000)),
        ("deep", dict(count=1500, chain=True)),
        ("bytes", dict(count=8, padding=1_250_000)),
    ]:
        with tempfile.TemporaryDirectory() as d:
            entry = graph(Path(d), **options)
            for compiler in args.compiler:
                result = measure(compiler.resolve(), entry, args.runs, options["count"] + 1)
                print(json.dumps({"case": case, "compiler": compiler.name, **result}), flush=True)


if __name__ == "__main__":
    main()
