#!/usr/bin/env python3
"""Produce a self-contained trusted worker runtime in a fresh directory."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

REPO = Path(__file__).resolve().parents[1]
SOURCES = REPO / "sandbox" / "web"


def snapshot():
    return {p.name: p.read_bytes() for p in SOURCES.iterdir() if p.suffix in (".mjs", ".rs")}


ABI_CHECK = """
const fs=require('node:fs'),assert=require('node:assert/strict');
const moduleObject=new WebAssembly.Module(fs.readFileSync(process.argv[1]));
assert.deepEqual(WebAssembly.Module.imports(moduleObject),[]);
const methods=WebAssembly.Module.exports(moduleObject).filter(x=>x.kind==='function').map(x=>x.name);
assert.deepEqual(methods.sort(),['ink_dispatch','ink_reserve','ink_response_len','ink_response_ptr']);
const {memory}=new WebAssembly.Instance(moduleObject,{}).exports;
assert(memory instanceof WebAssembly.Memory);
"""


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("output", type=Path)
    cli.add_argument("--cargo", default=os.environ.get("INK_CARGO", "cargo"))
    cli.add_argument("--offline", action="store_true")
    args = cli.parse_args()
    output = args.output.absolute()
    if output.exists() or output.is_symlink():
        cli.error("choose a fresh output directory")
    # Cargo can run for several minutes. Do not pair an old bridge with a
    # newly edited worker or client when the source checkout is in use.
    sources = snapshot()
    command = [args.cargo, "rustc", "--example", "ink-web-sandbox", "--release", "--locked",
               "--no-default-features", "--features", "web-sandbox",
               "--target", "wasm32-unknown-unknown", "--message-format=json-render-diagnostics"]
    if args.offline:
        command.append("--offline")
    command.extend(["--", "-C", "link-arg=--max-memory=536870912", "-C",
                    "link-arg=-zstack-size=8388608", "-C", "strip=symbols"])
    artifacts = subprocess.check_output(command, cwd=REPO, text=True)
    binaries = []
    for line in artifacts.splitlines():
        if not line.startswith("{"):
            continue
        item = json.loads(line)
        if item.get("reason") == "compiler-artifact" and item["target"]["name"].replace("_", "-") == "ink-web-sandbox":
            binaries.extend(Path(name) for name in item["filenames"] if name.endswith(".wasm"))
    if len(binaries) != 1:
        raise RuntimeError("expected one generated worker module")
    if snapshot() != sources:
        raise RuntimeError("worker sources changed during compilation, rebuild from a stable checkout")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".ink-worker-", dir=output.parent) as tmp:
        stage = Path(tmp) / "runtime"
        stage.mkdir()
        module = stage / "ink-sandbox.wasm"
        shutil.copyfile(binaries[0], module)
        subprocess.run(["node", "-e", ABI_CHECK, str(module)], check=True)
        digest = hashlib.sha256(module.read_bytes()).hexdigest()
        (stage / "identity.mjs").write_text(f"export const wasmSha256 = '{digest}';\n")
        for name in ["sandbox.mjs", "worker.mjs", "checkpoints.mjs"]:
            (stage / name).write_bytes(sources[name])
        info = dict(format=1, bytes=module.stat().st_size, wasm_sha256=digest, memory_max=536870912,
                    files={p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(stage.iterdir())})
        (stage / "ink-sandbox.json").write_text(json.dumps(info, indent=2) + "\n")
        stage.rename(output)
    print(json.dumps(info))


if __name__ == "__main__":
    main()
