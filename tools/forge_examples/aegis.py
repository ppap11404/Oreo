"""OreoStudio 1.1.0, Forge protocol 1. Run from the repository root.

python -m tools.forge_examples.aegis --studio PATH --data PATH [--graphics PATH]

This exercises the real simulation in a disposable copy of AegisLab. No game
process or network listener is started. --graphics compares a separate Studio
--suite report, including every authored action and assertion observation.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile


EXAMPLE = Path(__file__).resolve().parents[2] / "examples/gameplay/AegisLab"
REFLECT = "01-reflect.json"
# Each authored successful skill activation. Zero-based action indices.
CASTS = {
    REFLECT: [0],
    "02-guard.json": [2],
    "04-overload.json": [1],
    "05-barriers.json": [4, 9],
    "08-expired.json": [0],
    "09-crossfire.json": [2, 3],
    "10-escape.json": [0],
}
REJECTIONS = {"cooldown", "not_granted", "tags", "attribute"}


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def load(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def run(studio, data, project, requests):
    """Batch ordered calls through one short-lived stdio service."""
    lines = [
        json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params})
        for i, (method, params) in enumerate(requests, 1)
    ]
    result = subprocess.run(
        [studio, "--mod", project, "--data", data, "--serve"],
        cwd=project.parent,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        input=("\n".join(lines) + "\n").encode(),
        stdout=subprocess.PIPE,
        timeout=300,
        check=True,
    )
    replies = result.stdout.splitlines()
    require(len(replies) == len(lines), "Incomplete JSON-RPC stream")
    values = []
    for i, line in enumerate(replies, 1):
        reply = json.loads(line)
        method = requests[i - 1][0]
        require(reply.get("id") == i and "result" in reply, f"{method} failed: {reply}")
        values.append(reply["result"])
    return values


def projectile_proof(call, scenario):
    # Observe the projectile just before contact, just after, and once settled.
    steps = [
        ("sim.open", {"scenario": scenario, "trace": True}),
        ("sim.step", {"frames": 27}), ("sim.query", {}),
        ("sim.checkpoint", {"name": "approach"}),
        ("sim.step", {"frames": 1}), ("sim.query", {}),
        ("sim.step", {"frames": 9}), ("sim.query", {}), ("sim.events", {"limit": 256}),
        ("sim.restore", {"name": "approach"}),
        ("sim.step", {"frames": 10}), ("sim.events", {"limit": 256}),
        ("sim.step", {"frames": 27}), ("sim.verdict", {}), ("sim.close", {}),
    ]
    (_, _, start, mark, _, turn, final, end, events,
     restored, replay, again, _, verdict, _) = call(steps)
    require(verdict["ok"], "The replayed 64-frame scenario failed")
    require(restored["hash"] == mark["hash"], "Restore diverged at the approach")
    require(replay["hash"] == final["hash"] and events == again,
            "Replaying the hit changed the state hash or event stream")
    first, = start["projectiles"]
    second, = turn["projectiles"]
    src, dst = first["source"], first["target"]
    actors = {u["id"]: u for u in start["entities"]}
    require(actors[src]["type"] == "HTNK" and actors[src]["health"] == 400
            and actors[dst]["type"] == "APOC" and actors[dst]["owner"] == "Pilot",
            "Wrong firing vehicle or defender")
    require(first["id"] == second["id"] and (second["source"], second["target"]) == (dst, src),
            "Expected a reversal of the existing shell")
    require(second["position"][0] > first["position"][0], "Shell did not travel back east")
    for shot in (first, second):
        require((shot["damage"], shot["warhead"], shot["weapon"]) == (90, "AP", "120mm"),
                "The return changed the payload")
    impacts = [e for e in events["events"] if e["kind"] == "TakeDamage"]
    require([(e["subject"], e["other"], e["value"]) for e in impacts] == [(src, dst, 90)],
            "Expected one impact credited to the defender")
    hp = {u["id"]: u["health"] for u in end["entities"]}
    require(not end["projectiles"] and hp[src] == 310 and hp[dst] == 800,
            "Unexpected health or live projectiles after impact")
    return {"projectile": first["id"], "source": src, "defender": dst,
            "hitFrame": impacts[0]["frame"], "replayHash": replay["hash"]}


def controls_proof(call):
    """Use the real HUD message encoding with no trial actions or extra actors."""
    bindings = {w["hotkey"]: w["command"] for w in load(EXAMPLE / "Plugins/Prism/ui.json")
                if w["kind"] == "button" and "hotkey" in w}
    require(bindings == {"Z": "mirror", "X": "overload", "C": "repair"},
            "The three advertised controls must reach the intended commands")

    def press(key, frames):
        order = {"op": "command", "plugin": "lab.aegis", "name": bindings[key]}
        return "sim.step", {"frames": frames, "orders": [order]}

    # Frame numbers refer to the paused simulator before submitting a key.
    # The three declined inputs are intentional, including one while dead.
    keys = [(153, "Z"), (231, "X"), (303, "C"), (317, "Z"), (404, None),
            (475, "Z"), (550, "X"), (623, "C"), (635, "Z"), (785, "Z"),
            (855, "X"), (927, "C"), (937, "Z"), (1090, "Z"), (1170, "X"),
            (1243, "C"), (1253, "Z"), (1446, "Z"), (1511, "X"), (1586, "C"),
            (1608, "Z"), (1700, None)]
    requests = [
        ("sim.open", {"map": "project/range.map", "seed": 20261226, "trace": True}),
        ("sim.step", {"frames": 153}), ("sim.query", {}),
    ]
    for (frame, key), (end, _) in zip(keys, keys[1:]):
        if key:
            requests.append(press(key, end - frame))
        else:
            requests.append(("sim.query", {}))
            requests.append(("sim.step", {"frames": end - frame}))
    requests += [("sim.query", {}), ("sim.events", {"limit": 1024}), ("sim.close", {})]
    replies = call(requests)
    start, first_kill, final = [reply for (method, _), reply in zip(requests, replies)
                                if method == "sim.query"]
    trace = replies[-2]
    pilot, = [u for u in start["entities"] if u["type"] == "APOC" and u["owner"] == "Pilot"]
    ai, = [u for u in start["entities"] if u["type"] == "APOC" and u["owner"] == "Computer1"]
    events = trace["events"]
    require(trace["frame"] == 1700 and not trace["limited"] and not trace["dropped"],
            "Incomplete input trace")
    casts = [e["record"].split()[2] for e in events if e["frame"] <= 404
             and e["subject"] == pilot["id"] and " lab.aegis cast." in e.get("record", "")]
    require(casts == ["cast.Mirror", "cast.Overload", "cast.Recharge", "cast.Mirror"],
            f"Unexpected pilot ability sequence: {casts}")
    hero, = [u for u in first_kill["entities"] if u["id"] == pilot["id"]]
    require(hero["health"] == 609 and hero["alive"], "Incorrect health after the first duel")
    rejected = [(e["frame"], e["record"].split()[2]) for e in events
                if " lab.aegis reject." in e.get("record", "")]
    require(rejected == [(625, "reject.repair.declined"), (787, "reject.mirror.declined"),
                         (1255, "reject.mirror.declined")], "Rejected inputs changed")

    births = [e for e in events if e["kind"] == "Birth"]
    require([e["frame"] for e in births] == [1, 480, 835, 1054, 1445],
            "Incorrect respawn cadence")
    enemy, enemy2, player2, enemy3, player3 = [e["subject"] for e in births]
    player = pilot["id"]
    require(enemy == ai["id"] and len({player, enemy, enemy2, player2, enemy3, player3}) == 6,
            "Respawn needs fresh entity references")
    kills = [(e["frame"], e["subject"], e["other"]) for e in events if e["kind"] == "Killed"]
    require(kills == [(389, enemy, player), (744, player, enemy2), (963, enemy2, player2),
                      (1354, player2, enemy3), (1687, enemy3, player3)], "Duel kills changed")
    finish = [e for e in events if " lab.aegis finish " in e.get("record", "")]
    require(len(finish) == 1 and finish[0]["frame"] == 1688, "Expected one 3-2 finish")
    winner, = [u for u in final["entities"] if u["type"] == "APOC" and u["alive"]]
    require(winner["id"] == player3 and winner["owner"] == "Pilot" and winner["health"] == 611,
            "Unexpected winner or final health")
    def published(snapshot, key):
        players = {h["owner"]: h for h in snapshot["houses"]}
        return [players[p]["view"]["lab.aegis:" + key] for p in ("Pilot", "Computer1")]

    opening, intermediate, scores = [published(q, "score") for q in (start, first_kill, final)]
    require(opening == [0, 0] and intermediate == [1, 0] and scores == [3, 2],
            f"Unexpected mode scores: {opening}, {intermediate}, {scores}")
    require(published(final, "teamScore") == scores and published(final, "enemyScore") == scores[::-1],
            "Published team or opponent scores disagree")
    results = published(final, "result")
    require(results == [1, -1], f"Unexpected house results: {results}")
    return {"score": scores, "result": results, "kills": [k[0] for k in kills], "rejected": len(rejected),
            "remainingHealth": winner["health"]}


def derived_cases(call):
    requests = [("test.generate", {"scenario": file, "action": i})
                for file, indices in CASTS.items() for i in indices]
    checks = []
    for (_, params), result in zip(requests, call(requests)):
        cases = result["cases"]
        require(len(cases) == 4 and {c["actions"][-1]["reason"] for c in cases} == REJECTIONS,
                f"Missing generated boundaries for {params}")
        checks.extend(("sim.test", {"scenario": c}) for c in cases)
    for (_, params), result in zip(checks, call(checks)):
        require(result["ok"], f"Derived test failed: {params['scenario']['title']}")
    return len(checks)


def compare(suite, graphical):
    scenarios = suite["scenarios"]
    require(graphical.get("projectRevision") == suite["revision"] and graphical.get("draft") is False,
            "Expected a non-draft graphics report from this exact project revision")
    require(graphical["ok"] and len(graphical["cases"]) == len(scenarios),
            "Provide a passing graphical --suite report for this sample")
    rendered = {case["name"]: case for case in graphical["cases"]}
    require(rendered.keys() == scenarios.keys(), "Graphical scenario set differs")
    count = 0
    for key, raw in scenarios.items():
        view = rendered[key]
        authored = load(EXAMPLE / "Scenarios" / key)
        require(view["ok"] and view.get("draft") is False and view["preview"]["hud_loaded"],
                f"{key} is a draft, failed, or HUD missing")
        for field in ("map", "plugin", "seed", "frames"):
            require(view[field] == authored[field], f"{key} graphical {field} changed")
        for field in ("seed", "frames"):
            require(raw[field] == authored[field], f"{key} simulation {field} changed")
        shots = view["captures"]
        require([shot["frame"] for shot in shots] == authored["captures"]
                and all(shot["captured"] and shot["width"] > 0 and shot["height"] > 0 for shot in shots),
                f"{key} missing scheduled captures")
        for group in ("actions", "assertions"):
            require(len(raw[group]) == len(view[group]), f"{key} has a different {group} count")
            for x, y in zip(raw[group], view[group]):
                require(x == y, f"{key} {group} #{x['index']}: headless={x} graphical={y}")
                count += 1
    return count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--studio", type=Path, required=True, help="OreoStudio executable")
    parser.add_argument("--data", type=Path, required=True, help="Local game data directory")
    parser.add_argument("--graphics", type=Path, help="Optional earlier graphical suite.json")
    args = parser.parse_args()
    studio, data = args.studio.resolve(strict=True), args.data.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="oreo-aegis-") as tmp:
        project = Path(tmp) / "Mods/AegisLab"
        shutil.copytree(EXAMPLE, project)

        def call(requests):
            return run(studio, data, project, requests)

        interface, suite = call([("system.describe", {}), ("test.suite", {})])
        require(interface["version"] == 1, "Expected Forge protocol version 1")
        scenarios = suite["scenarios"]
        require(suite["ok"] and suite["passed"] == suite["total"] == 10,
                f"Failing or missing scenarios: {[k for k, s in scenarios.items() if not s['ok']]}")
        counts = {k: sum(len(s[k]) for s in scenarios.values()) for k in ("actions", "assertions")}
        require(counts == {"actions": 40, "assertions": 140}, "Unexpected scenario coverage")
        output = {"ok": True, "protocol": interface["version"], "acceptance": suite["acceptance"],
                  "projectRevision": suite["revision"],
                  "passed": suite["passed"], **counts}
        if args.graphics:
            output["matchedGraphics"] = compare(suite, load(args.graphics))
        output["reflection"] = projectile_proof(call, load(project / "Scenarios" / REFLECT))
        output["controls"] = controls_proof(call)
        output["derived"] = derived_cases(call)
        print(json.dumps(output, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
