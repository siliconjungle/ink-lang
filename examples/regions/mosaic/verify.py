#!/usr/bin/env python3
"""Rebuild a trusted local Mosaic example in the browser and on the native CLI."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
from zipfile import ZipFile


HERE = Path(__file__).resolve().parent
FILES = {"plan.json", "receipt.json", "board.field", "LICENSE-Ink", "README.md"}
for stage in ("fill", "mosaic"):
    FILES.add(stage + ".inkpkg")
    FILES.update(stage + "/" + f for f in ("ink.json", "ink.lock", "lib.ink", "host-policy.json"))


def require(ok, message):
    if not ok:
        raise ValueError(message)


def replay(ink, directory, isolated):
    """Only process exports of our own test, including the fixed edited source."""
    src = directory.with_suffix(".zip")
    with ZipFile(src) as archive:
        require(sorted(archive.namelist()) == sorted(FILES), "Unexpected project contents")
        require(sum(f.file_size for f in archive.infolist()) < 2 << 20, "Oversize project")
        for name in sorted(FILES):
            target = directory / name
            target.parent.mkdir(exist_ok=True, parents=True)
            target.write_bytes(archive.read(name))

    def invoke(*args):
        return subprocess.check_output([ink, *args], cwd=directory, timeout=120)

    flags = ["--isolated"] if isolated else []
    for layer, name in enumerate(("fill", "mosaic"), 1):
        artifact, rebuilt = name + ".inkpkg", name + ".local"
        invoke("package", "pack", name, "-o", rebuilt)
        require((directory / rebuilt).read_bytes() == (directory / artifact).read_bytes(),
                "Repackaging changed " + name)
        flags.extend(["--bind", str(layer), artifact, name + "/host-policy.json"])
    original = json.loads((directory / "receipt.json").read_bytes())
    current = json.loads(invoke("sandbox", "generate", "plan.json", *flags,
                                "--workers", "2", "--save", "rebuilt.field"))
    data = (directory / "board.field").read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    require((directory / "rebuilt.field").read_bytes() == data, "Different field bytes")
    require(original["checkpoint_sha256"] == current["checkpoint_sha256"] == digest, "Wrong field digest")
    require(current["isolated"] == isolated and current["workers_per_stage"] == 2, "Unexpected isolation")
    # Only an edit receipt has an earlier field to compare with.
    def values(r):
        return [(v["id"], v["words"]) for v in r["output"]["rows"]]

    require(values(original) == values(current), "Different generated rows")
    return {"name": directory.name, "field": digest, "zip": hashlib.sha256(src.read_bytes()).hexdigest()}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("page", type=Path, help="HTML built locally by build.py")
    p.add_argument("--ink", type=Path, required=True)
    p.add_argument("--isolated", action="store_true", help="require restricted native child workers")
    p.add_argument("--browser", choices=["chromium", "firefox", "webkit"], action="append")
    args = p.parse_args()
    prior = None
    for engine in args.browser or ["chromium"]:
        with tempfile.TemporaryDirectory(prefix="ink-viewer-check-") as tmp:
            output = subprocess.check_output(["node", HERE / "browser.mjs", args.page.resolve(), engine, tmp],
                                             timeout=420)
            report = json.loads(output)
            report["isolated"] = args.isolated
            projects = [replay(args.ink.resolve(), Path(tmp) / name, args.isolated)
                        for name in ("start", "moved", "ranked", "restored", "edited")]
            require(projects[0]["field"] != projects[2]["field"], "Different algorithms shared a checkpoint")
            require(projects[0]["zip"] == projects[3]["zip"], "Restoring 1.1 changed the initial project")
            require(prior is None or projects == prior, "Browser archives differ")
            prior = projects
            print(json.dumps({**report, "projects": projects}), flush=True)


if __name__ == "__main__":
    main()
