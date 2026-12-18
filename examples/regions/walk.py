#!/usr/bin/env python3
"""Run the bundled, trusted examples through the public Ink CLI.

The host chooses the region, authored rows, packages and budgets. Ink code
chooses the generated values. No signing key, registry or network is needed.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
PACKAGES = HERE.parent / "packages"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def cells(report):
    # This fixture supplies one row with a single value per visible cell.
    result = {}
    for row in report["output"]["rows"]:
        address = row["id"]["address"]
        if address["layer"] == 2:
            x, y, z = address["cell"]
            require(z == 0 and (x, y) not in result, "Unexpected layer 2 row")
            require(len(row["words"]) == 1, "Expected one word per sample")
            result[x, y] = row["words"][0]
    return [[result[x, y] for x in range(-1, 3)] for y in range(-1, 2)]


def walk(ink, work, seed, steps):
    def call(*args, refusal=None):
        p = subprocess.run([ink, *args], cwd=work, capture_output=True, timeout=120)
        if refusal is not None:
            require(p.returncode != 0 and not p.stdout and refusal.encode() in p.stderr,
                    "Expected a rejection on the old graph")
        elif p.returncode:
            raise SystemExit(p.stderr.decode("utf-8", errors="replace").strip())
        return p.stdout

    # Ordinary package commands only see the trusted local example sources.
    for name in ("fill", "mosaic", "mosaic-pick"):
        call("package", "pack", PACKAGES / name, "-o", name + ".inkpkg")
    for name in ("mosaic", "mosaic-pick"):
        call("package", "api", PACKAGES / name, "-o", name + ".inki")
    api = json.loads(call("package", "compare", "mosaic.inki", "mosaic-pick.inki"))
    require(api["compatible"], "Incompatible public interfaces")

    def generate(slot, plan, previous=None, *, algorithm="mosaic", budget=64, refuse=False):
        (work / "request.json").write_text(json.dumps(plan), encoding="utf-8")
        args = ["sandbox", "generate", "request.json", "--isolated", "--budget", str(budget)]
        for layer, package in [("1", "fill"), ("2", algorithm)]:
            args.extend(["--bind", layer, package + ".inkpkg", PACKAGES / package / "host-policy.json"])
        if previous:
            # The trusted host keeps this digest separately from the file.
            args.extend(["--resume", previous["slot"], previous["checkpoint_sha256"]])
        path = work / slot
        raw = call(*args, "--save", slot, refusal="graph changed" if refuse else None)
        if refuse:
            require(not path.exists(), "Incompatible checkpoint produced an output")
            return
        r = json.loads(raw)
        require(r["isolated"] and r["checkpoint_sha256"] == sha256(path.read_bytes()).hexdigest(),
                "Missing restricted worker or incorrect checkpoint")
        require(r["status"] == ("pending" if slot == "pause" else "complete"),
                "Unexpected region status")
        return dict(r, slot=slot)

    start = json.loads((HERE / "start.json").read_bytes())
    edit = json.loads((HERE / "edit.json").read_bytes())
    start["seed"] = edit["seed"] = seed
    pending = generate("pause", start, budget=21)
    require(pending["evaluated"] == 21 and pending["output"] is None,
            "A pending request must withhold partial rows")
    first = generate("first", start, pending)
    before = cells(first)
    require(before[1][1] == 77 and before[1][2] != 0, "Lost authored row or exclusion")
    edited = generate("edited", edit, first)
    after = cells(edited)
    require(after[1][1:3] == [77, 88] and edited["evaluated"] == 4, "Incorrect edit")

    # A compatible API does not make a different algorithm's cache safe.
    old_graph = (pending, first)
    for old in old_graph:
        generate("rejected", start, old, algorithm="mosaic-pick", refuse=True)
    inputs = dict(start, writes=start["writes"] + edit["writes"])
    upgraded = generate("upgrade", inputs, algorithm="mosaic-pick")
    require(upgraded["graph_sha256"] != first["graph_sha256"] and cells(upgraded) == after,
            "Changed algorithm did not reproduce the authored result")

    # Move a fixed-size window. After four moves both authored cells have left
    # the window. Come back with a new request using the retained inputs.
    current = upgraded
    evaluations = []
    for index, dx in enumerate([*range(1, steps + 1), 0]):
        window = dict(layer=2, low=[dx - 1, -1, 0], high=[dx + 2, 1, 0])
        request = dict(inputs, demand=[window], writes=[])
        proposal = generate(f"window-{index}", request, current, algorithm="mosaic-pick")
        require(proposal["demanded"] == 31 and len(proposal["output"]["rows"]) == 31,
                "Window retention grew or lost a dependency")
        if current is not upgraded:
            (work / current["slot"]).unlink()
        current = proposal
        evaluations.append(current["evaluated"])
    require(cells(current) == after and current["checkpoint_sha256"] == upgraded["checkpoint_sha256"],
            "Returning to the first window changed the checkpoint")
    return dict(seed=seed, before=before, after=after, paused=pending["evaluated"],
                initial=first["evaluated"], edited=edited["evaluated"],
                old_checkpoints_refused=len(old_graph), upgraded=upgraded["checkpoint_sha256"],
                evaluations=evaluations, returned=current["checkpoint_sha256"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ink", type=Path, required=True)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--steps", type=int, default=4, help="Columns to move before returning")
    args = parser.parse_args()
    require(0 <= args.seed < 2**32, "Expected a u32 seed")
    require(1 <= args.steps <= 32, "This example accepts 1 to 32 columns")
    with tempfile.TemporaryDirectory(prefix="ink walk ") as name:
        result = walk(args.ink.resolve(strict=True), Path(name), args.seed, args.steps)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
