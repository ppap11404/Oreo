"""Exercise concurrent local Forge jobs, candidate isolation, merge and restart.

Use --graphics to run the additional muted graphics queue/cancellation check.
All test data belongs to a fresh directory. A daily service is never contacted.
"""
from __future__ import annotations

import argparse
import contextlib
import json
from pathlib import Path
import tempfile
import time
from .workflow import ROOT, connect, hashes, plan, prepare, require

MAP = "sample/breakwater.map"
DONE = {"passed", "failed", "cancelled", "interrupted"}


def step(method, **params):
    return dict(method=method, params=params)


def wait(call, job, until=None, timeout=240):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        status = call("job.status", dict(id=job))
        if until and until(status):
            return status
        if status["state"] in DONE:
            require(not until, f"Job stopped early: {status}")
            return status
        time.sleep(0.08)
    raise TimeoutError(f"Worker did not respond: {job}")


def example(studio, data, root, game=None):
    studio, project = prepare(studio, data, root, ROOT / "examples/gameplay/AegisLab", game)
    original = hashes(project)
    with connect(studio, data, project) as call:
        base = call("project.index")["revision"]
        change = dict(op="set", target="lab.aegis/abilities/Mirror",
                      path="/cost/attributes/charge", expected=25, value=28)
        other = dict(op="set", target="lab.aegis/@layout/mirror", path="/w", expected=126, value=128)
        balance = plan(call, base, [change])
        layout = plan(call, base, [other])
        conflict = plan(call, base, [dict(change, value=27)])
        mixed = call("project.combine", dict(plans=[balance, layout], base=base))
        require(mixed["ok"] and not mixed["saved"] and not mixed["verified"] and
                len(mixed["edits"]) == 2, "Independent changes were not combined")
        blocked = call("project.combine", dict(plans=[balance, conflict], base=base))
        require(not blocked["ok"] and blocked["conflicts"], "Conflicting cost edits were combined")
        a = call("session.open", dict(balance, label="economy"))["id"]
        b = call("session.open", dict(layout, label="screen"))["id"]
        player = call("session.open", dict(base=base, playerOnly=True))["id"]
        require(len({a, b, player}) == 3, "Duplicate session ID")

        def ask(sid, serial, method, **params):
            reply = call("session.call", dict(id=sid, serial=serial, method=method, params=params))
            require(reply["serial"] == serial + 1, "No sequence receipt")
            if sid == player:
                require("revision" not in reply and "revision" not in reply["result"],
                        "Player envelope exposes privileged project digest")
            return reply["result"]

        call("session.call", dict(id=player, method="sim.query"), reject=True)
        call("session.save", dict(id=player), reject=True)
        call("session.call", dict(id=a, method="project.apply"), reject=True)
        call("session.call", dict(id=a, method="system.shutdown"), reject=True)
        replay = dict(record=dict(setup=dict(draft={})))
        call("session.call", dict(id=a, method="sim.replay", params=replay), reject=True)
        call("session.call", dict(id=player, method="player.open",
                                   params=dict(map=MAP, draft={})), reject=True)
        call("job.submit", dict(base=base, steps=[step("sim.replay", **replay)]), reject=True)
        ask(a, 0, "sim.open", map=MAP, seed=13)
        ask(b, 0, "sim.open", map=MAP, seed=17)
        left = ask(a, 1, "sim.step", frames=16)
        call("session.call", dict(id=a, serial=1, method="sim.step"), reject=True)
        right = ask(b, 1, "sim.step", frames=42)
        require(ask(a, 2, "sim.status")["hash"] == left["hash"], "Cross-session contamination")
        require(left["frame"] == 16 and right["frame"] == 42 and
                left["revision"] != right["revision"], "Wrong simulation snapshots")
        checkpoint = call("session.save", dict(id=a, serial=3))["checkpoint"]
        # Dispatch failures consume the serial. Preflight refusals above do not.
        call("session.call", dict(id=b, serial=2, method="sim.step",
                                   params=dict(frames=-1)), reject=True)
        call("session.call", dict(id=b, serial=2, method="sim.status"), reject=True)
        require(ask(b, 3, "sim.status")["frame"] == 42, "Unexpected progress after invalid step")
        call("session.close", dict(id=b))
        require(len(call("session.list")["sessions"]) == 2, "Wrong room closed")
        print("PASS 2 isolated candidates, conflict detection, player scope, stale serial", flush=True)
        for method in ["project.apply", "job.submit", "flow.change", "system.shutdown"]:
            call("job.submit", dict(base=base, steps=[step(method)]), reject=True)
        spec = dict(balance, key="worker-a", label="candidate simulation",
                    steps=[step("sim.open", map=MAP, seed=13), step("sim.step", frames=16)])
        job = call("job.submit", spec)
        same = call("job.submit", spec)
        require(job["id"] == same["id"] and same["reused"], "Duplicate job was started")
        call("job.submit", dict(spec, label="changed"), reject=True)
        call("job.submit", dict(base=base, steps=[step("test.suite", draft={})]), reject=True)
        build = call("job.submit", dict(layout, key="worker-b", label="candidate package",
                     steps=[step("pack.build"), step("pack.verify", id="$build")]))
        # Hang up without waiting for either worker.
    with connect(studio, data, project) as call:
        require(not call("session.list")["sessions"], "Undeclared live sessions survived")
        restored = call("session.resume", dict(checkpoint=checkpoint))
        old = call("session.call", dict(id=restored["id"], method="sim.status"))["result"]
        require(old["hash"] == left["hash"], "Recovery did not verify prior match")
        for recipe in (job, build):
            record = wait(call, recipe["id"])
            require(record["state"] == "passed", f"Lost job on disconnect: {record}")
            require(len(record["results"]) == 2 and record["current"], "Missing step receipts")
        outcome = call("job.result", dict(id=job["id"], step=1))
        require(outcome["result"]["hash"] == old["hash"], "Saved job diverged from paused room")
        product = call("job.result", dict(id=build["id"], step=1))["result"]
        require(product["verified"], "Compiled result not verified")
        print("PASS disconnect, recovered checkpoint and immutable job results", flush=True)
        long_job = call("job.submit", dict(base=base, steps=[
            step("sim.open", map=MAP, seed=17), step("sim.step", frames=10000)]))
        wait(call, long_job["id"], lambda r: r.get("method") == "sim.step")
        call("job.cancel", dict(id=long_job["id"]))
        stopped = wait(call, long_job["id"])
        require(stopped["state"] == "cancelled", "Long simulation could not be cancelled")
        prior = call("job.result", dict(id=long_job["id"], step=0))
        require(prior["ok"], "Cancel erased the previous step")
        bad = call("job.submit", dict(base=base, steps=[step("sim.step", frames=1)]))
        require(wait(call, bad["id"])["state"] == "failed", "Bad method order passed")
        retried = call("job.retry", dict(id=bad["id"], key="retry"))
        require(retried["attemptOf"] == bad["id"] and
                wait(call, retried["id"])["state"] == "failed", "Retry changed the inputs")
        note = call("handoff.add", dict(base=base, goal="复测 HUD", decision="保持反射消耗",
                    blocked="未打开地图", next="先执行 sim.open", job=bad["id"], author="QA"))
        require(call("handoff.list")["notes"][0]["id"] == note["id"], "Lost development history")
        print("PASS active cancel, retry, cross-step evidence and handoff", flush=True)
        rendered = False
        if game:
            first = call("job.submit", dict(base=base, steps=[step("acceptance.suite")]))
            wait(call, first["id"], lambda x: x.get("method") == "acceptance.suite")
            second = call("job.submit", dict(base=base, steps=[step("acceptance.run", case="mirror-key.json")]))
            wait(call, second["id"], lambda x: x["state"] == "waiting")
            time.sleep(0.5)
            require(call("job.status", dict(id=second["id"]))["state"] == "waiting",
                    "Graphics workers did not queue")
            call("job.cancel", dict(id=first["id"]))
            require(wait(call, first["id"])["state"] == "cancelled", "Graphics not cancelled")
            final = wait(call, second["id"])
            require(final["state"] == "passed", f"Queued inputs did not complete: {final}")
            rendered = True
            print("PASS graphics queue and cancellation without stopping other workers", flush=True)
        require(not call("job.list")["active"], "Worker left running")
    require(hashes(project) == original, "A worker changed the project")
    return dict(ok=True, base=base, checkpoint=checkpoint, state=old["hash"], pack=product["id"],
                conflict=blocked["conflicts"], graphics=rendered, saved=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for opt in ("studio", "data"):
        parser.add_argument("--" + opt, type=Path, required=True)
    parser.add_argument("--game", type=Path)
    parser.add_argument("--graphics", action="store_true")
    parser.add_argument("--artifacts", type=Path)
    args = parser.parse_args()
    studio = args.studio.resolve()
    game = (args.game or studio.with_name("Oreo.exe")).resolve() if args.graphics else None
    with contextlib.ExitStack() as stack:
        if args.artifacts:
            root = args.artifacts.resolve()
            root.mkdir(parents=True)
        else:
            root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="OreoParallel-")))
        result = example(studio, args.data.resolve(), root, game)
        report = json.dumps(result, ensure_ascii=False, indent=2)
        (root / "summary.json").write_text(report + "\n", encoding="utf8")
        print(report)


if __name__ == "__main__":
    main()
