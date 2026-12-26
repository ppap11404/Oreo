"""Exercise AI edits, failure isolation, recovery and replay in a private mod.

Run python -m tools.forge_examples.workflow --studio PATH --data PATH.
No game window, listener, installation changes or network connection.
"""
from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


@contextlib.contextmanager
def connect(studio, data, project):
    """A fresh service for the project. Only the caller may advance its world."""
    with subprocess.Popen([studio, "--mod", project, "--data", data, "--serve"],
                          cwd=project.parent, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)) as proc:
        sequence = 0

        def call(method, params=None, *, reject=False):
            nonlocal sequence
            sequence += 1
            request = dict(jsonrpc="2.0", id=sequence, method=method, params=params or {})
            proc.stdin.write(json.dumps(request, ensure_ascii=False).encode() + b"\n")
            proc.stdin.flush()
            response = json.loads(proc.stdout.readline())
            require(response.get("id") == sequence, f"Unexpected response for {method}")
            if reject:
                require("error" in response, f"{method} unexpectedly succeeded")
                return response["error"]
            require("result" in response, f"{method} failed: {response.get('error')}")
            return response["result"]

        try:
            yield call
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=20)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def hashes(root):
    return {p.relative_to(root).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in root.rglob("*") if p.is_file()}


def plan(call, base, edits):
    args = dict(base=base, edits=edits)
    proposed = call("project.plan", args)
    return dict(args, candidate=proposed["candidate"])


