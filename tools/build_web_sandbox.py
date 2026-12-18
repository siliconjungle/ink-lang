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

if __package__:
    from .portable_build import portable_env
else:
    from portable_build import portable_env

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
    cli.add_argument("--data-only", action="store_true", help="build a signed data reader without the guest or execution API")
    args = cli.parse_args()
    example = "ink-data-reader" if args.data_only else "ink-web-sandbox"
    feature = "data-reader" if args.data_only else "web-sandbox"
    memory = 268435456 if args.data_only else 536870912
    output = args.output.absolute()
    if output.exists() or output.is_symlink():
        cli.error("choose a fresh output directory")
    # Cargo can run for several minutes. Do not pair an old bridge with a
    # newly edited worker or client when the source checkout is in use.
    sources = snapshot()
    command = [args.cargo, "rustc", "--example", example, "--release", "--locked",
               "--no-default-features", "--features", feature,
               "--target", "wasm32-unknown-unknown", "--message-format=json-render-diagnostics"]
    if args.offline:
        command.append("--offline")
    command.extend(["--", "-C", f"link-arg=--max-memory={memory}", "-C",
                    "link-arg=-zstack-size=8388608", "-C", "strip=symbols"])
    env = portable_env(REPO, cwd=REPO)
    if args.data_only:
        if any(k in env for k in ("INK_BUILD_GUEST_FILE", "INK_BUILD_GUEST_PIN")):
            cli.error("the data reader excludes all compiler guests. Unset the build guest variables")
        env["INK_SKIP_SANDBOX_BUILD"] = "1"
    artifacts = subprocess.check_output(command, cwd=REPO, env=env, text=True)
    binaries = []
    for line in artifacts.splitlines():
        if not line.startswith("{"):
            continue
        item = json.loads(line)
        if item.get("reason") == "compiler-artifact" and item["target"]["name"].replace("_", "-") == example:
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
        entry = "data.mjs" if args.data_only else "sandbox.mjs"
        for name in [entry, "worker.mjs", "checkpoints.mjs", "channel.mjs"]:
            (stage / name).write_bytes(sources[name])
        info = dict(format=1, bytes=module.stat().st_size, wasm_sha256=digest, memory_max=memory,
                    data_only=args.data_only, entry=entry,
                    files={p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(stage.iterdir())})
        (stage / "ink-sandbox.json").write_text(json.dumps(info, indent=2) + "\n")
        stage.rename(output)
    print(json.dumps(info))


if __name__ == "__main__":
    main()
