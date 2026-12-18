#!/usr/bin/env python3
"""Bundle the trusted SDK, two pinned source archives and a local field viewer."""
import argparse
import base64
import gzip
import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent


def b64(data):
    return base64.b64encode(data).decode()


def pack(data):
    # Python 3.11 and 3.12 can inherit zlib's platform code. Pin the gzip
    # OS byte to "unknown" to match newer Python on every build host.
    stream = bytearray(gzip.compress(data, compresslevel=9, mtime=0))
    stream[9] = 255
    return b64(stream)


def literal(data):
    return json.dumps(data, separators=(",", ":")).replace("<", "\\u003c")


def replace(text, a, b):
    if text.count(a) != 1:
        raise ValueError("Unsupported SDK revision or marker " + a[:64])
    return text.replace(a, b)


def sdk_files(sdk, *, data_only=False):
    """Check the inventory of a separately trusted worker distribution."""
    manifest = json.loads((sdk / "ink-sandbox.json").read_bytes())
    entry = "data.mjs" if data_only else "sandbox.mjs"
    if manifest["format"] != 1 or manifest["data_only"] != data_only or manifest["entry"] != entry:
        raise ValueError("Expected the worker profile for " + entry)
    files = {}
    for name in ("worker.mjs", "channel.mjs", "checkpoints.mjs", entry, "identity.mjs", "ink-sandbox.wasm"):
        data = (sdk / name).read_bytes()
        if hashlib.sha256(data).hexdigest() != manifest["files"][name]:
            raise ValueError("SDK digest mismatch for " + name)
        files[name] = data
    wasm = files["ink-sandbox.wasm"]
    if hashlib.sha256(wasm).hexdigest() != manifest["wasm_sha256"] or len(wasm) != manifest["bytes"]:
        raise ValueError("Runtime digest mismatch")
    return files, manifest


def inline_worker(files, manifest):
    # A blob worker has no module-relative files. Inline the existing assets
    # and replace the fetch of this exact runtime with an offline read.
    # The SDK's runtime digest, no-import check and all metering stay active.
    worker = files["worker.mjs"].decode("utf-8").replace("\r\n", "\n")
    worker = replace(worker, "import {wasmSha256} from './identity.mjs';",
                     "const wasmSha256 = " + literal(manifest["wasm_sha256"]) + ";")
    worker = replace(worker, "const binary = new URL('./ink-sandbox.wasm', import.meta.url);",
                     "const binary = '__INLINE_WASM__';")
    worker = replace(worker, """    const response = await fetch(binary, {redirect:'error', credentials:'same-origin'});
    if (!response.ok) throw Error('Missing trusted worker runtime');
    return response.arrayBuffer();""",
                     """    const src = Uint8Array.from(atob(binary), c => c.charCodeAt(0));
    const gzip = new Response(src).body.pipeThrough(new DecompressionStream('gzip'));
    return new Response(gzip).arrayBuffer();""")
    # This single file runs in browsers only. A classic blob worker works
    # on file URLs without cross-origin imports or the Node fallback.
    browser = worker.index("if (typeof WorkerGlobalScope")
    branch = worker.index("  subtle = self.crypto?.subtle;", browser)
    fallback = worker.index("} else {", branch)
    init = worker.index("async function initialize()", fallback)
    return worker[:browser] + worker[branch:fallback] + worker[init:]


def inline_channel(files):
    channel = files["channel.mjs"].decode("utf-8").replace("\r\n", "\n")
    channel = replace(channel, "new Worker(new URL('./worker.mjs', import.meta.url), {type:'module'})",
                      "new Worker(workerURL)")
    channel = replace(channel, "export async function channel(", "async function channel(")
    return replace(channel, "export {copyBytes, concatenate, decode, mib};", "")


def read_sdk(sdk):
    files, manifest = sdk_files(sdk)
    return files["ink-sandbox.wasm"], *inline_sdk(files, manifest)


def inline_sdk(files, manifest):
    worker = inline_worker(files, manifest)
    channel = inline_channel(files)
    sandbox = files["sandbox.mjs"].decode("utf-8").replace("\r\n", "\n")
    sandbox = replace(sandbox, "import {channel, copyBytes, concatenate, decode, mib} from './channel.mjs';", "")
    sandbox = replace(sandbox, "export {memoryCheckpoints, indexedDBCheckpoints} from './checkpoints.mjs';", "")
    sandbox = replace(sandbox, "export async function createSandbox(", "async function createSandbox(")
    sandbox = replace(sandbox, "export function createSandboxPool(", "function createSandboxPool(")
    sdk_js = "const createSandbox=(()=>{\n" + channel + "\n" + sandbox + "\nreturn createSandbox;\n})();"
    return worker, sdk_js


def pack_examples(ink, root, dest):
    # Trusted local examples only. Never use developer commands for uploads.
    def run(*args):
        return subprocess.check_output([str(ink.resolve()), *map(str, args)], timeout=120)

    (dest / "status.json").write_bytes(run("sandbox", "status"))
    run("sandbox", "export-guest", "-o", dest / "guest.wasm")
    for name in ("fill", "mosaic", "mosaic-pick"):
        archive = dest / (name + ".inkpkg")
        run("package", "pack", root / "examples/packages" / name, "-o", archive)
        (dest / (name + ".inspect.json")).write_bytes(run("sandbox", "inspect", archive))


