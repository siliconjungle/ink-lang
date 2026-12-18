#!/usr/bin/env python3
"""Time verified JSON-RPC round trips on a generated, unsaved Ink document."""
import argparse
import json
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


def exchange(server, method, params, request=None):
    frame = dict(jsonrpc="2.0", method=method, params=params)
    if request is not None:
        frame["id"] = request
    data = json.dumps(frame).encode()
    start = time.perf_counter_ns()
    server.stdin.write(f"Content-Length: {len(data)}\r\n\r\n".encode() + data)
    server.stdin.flush()
    if method == "exit":
        return
    size = server.stdout.readline()
    if not size.startswith(b"Content-Length: ") or server.stdout.readline() != b"\r\n":
        raise RuntimeError("missing language server response")
    raw = server.stdout.read(int(size.split(b":")[1]))
    elapsed = time.perf_counter_ns() - start
    response = json.loads(raw)
    if request is None:
        assert response["method"] == "textDocument/publishDiagnostics"
        assert not response["params"]["diagnostics"], response
        return elapsed
    assert response["id"] == request and "error" not in response, response
    return elapsed, response["result"]


def measure(server, root, count, rounds):
    exchange(server, "initialize", dict(rootUri=root.as_uri()), 1)
    path = root / "large.ink"
    prefix = "/* 🖋 */ fn "
    lines = [f"{prefix}value{i}()->u32{{return {i};}}" for i in range(count)]
    text = "module Bench;\n" + "\n".join(lines)
    file = dict(uri=path.as_uri())
    load = exchange(server, "textDocument/didOpen",
                    dict(textDocument=dict(file, version=1, text=text, languageId="ink")))
    character = len(prefix.encode("utf-16-le")) // 2
    position = dict(line=count, character=character)
    params = dict(textDocument=file, position=position)
    timings = {"documentSymbol": [], "hover": [], "workspace/symbol": []}
    for i in range(rounds+1):
        for j, name in enumerate(timings):
            method = name if "/" in name else "textDocument/"+name
            args = dict(query=f"value{count-1}") if method == "workspace/symbol" else params
            elapsed, result = exchange(server, method, args, 2 + 3*i + j)
            if name == "documentSymbol":
                assert len(result) == count
                assert all(s["range"]["start"] == dict(line=n+1, character=character)
                           and s["name"] == f"value{n}" for n, s in enumerate(result))
            elif name == "hover":
                assert f"value{count-1}()->u32" in result["contents"]["value"]
            else:
                assert len(result) == 1 and result[0]["location"]["range"]["start"] == position
            if i:
                timings[name].append(elapsed)
    exchange(server, "shutdown", None, 3*rounds+6)
    exchange(server, "exit", None)
    assert server.wait(timeout=20) == 0
    return dict(declarations=count, source_bytes=len(text.encode()), samples=rounds,
                open_ns=load, median_ns={k: statistics.median(v) for k, v in timings.items()})


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("ink", type=Path)
    cli.add_argument("--declarations", type=int, default=2048)
    cli.add_argument("--rounds", type=int, default=11)
    args = cli.parse_args()
    if min(args.declarations, args.rounds) <= 0:
        cli.error("use positive declaration and round counts")
    with tempfile.TemporaryDirectory() as folder:
        with subprocess.Popen([args.ink.resolve(), "lsp", "--stdio"], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE) as server:
            try:
                report = measure(server, Path(folder).resolve(), args.declarations, args.rounds)
            finally:
                if server.poll() is None:
                    server.kill()
    print(json.dumps(report))


if __name__ == "__main__":
    main()
