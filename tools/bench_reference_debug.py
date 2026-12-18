#!/usr/bin/env python3
"""Compare trusted editor calls, source positions, and reference previews."""
import argparse
import contextlib
import json
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


PROGRAM = """module Bench;
fn id<T>(x:T)->T{return x;}
fn add(n:u32)->u32{return n+1;}
fn run(n:u32)->u32{return repeat(256,n,fn(i)=>fn(x)=>add(x)+i);}
fn repeated(n:u32)->u32{let unused=add(n);return add(n)+add(n);}
"""
CASES = [
    ("fn fail()->u32{let a=!false;return ((false));}", "false"),
    ("fn fail()->u32{let a=id<u32>(1);return id<u32,Bool>(1);}", "id<u32,Bool>(1)"),
    ("fn fail()->u32{let a=id<Bool>(true);return id<Bool>(true);}", "id<Bool>(true)"),
    ("fn fail<T>(x:T)->u32{let a=false;return false;} fn use_it()->u32{return fail<u32>(1);}", "false"),
]


def request(process, op, **kwargs):
    data = json.dumps(dict(op=op, **kwargs)).encode() + b"\n"
    start = time.perf_counter_ns()
    process.stdin.write(data)
    process.stdin.flush()
    line = process.stdout.readline()
    elapsed = (time.perf_counter_ns() - start) / 1_000
    if not line:
        raise RuntimeError(f"{op} exited without a reply")
    return json.loads(line), elapsed


def summarize(samples):
    return dict(median_us=round(statistics.median(samples), 2),
                p95_us=round(sorted(samples)[(95*len(samples)-1)//100], 2), n=len(samples))


def bench(before, after, rounds):
    timers = {key: [] for key in ("before_call", "after_call", "preview", "move",
                                  "before_error", "after_error", "before_repair", "after_repair")}
    matches = dict(before=0, after=0)
    with tempfile.TemporaryDirectory() as work, contextlib.ExitStack() as stack:
        path = Path(work) / "bench.ink"
        path.write_text(PROGRAM)
        sessions = {}
        for name, exe in [("before", before), ("after", after)]:
            child = subprocess.Popen([exe, "dev", str(path), "--stdio"],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE)
            sessions[name] = stack.enter_context(child)
            reply = json.loads(child.stdout.readline())
            assert reply["ok"], reply
        for i in range(-2, rounds):
            args = dict(entry="run", arguments=[i+2])
            order = list(sessions.items())[::1 if i % 2 else -1]
            expected = dict(value=i+2+256+255*256//2)
            for name, child in order:
                reply, elapsed = request(child, "call", **args)
                assert reply["ok"] and reply["result"] == expected, reply
                if i >= 0:
                    timers[name+"_call"].append(elapsed)
            child = sessions["after"]
            preview, elapsed = request(child, "debug", **args)
            assert preview["ok"], preview
            data = preview["result"]
            assert data["reply"] == expected and not data["truncated"] and data["history"] == 0
            middle = data["count"] // 2
            stop, move = request(child, "step", mode="seek", index=middle)
            assert stop["result"]["index"] == middle
            if i >= 0:
                timers["preview"].append(elapsed)
                timers["move"].append(move)
        events = data["count"]
        report, _ = request(child, "trace")
        trace = report["result"]
        sites = trace["sites"]
        visits = [e["visit"] for e in trace["events"]
                  if sites[e["site"]].get("excerpt") == "add(x)" and not sites[e["site"]]["generated"]]
        assert visits == list(range(1, 257)), visits
        short, _ = request(child, "debug", limit=32, **args)
        assert short["result"]["count"] == 32 and short["result"]["truncated"]
        assert short["result"]["reply"] == expected
        for i in range(rounds):
            for line, needle in CASES:
                for name, child in list(sessions.items())[::1 if i % 2 else -1]:
                    edit, elapsed = request(child, "edit", path=path.name, source=PROGRAM+line)
                    assert not edit["ok"], edit
                    diagnostic = edit["diagnostic"]
                    column = line.rindex(needle) + 1
                    if (diagnostic["line"] == PROGRAM.count("\n")+1
                            and diagnostic["column"] == column
                            and diagnostic["end_column"] == column+len(needle)):
                        matches[name] += 1
                    timers[name+"_error"].append(elapsed)
                    repair, elapsed = request(child, "edit", path=path.name, source=PROGRAM)
                    assert repair["ok"], repair
                    timers[name+"_repair"].append(elapsed)
    if matches["after"] != len(CASES)*rounds:
        raise RuntimeError(f"incorrect source positions {matches}")
    return dict(events=events, repeated_visits=len(visits), exact_ranges=matches,
                checks=len(CASES)*rounds, timings={k: summarize(v) for k, v in timers.items()})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before")
    parser.add_argument("after")
    parser.add_argument("--rounds", type=int, default=31)
    args = parser.parse_args()
    if not 1 <= args.rounds <= 10000:
        parser.error("--rounds must be between 1 and 10000")
    print(json.dumps(bench(args.before, args.after, args.rounds), sort_keys=True))