def read_examples(root, fixtures):
    status = json.loads((fixtures / "status.json").read_bytes())
    if not status["available"]:
        raise ValueError("The CLI needs its bundled sandbox")
    compiler = status["guest_sha256"]
    bound = []
    for layer, name, version in [(1, "fill", "1.0.0"), (2, "mosaic-pick", "1.1.0"), (2, "mosaic", "1.0.0")]:
        folder = root / "examples/packages" / name
        archive = (fixtures / (name + ".inkpkg")).read_bytes()
        checked = json.loads((fixtures / (name + ".inspect.json")).read_bytes())
        policy = json.loads((folder / "host-policy.json").read_bytes())
        source = json.loads(archive)
        ink = source["root"]["sources"]["lib.ink"]
        if ink != (folder / "lib.ink").read_bytes().decode("utf-8"):
            raise ValueError("Source differs from packaged generator")
        canonical = json.dumps(source, separators=(",", ":"), ensure_ascii=False).encode()
        if (checked["guest_sha256"] != compiler
                or source["root"]["manifest"]["version"] != version
                or checked["report"]["name"] != ("sample.fill" if layer == 1 else "sample.mosaic")
                or checked["report"]["package_sha256"] != policy["package_sha256"]
                or hashlib.sha256(canonical).hexdigest() != policy["package_sha256"]
                or policy["entries"] != {"generate": {}}):
            raise ValueError("Unexpected compiler, package or permissions for " + name)
        bound.append(dict(layer=layer, archive=b64(archive), policy=policy, source=ink))
    return compiler, bound


def notices_for(root, directory):
    notices = {"LICENSE": (root / "LICENSE").read_text(encoding="utf-8")}
    if directory:
        for name in ("LIBM-NOTICE.md", "dependencies.txt", "crates.json", "rust-library.html"):
            notices["notices/" + name] = (directory / name).read_text(encoding="utf-8")
    else:
        # A source checkout has no release-specific dependency inventory.
        notices["notices/LIBM-NOTICE.md"] = (root / "knowledge/libraries/LIBM-NOTICE.md").read_text(encoding="utf-8")
        notices["notices/dependencies.txt"] = (
            "Local development build. Include the notices for the selected SDK before redistribution."
        )
        notices["notices/crates.json"] = "See Cargo.lock and sandbox/guest/Cargo.lock in the source checkout."
        notices["notices/rust-library.html"] = "See the Rust toolchain's share/doc/rust/COPYRIGHT-library.html."
    return notices


def bundle(root, sdk, fixtures, guest, notices):
    wasm, worker, sdk_js = read_sdk(sdk)
    compiler, bound = read_examples(root, fixtures)
    image = guest.read_bytes()
    if hashlib.sha256(image).hexdigest() != compiler or wasm.count(image) != 1:
        raise ValueError("The CLI and web SDK must contain the same compiler guest")
    initial = json.loads((root / "examples/regions/start.json").read_bytes())
    code = (HERE / "mosaic.mjs").read_text(encoding="utf-8")
    substitutions = [
        ("/*SDK*/", sdk_js), ("__BOOT__", literal(worker)),
        ("__BINDINGS__", literal(bound)), ("__PLAN__", literal(initial)),
        ("__LICENSE__", literal(notices["LICENSE"])), ("__COMPILER__", literal(compiler)),
    ]
    for marker, value in substitutions:
        code = replace(code, marker, value)
    if "</script" in code.lower():
        raise ValueError("Invalid closing marker")
    page = (HERE / "mosaic.html").read_text(encoding="utf-8")
    for marker, value in [
        ("/*STYLE*/", (HERE / "mosaic.css").read_text(encoding="utf-8")),
        ("__SCRIPT_HASH__", b64(hashlib.sha256(code.encode()).digest())),
        ("__RUNTIME__", pack(wasm)), ("__NOTICES__", pack(literal(notices).encode())),
        ("/*APPLICATION*/", code),
    ]:
        page = replace(page, marker, value)
    return page.encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="fresh HTML path")
    parser.add_argument("--ink", type=Path, help="trusted CLI with the bundled compiler")
    parser.add_argument("--sdk", type=Path, help="trusted executable web SDK directory")
    parser.add_argument("--notices", type=Path, help="directory of SDK release notices")
    parser.add_argument("--kit", type=Path, help="prebuilt developer kit with SDK, examples and notices")
    args = parser.parse_args()
    if args.output.exists() or args.output.is_symlink():
        parser.error("choose a fresh HTML output")
    if args.kit:
        if args.ink or args.sdk or args.notices:
            parser.error("choose one kit or a CLI and SDK pair")
        root = args.kit
        page = bundle(root, root / "sdk/executable", root / "expected", root / "guest/guest.wasm",
                      notices_for(root, root / "notices"))
    else:
        if not args.ink or not args.sdk:
            parser.error("supply --ink and --sdk, or --kit")
        root = HERE.parents[2]
        with tempfile.TemporaryDirectory(prefix="ink-mosaic-") as temp:
            pack_examples(args.ink, root, Path(temp))
            page = bundle(root, args.sdk, Path(temp), Path(temp) / "guest.wasm", notices_for(root, args.notices))
    with args.output.open("xb") as out:
        out.write(page)
    print(json.dumps({"sha256": hashlib.sha256(page).hexdigest(), "bytes": len(page)}))


if __name__ == "__main__":
    main()
