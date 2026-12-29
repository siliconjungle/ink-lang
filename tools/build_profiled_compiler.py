#!/usr/bin/env python3
"""Build a host Ink compiler using Rust/LLVM instrumentation PGO."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

if __package__:
    from .portable_build import portable_env
else:
    from portable_build import portable_env


ROOT = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""
EXAMPLES = (
    "hello", "numeric-primitives", "collection-edits", "stateful-numerics",
    "record-updates", "local-pathfinding", "learned-program", "graphics/application",
    "graphics/estuary", "crdts/tagged_retained_run_text_document", "immutable-library-queries",
)


def digest(path):
    with path.open("rb") as stream:
        result = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            result.update(chunk)
        return result.hexdigest()


def version(command, env):
    return subprocess.check_output(command, cwd=ROOT, env=env, text=True).strip()


def llvm_version(text):
    match = re.search(r"LLVM version:?\s+([0-9]+)\.([0-9]+)", text)
    if not match:
        raise ValueError("could not determine the LLVM version")
    return match.groups()


def toolchain(profdata, env):
    rustc = env.get("RUSTC", "rustc")
    info = version([rustc, "-vV"], env)
    host = next(line[6:] for line in info.splitlines() if line.startswith("host: "))
    sysroot = Path(version([rustc, "--print", "sysroot"], env))
    if profdata is None:
        profdata = sysroot / "lib" / "rustlib" / host / "bin" / ("llvm-profdata" + EXE)
    if not profdata.is_file():
        raise ValueError("install rustup component llvm-tools-preview or pass --llvm-profdata PATH")
    # llvm-tools can depend on the dynamic LLVM library in the rustc sysroot.
    tools = env.copy()
    key = {"darwin": "DYLD_LIBRARY_PATH", "win32": "PATH"}.get(sys.platform, "LD_LIBRARY_PATH")
    lib = sysroot / ("bin" if os.name == "nt" else "lib")
    tools[key] = os.pathsep.join(filter(None, (str(lib), tools.get(key))))
    profdata = profdata.resolve()
    llvm = version([profdata, "--version"], tools)
    if llvm_version(info) != llvm_version(llvm):
        raise ValueError("llvm-profdata and rustc must use matching LLVM versions")
    return host, profdata, tools, {"rustc": info, "llvm_profdata": llvm}


def compilation_env(env, work, flag):
    result = portable_env(ROOT, dict(env, CARGO_TARGET_DIR=str(work / "target")), native=True)
    flags = result["CARGO_ENCODED_RUSTFLAGS"]
    if any(f.removeprefix("-C").partition("=")[0] in {"profile-generate", "profile-use"}
           for f in flags.split("\x1f")):
        raise ValueError("remove existing profile-generate or profile-use flags before building")
    if "\x1f" in flag:
        raise ValueError("profile path contains Cargo's rustflags separator")
    result.update(CARGO_ENCODED_RUSTFLAGS=flags + "\x1f-C" + flag, CARGO_INCREMENTAL="0")
    return result


def compile_release(command, env):
    # A source edit between phases can leave a successful build using only
    # part of the profile. LLVM reports this on stderr, even on exit code 0.
    stale = False
    with subprocess.Popen(command, cwd=ROOT, env=env, stderr=subprocess.PIPE,
                          text=True, errors="replace") as cargo:
        for line in cargo.stderr:
            sys.stderr.write(line)
            if "function control flow change detected (hash mismatch)" in line:
                stale = True
    if cargo.returncode:
        raise subprocess.CalledProcessError(cargo.returncode, command)
    if stale:
        raise ValueError("LLVM rejected stale counters. Retry with unchanged sources")


def exercise(binary, work, env):
    """Hash both target trees, including sidecars, after uncached builds."""
    outputs = {}
    for name in EXAMPLES:
        source = Path("examples") / (name + ".ink")
        outputs[source.as_posix()] = digest(ROOT / source)
        for target in ("javascript", "rust"):
            with tempfile.TemporaryDirectory(dir=work) as tmp:
                directory = Path(tmp)
                output = directory / ("module.mjs" if target == "javascript" else "module")
                subprocess.run([binary, "build", source, "--target", target, "-o", output],
                               cwd=ROOT, env=env, check=True, stdout=subprocess.DEVNULL)
                files = {p.relative_to(directory).as_posix(): digest(p)
                         for p in directory.rglob("*") if p.is_file()}
                if not output.exists() or not files:
                    raise ValueError(f"missing {target} output for {source}")
                outputs[f"{name}/{target}"] = files
    return outputs


def build(args):
    output = args.output.absolute()
    if output.exists() or output.is_symlink():
        raise ValueError(f"choose an unused output directory ({output} already exists)")
    env = os.environ.copy()
    for name in ("LLVM_PROFILE_FILE", "INK_KNOWLEDGE_ROOT", "INK_PLANNER", "INK_LIBRARY_ROOT"):
        env.pop(name, None)
    env["INK_BUILD_CACHE"] = ""
    host, profdata, tools, receipt = toolchain(args.llvm_profdata, env)
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".ink-pgo-", dir=output.parent) as tmp:
        work = Path(tmp)
        raw = work / "raw"
        raw.mkdir()
        profile = work / "ink.profdata"
        binary = work / "target" / host / "release" / ("ink" + EXE)
        # An explicit target keeps proc macros and build scripts uninstrumented.
        cmd = [args.cargo, "build", "--locked", "--release", "--target", host, "--bin", "ink"]
        if args.offline:
            cmd.append("--offline")
        compile_release(cmd, compilation_env(env, work, f"profile-generate={raw}"))
        training = dict(env, LLVM_PROFILE_FILE=str(raw / "ink-%m.profraw"))
        expected = exercise(binary, work, training)
        if not any(p.stat().st_size for p in raw.glob("*.profraw")):
            raise ValueError("the instrumented compiler produced no profile")
        subprocess.run([profdata, "merge", "-o", profile, raw], check=True, env=tools)
        compile_release(cmd, compilation_env(env, work, f"profile-use={profile}"))
        actual = exercise(binary, work, env)
        if actual != expected:
            changed = sorted(k for k in actual.keys() | expected.keys()
                             if actual.get(k) != expected.get(k))
            raise ValueError(f"profiled compiler output changed for {changed}")
        stage = work / "verified"
        stage.mkdir()
        shutil.copy2(binary, stage / binary.name)
        receipt.update(compiler_sha256=digest(binary), host=host, checked_outputs=actual)
        (stage / "receipt.json").write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n")
        stage.rename(output)
    print(output / binary.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "build/profiled",
                        help="new directory for the compiler and verification receipt")
    parser.add_argument("--llvm-profdata", type=Path, help="override rustup's LLVM tool")
    parser.add_argument("--cargo", default=os.environ.get("INK_CARGO", "cargo"))
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    try:
        build(args)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
