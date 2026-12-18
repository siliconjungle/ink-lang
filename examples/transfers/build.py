#!/usr/bin/env python3
"""Build one self-contained browser demo with fresh, disposable test keys."""
import argparse
import base64
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import tempfile
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
spec = importlib.util.spec_from_file_location("offline", ROOT / "examples/regions/mosaic/build.py")
offline = importlib.util.module_from_spec(spec)
spec.loader.exec_module(offline)

# This test authority signs only the embedded fixtures. The page accepts no
# outside packages or trust roots. Use a fresh authority on every build.
FIXTURE = """
import {publicFixture} from './tools/transfer_fixture.mjs';
import {readFileSync} from 'node:fs';
const reference = JSON.parse(readFileSync('examples/transfers/reference.json'));
const fixture = publicFixture(process.argv[1], reference, 365 * 86400);
process.stdout.write(JSON.stringify(fixture));
"""


def bundle(ink, sdk, notices):
    f = json.loads(subprocess.check_output(
        ["node", "--input-type=module", "-e", FIXTURE, "--", str(ink)], cwd=ROOT, timeout=120))
    catalog = json.loads(base64.b64decode(f["catalog"]))["catalog"]
    f["expires"] = min(catalog["expires"], catalog["issued"] + f["trust"]["max_age_seconds"])
    f["sequence"] = catalog["sequence"]
    with tempfile.TemporaryDirectory(prefix="ink-transfer-build-") as tmp:
        guest = Path(tmp) / "guest.wasm"
        subprocess.check_output([str(ink), "sandbox", "export-guest", "-o", str(guest)], cwd=ROOT)
        image = guest.read_bytes()
    f["guest"] = hashlib.sha256(image).hexdigest()

    execute, manifest = offline.sdk_files(sdk / "executable")
    data, reader = offline.sdk_files(sdk / "data", data_only=True)
    for name in ("channel.mjs", "checkpoints.mjs"):
        if data[name] != execute[name]:
            raise ValueError("Different worker protocol files")
    if execute["ink-sandbox.wasm"].count(image) != 1 or image in data["ink-sandbox.wasm"]:
        raise ValueError("Expected one matching compiler and a separate data-only runtime")

    wasm = execute["ink-sandbox.wasm"]
    boot, client = offline.inline_sdk(execute, manifest)
    checkpoints = data["checkpoints.mjs"].decode().replace("export function ", "function ")
    reader_api = data["data.mjs"].decode().replace("\r\n", "\n")
    reader_api = offline.replace(reader_api, "import {channel, copyBytes, mib} from './channel.mjs';", "")
    reader_api = offline.replace(reader_api, "export {memoryCheckpoints, indexedDBCheckpoints} from './checkpoints.mjs';", "")
    reader_api = offline.replace(reader_api, "export async function createDataReader(", "async function createDataReader(")
    code = (HERE / "transfers.mjs").read_text(encoding="utf-8")
    for key, value in [
        ("/*EXECUTABLE*/", client), ("/*READER*/", offline.inline_channel(data) + "\n" + reader_api),
        ("/*CHECKPOINTS*/", checkpoints),
        ("__EXEC_BOOT__", offline.literal(boot)),
        ("__READ_BOOT__", offline.literal(offline.inline_worker(data, reader))),
        ("__FIXTURE__", offline.literal(f)),
    ]:
        code = offline.replace(code, key, value)
    if "</script" in code.lower():
        raise ValueError("Invalid closing marker")

    licenses = offline.notices_for(ROOT, notices)
    buf = io.BytesIO()
    with ZipFile(buf, "w") as z:
        for name, text in licenses.items():
            z.writestr(ZipInfo(name), text.encode(), compress_type=ZIP_DEFLATED)
        if notices:
            for p in sorted(notices.glob("*.crate")):
                z.writestr(ZipInfo("notices/" + p.name), p.read_bytes(), compress_type=ZIP_DEFLATED)
    page = (HERE / "transfers.html").read_text(encoding="utf-8")
    for key, value in [
        ("/*STYLE*/", (HERE / "transfers.css").read_text(encoding="utf-8")),
        ("__SCRIPT_HASH__", offline.b64(hashlib.sha256(code.encode()).digest())),
        ("__EXEC_WASM__", offline.pack(wasm)), ("__READ_WASM__", offline.pack(data["ink-sandbox.wasm"])),
        ("__LICENSES__", offline.b64(buf.getvalue())), ("/*APPLICATION*/", code),
    ]:
        page = offline.replace(page, key, value)
    return page.encode(), f["expires"]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("output", type=Path, help="a new HTML file")
    p.add_argument("--ink", type=Path, required=True, help="trusted Ink CLI")
    p.add_argument("--sdk", type=Path, required=True, help="directory containing data/ and executable/")
    p.add_argument("--notices", type=Path, help="release notice directory")
    args = p.parse_args()
    notices = args.notices
    if not notices and (args.sdk.parent / "notices").is_dir():
        notices = args.sdk.parent / "notices"
    page, expiry = bundle(args.ink.resolve(), args.sdk, notices)
    args.output.parent.mkdir(exist_ok=True, parents=True)
    with args.output.open("xb") as out:
        out.write(page)
    print(json.dumps({"bytes": len(page), "sha256": hashlib.sha256(page).hexdigest(),
                      "fixture_expires_unix": expiry}))


if __name__ == "__main__":
    main()