def demonstrate(studio, data, project):
    original = hashes(project)
    with connect(studio, data, project) as call:
        schema = call("engine.describe", {"section": "signatures", "key": "Ability.cast"})
        require(schema["phase"] == "simulation", "Missing ability contract")
        arc = call("project.index", {"target": "lab.arc/abilities/Arc"})
        base = arc["revision"]
        require("Scenarios/arc.json" in arc["impact"]["scenarios"], "Missing dependency")
        baseline = call("test.accept", dict(base=base))["baseline"]

        # Demonstrate a real regression. The normal cost is 30, so 70 remains.
        change = dict(call("edit.describe")["example"], value=37)
        broken = plan(call, base, [change])
        failed = call("project.apply", dict(broken, verify=True, baseline=baseline))
        require(not failed["ok"] and not failed["saved"], "Bad edit was accepted")
        first = failed["comparison"]["firstObservedDifference"]
        require(first["frame"] == 20 and first["observed"]["actual"] == 63, "Wrong first failure")
        reduced = call("project.probe", dict(broken, method="test.minimize",
                                             params=dict(scenario="arc.json")))["result"]
        require(reduced["verified"] and reduced["after"]["frames"] == 20, "Cannot reduce failure")
        verify = call("project.probe", dict(broken, method="sim.test",
                                            params=dict(scenario=reduced["scenario"])))
        require(not verify["ok"] and not verify["saved"], "Counterexample did not reproduce")
        require(hashes(project) == original, "Probe changed the original")

        # Ability costs are charged against the unmodified base. The displayed
        # attribute can stay positive after a modifier even at base zero.
        modifier = dict(op="create", target="lab.arc/effects/ChargeBonus",
                        value=dict(kind="modifier", operation="flat", attribute="charge",
                                   value=10, duration=45))
        inflated = plan(call, base, [modifier])
        affected = call("project.index", {"target": "Scenarios/arc.json"})["scenario"]
        affected["actions"].append(dict(op="effect", actor="pilot", name="ChargeBonus", frame=19))
        generated = call("project.probe", dict(inflated, method="test.generate",
                                                params=dict(scenario=affected)))["result"]
        insufficient, = [s for s in generated["cases"] if s["title"] == "insufficient attribute"]
        insufficient["assertions"].append(dict(frame=20, actor="pilot", metric="attribute",
                                                name="charge", value=10))
        observed = call("project.probe", dict(inflated, method="sim.test",
                                               params=dict(scenario=insufficient)))["result"]
        require(observed["ok"], "Base charge and effective charge were conflated")

        # A new plugin, a generated map and the acceptance case form one edit.
        spec = call("map.describe")["examples"]["range"]
        sample = call("map.generate", dict(spec=spec))
        check = call("map.analyze", {"base64": sample["base64"]})
        require(check["ok"] and sample["sha256"] == check["sha256"], "Map round-trip failed")
        case = dict(version=1, plugin="lab.range", map="project/training.map",
                    seed=487, frames=30, captures=[], actions=[],
                    actors={"pilot": {"owner": "human", "type": "APOC"}},
                    assertions=[dict(frame=20, actor="pilot", metric="health", op="gt", value=0)])
        edits = [dict(op="map", name="training", spec=spec),
                 dict(op="plugin", id="lab.range", folder="Range", dependencies={"lab.arc": "^1.0"}),
                 dict(op="scenario", name="training", scenario=case)]
        proposal = plan(call, base, edits)
        dependencies = call("project.probe", dict(proposal, method="project.index",
                                                   params={"target": "lab.arc/@manifest"}))["result"]
        require("Scenarios/training.json" in dependencies["impact"]["scenarios"],
                "Missing transitive plugin dependency in preview")
        checked = call("project.verify", dict(base=base, edits=edits))
        require(checked["ok"] and checked["tests"]["passed"] == 5, "Candidate failed")
        require(checked["candidate"] == proposal["candidate"], "Preview drifted")
        require(hashes(project) == original, "Verification changed the mod")

        # Adding a test changes the acceptance set. Never reuse the old
        # baseline for a different set of assertions.
        saved = call("project.apply", dict(proposal, verify=True))
        require(saved["saved"] and saved["ok"], "Expected verified commit")
        receipt = saved["transaction"]
        require(receipt["revision"] == proposal["candidate"], "Unexpected commit")
        matrix = call("test.sweep", dict(scenario="training.json", seeds=[1, 487, 1701]))
        require(matrix["passed"] == 3, "Seed regression")
        package = call("pack.build", dict(base=receipt["revision"]))
        warm = call("pack.build", dict(base=receipt["revision"]))
        require(package["id"] == warm["id"] and warm["cache"]["encoded"] == 0,
                "Build is not repeatable")
        files = call("pack.verify", dict(id=package["id"]))["files"]
        require("Maps/training.map" in files and "Scenarios/training.json" not in files,
                "Bad published content")
        call("project.undo", dict(base=receipt["revision"], undo=receipt["undo"]))
        require(hashes(project) == original, "Rollback changed the source")

        # A runtime error cannot create a new checkpoint or queue more orders.
        # Keep the healthy checkpoint and the unedited project available.
        plugin = next(p for p in call("project.inspect")["plugins"] if p["id"] == "lab.arc")
        fault = plugin["sources"]["simulation"] + (
            "\nlocal ticks=0\nfunction on_frame(n)\n"
            "  ticks=ticks+1 if ticks==4 then error('intentional failure') end\nend\n")
        corrupt = plan(call, base, [dict(op="source", plugin="lab.arc", role="simulation", text=fault)])
        call("project.probe", dict(corrupt, method="sim.open",
                                   params=dict(map="sample/breakwater.map", seed=77)))
        healthy = call("sim.step", dict(frames=2))
        call("sim.checkpoint", dict(name="healthy"))
        call("sim.step", dict(frames=4), reject=True)
        stopped = call("sim.status")
        require(stopped["error"] and stopped["frame"] == 4, "Fault did not stop the world")
        call("sim.checkpoint", dict(name="bad"), reject=True)
        call("sim.step", dict(frames=1), reject=True)
        call("sim.record", reject=True)
        require(call("sim.status") == stopped, "Faulted world was modified")
        require(call("sim.restore", dict(name="healthy"))["hash"] == healthy["hash"],
                "Could not restore the healthy world")
        require(hashes(project) == original, "Faulted proposal changed the source")

        # Persist only validated public inputs. Validate from a new process.
        call("sim.open", dict(map="sample/breakwater.map", seed=77, base=base))
        users = call("sim.query", dict(owner="Pilot", type="APOC"))
        actor = users["entities"][0]["id"]
        order = dict(op="guard", actor=actor)
        outcome = call("sim.step", dict(frames=12, orders=[order, order]))
        replies = outcome["firstReceipts"]
        require(len(replies) == 2 and all(r["observed"] and r["applied"] for r in replies),
                "Lost repeated orders")
        record = call("sim.record")
    with connect(studio, data, project) as call:
        replay = call("sim.replay", dict(record=record))
        require(replay["verified"] and replay["state"]["hash"] == outcome["hash"], "Replay diverged")
        wrong = dict(record, expected=dict(record["expected"], stateHash="different"))
        call("sim.replay", dict(record=wrong), reject=True)
        require(call("sim.status")["hash"] == outcome["hash"], "Failed replay replaced the room")
    require(hashes(project) == original, "Source changed")
    return dict(ok=True, failure=reduced["failure"], reduced=reduced["after"],
                tests=checked["tests"]["passed"], seeds=matrix["passed"],
                build=package["id"], reused=warm["cache"]["reused"],
                replay=outcome["hash"], restored=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--studio", required=True, type=Path)
    parser.add_argument("--data", required=True, type=Path)
    parser.add_argument("--example", type=Path, default=ROOT / "examples/gameplay/EngineLab")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="oreo-forge-") as tmp:
        copy = Path(tmp) / "Mods/ForgeWorkshop"
        shutil.copytree(args.example, copy)
        result = demonstrate(args.studio.resolve(strict=True), args.data.resolve(strict=True), copy)
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
