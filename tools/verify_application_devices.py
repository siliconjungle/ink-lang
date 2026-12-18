#!/usr/bin/env python3
"""Qualify devices on a trusted generated application. No network service required.

Build only trusted Ink output. Hardware is required unless --allow-software
is explicit. A virtual display also needs --window if it should be tested.
"""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys


def require(test, message):
    if not test:
        raise ValueError(message)


def build(project, backend, offline):
    features = ["application-proof"]
    if sys.platform == "darwin" and backend == "vulkan":
        features.append("vulkan-portability")
    run = subprocess.run(
        [os.environ.get("CARGO", "cargo"), "build", "--release",
         "--frozen" if offline else "--locked", "--manifest-path", str(project / "Cargo.toml"),
         "--message-format=json-render-diagnostics", "--features", ",".join(features),
         "--bin", "ink-application"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=1800,
    )
    if run.returncode:
        print(run.stderr, file=sys.stderr)
        run.check_returncode()
    paths = [
        Path(obj["executable"])
        for obj in map(json.loads, run.stdout.splitlines())
        if obj.get("reason") == "compiler-artifact" and obj.get("executable")
        and obj["target"]["name"] == "ink-application"
    ]
    require(len(paths) == 1, "expected one native application binary")
    return paths[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--backend", choices=["metal", "dx12", "vulkan"], required=True)
    parser.add_argument("--trace", type=Path, default=Path(__file__).resolve().parents[1] / "examples/graphics/input.json")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--report", type=Path, help="write JSON to a fresh file instead of standard output")
    parser.add_argument("--allow-software", action="store_true")
    parser.add_argument("--window", action="store_true", help="also check a hidden desktop surface")
    parser.add_argument("--audio", action="store_true", help="exercise silent output and stream restart")
    parser.add_argument("--controller-ms", type=int, help="sample mapped gamepads for a fixed duration")
    parser.add_argument("--require-motion", action="store_true", help="require a complete stick and button cycle")
    args = parser.parse_args()
    if args.require_motion and args.controller_ms is None:
        parser.error("--require-motion needs --controller-ms")
    if args.controller_ms is not None and not 250 <= args.controller_ms <= 120000:
        parser.error("controller duration must be between 250 and 120000 ms")
    app = args.bundle.resolve()
    desc = json.loads((app / "app.json").read_bytes())
    require(desc["native"], "expected native build")
    if args.controller_ms is not None:
        require(desc["timed"], "controller check requires TimedInput")
    exe = build(app / "native", args.backend, args.offline)
    trace = args.trace.resolve()
    env = dict(os.environ, WGPU_BACKEND=args.backend)

    def check(*argv):
        return json.loads(subprocess.check_output([exe, *argv], env=env, timeout=180))

    mode = "--check-gpu-any" if args.allow_software else "--check-gpu"
    gpu = check(mode, args.backend, trace)
    require(gpu["core"] == desc["core_sha256"] and gpu["fixture"] == desc["id"], "unexpected test program")
    require(gpu["backend"].lower() == args.backend and gpu["notification"] and gpu["forced_loss"], "missing recovery")
    require(gpu["required_hardware"] == (not args.allow_software), "unexpected qualification mode")
    hardware = gpu["device_type"] in {"IntegratedGpu", "DiscreteGpu"}
    require(hardware or args.allow_software, "unqualified device")
    report = {
        "format": "ink-device-report-v1", "gpu": gpu,
        "trace_sha256": sha256(trace.read_bytes()).hexdigest(),
        "binary_sha256": sha256(exe.read_bytes()).hexdigest(),
        "physical_adapter_reported": hardware,
        "portability_layer": sys.platform == "darwin" and args.backend == "vulkan",
    }
    if args.window:
        window = check("--window-check", trace)
        for key in ("backend", "device_type"):
            require(window["adapter"][key] == gpu[key], "surface adapter classification mismatch")
        require(window["snapshot_sha256"] == gpu["snapshot_sha256"], "window model snapshot differs")
        report["window"] = True
    if args.audio:
        report["audio"] = check("--check-audio")
        require(report["audio"]["silent"] and report["audio"]["completion_once"], "audio check incomplete")
    if args.controller_ms is not None:
        if args.require_motion:
            print("Move a stick and release it, then press and release a button on the same pad.", file=sys.stderr, flush=True)
        mode = "--check-controller-motion" if args.require_motion else "--check-controller"
        result = check(mode, str(args.controller_ms))
        require(result["mapped"] > 0 and result["focus_cycle"], "gamepad check incomplete")
        require(not args.require_motion or result["controllers_with_both"] > 0, "missing controller movement")
        report["controller"] = result
    line = json.dumps(report, allow_nan=False, sort_keys=True)
    if args.report:
        with args.report.open("x", encoding="utf-8") as file:
            print(line, file=file)
    else:
        print(line)


if __name__ == "__main__":
    main()
