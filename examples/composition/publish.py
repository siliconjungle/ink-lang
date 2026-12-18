#!/usr/bin/env python3
"""Try two independently signed Ink extensions in a private local directory.

Only use with trusted example sources and a trusted CLI. All signing keys in
this exercise are disposable. No credential, service or network is needed.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
PACKAGES = HERE.parent / "packages"
STAGES = {"sample": ("draw", "draw"), "total": ("counter", "add")}


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def run(ink, work, inputs):
    def call(*args, refusal=None):
        proc = subprocess.run([ink, *args], cwd=work, capture_output=True, timeout=120)
        if refusal is not None:
            require(proc.returncode != 0 and not proc.stdout and refusal.encode() in proc.stderr,
                    "Expected rejection for " + str(args[1]) + " was not observed")
        elif proc.returncode:
            raise SystemExit(proc.stderr.decode("utf-8", errors="replace").strip())
        return proc.stdout

    profile = json.loads(call("sandbox", "doctor"))["profile"]

    def isolated(*args):
        data = json.loads(call("sandbox", *args, "--isolated"))
        require(data["isolation"] == profile, "Unexpected worker profile")
        return data

    # This example acts out three roles. A real recipient obtains its trust
    # anchor and two host policies independently of any package download.
    root = ("--root", "operator.key")
    call("registry", "keygen", "operator.key")
    call("registry", "init", "origin", "--id", "sample.local", *root, "-o", "trust.json")
    authors, interfaces, bindings = {}, [], []
    for stage, (name, _) in STAGES.items():
        source = PACKAGES / name
        package = name + ".inkpkg"
        api = name + ".inki"
        key, signature = name + ".key", name + ".signature.json"
        # Author. Only locally authored source enters ordinary compiler commands.
        call("package", "pack", source, "-o", package)
        call("package", "api", source, "-o", api)
        interfaces.extend(["--api", stage, api])
        authors[name] = call("registry", "keygen", key).decode().strip()
        call("registry", "sign", package, "--key", key, "-o", signature)
        # Operator. Approval is specific to this package name.
        call("registry", "grant", "origin", "sample." + name, authors[name], *root)
        call("registry", "publish", "origin", package, "--signature", signature, *root)
    require(len(set(authors.values())) == 2, "Expected separate authors")

    def mirror():
        call("registry", "mirror", "public", "--source", "origin",
             "--trust", "trust.json", "--cache", "operator-cache")

    mirror()
    # Recipient. Check public signatures and types before admitting any code.
    reviewed = isolated("plan", HERE / "plan.json", *interfaces, "--pin", "reviewed.json")
    reader = ("--trust", "trust.json", "--cache", "reader-cache")
    online = (*reader, "--source", "public")
    offline = (*reader, "--offline")
    permissions = {}
    for stage, (name, entry) in STAGES.items():
        policy = PACKAGES / name / "host-policy.json"
        downloaded = "received-" + name + ".inkpkg"
        call("registry", "fetch", "sample." + name, "=1.0.0", "-o", downloaded, *online)
        inspected = isolated("inspect", downloaded, *online)
        require(inspected["provenance"], "Missing signed release")
        report = inspected["report"]
        permissions[stage] = report["entries"][entry]["requires"]
        approved = json.loads(policy.read_bytes())["package_sha256"]
        require(report["package_sha256"] == approved,
                f"Review your changes to sample.{name} before updating the host policy. "
                f"Canonical digest from the isolated compiler: {report['package_sha256']}")
        bindings.extend(["--bind", stage, downloaded, policy])

    # One reviewed interface, two isolated Wasm instances and one host save.
    (work / "inputs.json").write_text(json.dumps(inputs), encoding="utf-8")
    args = ["compose", "reviewed.json", *bindings, "--input", "inputs.json", "--state", "save"]
    totals = []
    for access in (online, offline):
        response = isolated(*args, *access)
        require(set(response["provenance"]) == set(STAGES), "Missing signed stage")
        receipt = response["receipt"]
        value = receipt["outputs"]["total"]["value"]
        changes = receipt["stages"]["total"]["events"]
        require(len(changes) == 1 and changes[0]["value"]["value"] == value and
                not receipt["stages"]["sample"]["events"], "Unexpected event")
        totals.append(value)
    require(1 <= totals[0] <= 4 and totals[1] == 2 * totals[0], "Unexpected draw or restore")

    # Refresh explicitly. An offline recipient learns about withdrawals only
    # after receiving a newer authenticated catalog.
    before = (work / "save").read_bytes()
    call("registry", "revoke", "origin", "publisher", authors["draw"], *root)
    mirror()
    call("registry", "refresh", "public/catalog.json", *reader)
    call("sandbox", *args, "--isolated", *offline, refusal="revoked publisher")
    call("registry", "verify", "received-counter.inkpkg", *offline)
    require((work / "save").read_bytes() == before, "A denied update changed the save")
    return dict(profile=profile, inputs=inputs, totals=totals, permissions=permissions,
                interface_sha256=reviewed["interface_sha256"],
                save_sha256=hashlib.sha256(before).hexdigest(),
                revoked_draw_blocked=True, counter_still_authorized=True, save_unchanged=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ink", type=Path, required=True, help="Path to the trusted Ink CLI")
    parser.add_argument("--seed", type=int)
    parser.add_argument("--slot", type=int)
    options = parser.parse_args()
    inputs = json.loads((HERE / "inputs.json").read_bytes())
    for key in ("seed", "slot"):
        value = getattr(options, key)
        if value is not None:
            require(0 <= value < 2**32, f"{key} must be an unsigned 32-bit integer")
            inputs[key] = value
    with tempfile.TemporaryDirectory(prefix="ink publish ") as d:
        result = run(options.ink.resolve(strict=True), Path(d), inputs)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
