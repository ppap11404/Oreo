"""Real, muted local regression run. Never edit either example in place."""
from __future__ import annotations
import argparse
import json
import shutil
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path
from authoring import compile_draft, encode, signature, snapshot
from control import Lab
from studio import checked, write, materialize


def require(condition, note):
    if not condition:
        raise AssertionError(note)


def rejected(fn, word):
    try:
        fn()
    except (ValueError, RuntimeError) as e:
        require(word in str(e), f"expected {word} in {e}")
        return str(e)[:240]
    raise AssertionError(f"expected a refusal containing {word}")


class Trial:
    def __init__(self, kit, sources, out):
        self.kit = kit
        self.sources = sources
        self.out = out
        self.rows = []
        self.lab = None
        self.test = "init"
        self.launch = 0
        self.seen = set()

    def record(self, what, **values):
        row = {"group": self.test, "item": what, **values}
        self.rows.append(row)
        print("ok", self.test, what, str(values)[:130], flush=True)
        write(self.out / "summary.json", json.dumps(self.rows, ensure_ascii=False, indent=2).encode("utf8"))

    @contextmanager
    def session(self, source="Storywatch"):
        files = snapshot(self.sources / source)[1]
        initial = signature(files)
        with tempfile.TemporaryDirectory(dir=self.kit / "Mods", prefix="TrialStory") as folder:
            project = Path(folder)
            materialize(project, files)
            self.lab = Lab(self.kit, project.name, True)
            self.p = self.lab.player
            try:
                yield project
            finally:
                self.archive()
                self.lab.stop()
                require(not self.p.forced, "game did not close normally")
                require(signature(snapshot(self.sources / source)[1]) == initial, "source mutation")

    def archive(self):
        work = self.p.work
        if not work or work in self.seen:
            return
        self.seen.add(work)
        dst = self.out / f"{self.launch:02d}-{self.test}"
        dst.mkdir(exist_ok=True)
        for f in ["logs/ra2.log", "spawn.ini", "VERA.INI", "rehearse.json", "engine.log"]:
            if (work / f).is_file():
                shutil.copyfile(work / f, dst / Path(f).name)
        status = self.p.poll()
        expect = self.p.running or self.p.proc and self.p.proc.returncode == 0
        self.lab.stop()
        require(expect and not self.p.forced, "unexpected process exit")
        require(status and not status["faults"], status.get("faults") or "no telemetry")
        require(not status["feedback"], status["feedback"])

    def start(self, points=None, **args):
        self.archive()
        self.launch += 1
        self.lab.start({"points": points or [], **args})
        self.ids = self.lab.active.meta["ids"]
        self.wait(lambda v: v["frame"] >= 1)
        spawn = (self.p.work / "spawn.ini").read_text()
        require(self.p.hidden and all(k + "Volume=0" in spawn for k in ["Music", "Score", "Voice", "Sound"]), "must be muted")

    def wait(self, condition, seconds=7):
        s = self.p.until(lambda v: v["faults"] or condition(v), seconds)
        require(not s["faults"], s["faults"])
        return s

    def send(self, op, name=None, value=0):
        return self.lab.command(dict(action="send", op=op, id=name, value=value))

    def field(self, s, key):
        return s["vars"].get("story.lab:" + key, 0)

    def flag(self, s, key):
        return self.field(s, "f" + str(self.ids["flags"].index(key) + 1))

    def node(self, s):
        n = self.field(s, "node")
        return self.ids["nodes"][n - 1] if n else ""

    def dispatch(self, action, **args):
        return self.lab.command(dict(action=action, **args))

    def hot(self):
        with self.session() as root:
            self.start([dict(kind="frame", value=35)])
            p = self.p
            r = self.wait(lambda v: v["paused"])
            require(r["frame"] == 35 and self.node(r) == "polar", r["frame"])
            r = p.ask("step")
            require(r["frame"] == 36 and r["paused"], r["frame"])
            self.record("step", before=35, after=r["frame"])
            self.dispatch("break", points=[dict(kind="node", id="contact")])
            self.send("next")
            r = self.wait(lambda v: v["paused"])
            require(self.node(r) == "contact" and self.flag(r, "relaySeen") == 1, "common scene did not run")
            self.record("node + shared", at=r["frame"], reason=r["breakpoint"])
            self.dispatch("break", points=[])
            previous = self.field(r, "issued")
            self.send("again")
            r = p.ask("pause")
            require(self.node(r) == "contact" and self.field(r, "ticket") == 3 and
                    self.field(r, "issued") == previous, "replay")
            pos = r["frame"]
            key = "Plugins/Radio/game.json"
            old = self.lab.source(key)
            b = json.loads(old["text"])
            b["hud"]["nodes"][1]["text"] = "北门已接通。请回答。"
            res = self.dispatch("save", file=key, base=old["hash"], text=json.dumps(b, ensure_ascii=False))
            r = self.wait(lambda v: "北门已接通" in v["text"].get("story.radio:line1", ""))
            require(r["frame"] == pos and r["rules"] == 0 and r["paused"], "UI moved the simulation")
            self.record("saved dialogue on pause", frame=pos, text=r["text"]["story.radio:line1"], result=res["message"])
            rejected(lambda: self.dispatch("save", file=key, base=old["hash"], text=old["text"]), "外部更改")
            p.ask("capture", arg=1)
            for value in (-2147483647, -1, 0, 2147483647, 101):
                self.send("flag", "saved", value)
                require(self.flag(p.poll(), "saved") == value, f"flag command {value}")
            self.send("jump", "route")
            self.send("choice", value=1)
            require(self.node(p.poll()) == "lightLine", "choice")
            restored = p.ask("restore", arg=1)
            require(restored["paused"] and restored["frame"] == pos and self.flag(restored, "saved") == 0
                    and self.node(restored) == "contact", "checkpoint mismatch")
            self.record("choice + restore", frame=pos, flag=self.flag(restored, "saved"), node=self.node(restored))
            lua = root / "Plugins/Beacon/logic.lua"
            original = lua.read_bytes()
            newer = original.replace(b"elapsed==590", b"elapsed==591")
            write(lua, newer)
            self.lab.observe()
            time.sleep(.5)
            self.lab.observe()
            require(not self.lab.error and p.poll()["rules"] == 1, self.lab.error or "logic not hot")
            self.record("compatible Lua on save", revision=p.last["rules"])
            rejected(lambda: p.ask("restore", arg=1), "规则已变更")
            p.ask("capture", arg=2)
            live = p.work / "Mods/StoryTest/Plugins/Beacon/logic.lua"
            stable = live.read_bytes()
            write(lua, newer.replace(b"    stage(1)", b'    View.set("rewritten",7)\n    stage(1)'))
            replay = rejected(lambda: self.lab.apply(True), "history mismatch")
            require(p.poll()["rules"] == 1 and live.read_bytes() == stable and p.last["frame"] == pos, "unsafe swap")
            self.record("incompatible history kept running", message=replay)
            write(lua, newer)
            self.lab.apply(True)
            mission = root / "Missions/station/mission.lua"
            script = mission.read_bytes()
            write(mission, b"~invalid script (\n" + script)
            message = rejected(lambda: self.lab.apply(True), "Missions/station/mission.lua")
            require(p.running and p.poll()["frame"] == pos and live.read_bytes() == stable, "invalid syntax changed VM")
            self.record("syntax rollback", message=message)
            write(mission, script)
            self.lab.apply(True)
            p.ask("step")
            p.ask("restore", arg=2)
            require(p.poll()["frame"] == pos, "new checkpoint")
            path = root / "Maps/polar.map"
            write(path, path.read_bytes() + b"\n; edited map\n")
            self.lab.apply(True)
            require(self.lab.change == "restart" and p.running, "unsafe map swap")
            self.record("map requires restart", running=p.running)

    def functions(self):
        with self.session() as root:
            # This test creates additional scenes to exercise ordering in recovery paths.
            chapter = root / "Missions/station/chapter.json"
            spec = json.loads(chapter.read_bytes())
            spec["variables"] += ["repeatCalls", "joined", "tail", "leftSignal", "rightSignal", "answer", "seenSignals"]
            spec["commands"] += ["multi", "waitTooLong", "nested", "cleanExit", "both", "fromKit"]
            write(chapter, encode(spec))
            script = root / "Missions/station/mission.lua"
            extra = """
local bus=Plugin.require("story.radio")
Story.scene("both",function()
    Story.parallel(function()
        Story.waitUntil("clear",3)
        Story.set("leftSignal",1)
    end,function()
        Story.waitUntil("clear",3)
        Story.set("rightSignal",1)
    end)
    Story.run("pauseThenCheck")
    Story.branch(function() return Story.get("answer")==4 end,"good","bad")
end)
Story.scene("pauseThenCheck",function()
    Story.frames(10)
    Story.set("answer",4)
end)
Story.scene("good",function() Story.set("answer",11) end)
Story.scene("bad",function() Story.set("answer",22) end)
Story.scene("fromKit",function()
    Story.call(function() bus.signal("clear") end)
end)
Story.scene("countSignal",function()
    Story.call(function() bus.set{var="seenSignals",value=Story.get("seenSignals")+1} end,true)
end)
Story.on("signal","clear","countSignal")
Story.scene("multi",function()
    Story.parallel(function()
        Story.waitUntil("never",1,"waitTooLong")
    end,function()
        Story.frames(65)
    end)
    Story.set("joined",1)
end)
Story.scene("waitTooLong",function()
    Story.call(function() bus.set{var="repeatCalls",value=Story.get("repeatCalls")+1} end,true)
end)
Story.scene("nested",function()
    Story.frames(80)
    Story.spawn("scouts")
    Story.move("scouts","road")
    Story.play("cleanExit")
end)
Story.scene("cleanExit",function()
    Story.frames(100)
    Story.set("tail",3)
end)
"""
            write(script, script.read_bytes() + extra.encode())
            self.start()
            p = self.p
            self.send("cut")
            self.send("run", "approach")
            r = self.wait(lambda v: v["shot"] and v["shot"]["frames"] == 150 and any(i[0] == "gate" for i in v["labels"]))
            self.record("weather + bubble", shot=r["shot"], labels=r["labels"])
            r = self.wait(lambda v: self.flag(v, "parallelDone") == 1)
            self.record("parallel", end=r["frame"])
            self.send("run", "standby")
            self.send("signal", "docked")
            r = self.wait(lambda v: self.flag(v, "scriptResult") == 1)
            self.record("signal and event", count=self.field(r, "events"))
            self.send("run", "resupply")
            r = self.wait(lambda v: self.flag(v, "timeoutTaken") == 1)
            require(r["vars"]["ice.beacon:spawned"] == 1, "expected one scout")
            self.record("reinforcement and timeout", units=1, frame=r["frame"])
            self.send("run", "handoff")
            self.wait(lambda v: any(x[0] == "return" for x in v["layers"]))
            self.send("skip")
            r = self.wait(lambda v: self.flag(v, "scriptResult") == 3 and not any(x[0] == "return" for x in v["layers"]))
            goal = "story.goals:row" + str(self.ids["goals"].index("doctor") + 1)
            require(r["vars"][goal] // 1000000 == 2, "skipped goal did not complete")
            self.record("skip retained goal", doctor=r["vars"][goal])
            for op, code in (("restart", 1), ("fail", 3), ("hide", 0), ("done", 2)):
                self.send(op, "doctor")
                require(p.poll()["vars"][goal] // 1000000 == code, op)
            self.record("goal controls", states=[1, 3, 0, 2])
            self.send("run", "transmission")
            r = self.wait(lambda v: self.node(v) == "station.ping" and v["shot"] and v["shot"]["camera"] == 2)
            require(r["shot"]["weather"] == 2, "missing timeline")
            self.record("chapter timeline", shot=r["shot"])
            self.send("cancel")
            r = self.wait(lambda v: not self.node(v) and v["vars"]["ice.beacon:tasks"] == 0)
            require(self.flag(r, "scriptResult") == 3, "cancel ran the tail")
            self.record("cancelled dialogue", result=3)
            self.send("run", "multi")
            r = self.wait(lambda v: self.flag(v, "joined") == 1)
            require(self.flag(r, "repeatCalls") == 1, "parallel timeout repeated")
            self.record("parallel timeout once", calls=1)
            self.send("run", "nested")
            self.send("skip")
            r = self.wait(lambda v: self.flag(v, "tail") == 3)
            self.record("nested skip", result=3)
            self.send("clip", "intakePan")
            r = self.wait(lambda v: v["shot"] and v["shot"]["frames"] == 104)
            self.record("camera preset", shot=r["shot"])
            self.send("track", "stage")
            self.send("cancelTrack", "stage")
            self.send("mark", "return")
            self.wait(lambda v: any(x[0] == "return" for x in v["layers"]))
            self.send("unmark", "return")
            self.send("event", "docking")
            self.send("bubble", "east")
            self.wait(lambda v: any(x[0] == "east" for x in v["labels"]))
            self.record("orders, marks, event, bubble", orders=self.field(p.poll(), "orders"))
            self.send("run", "both")
            self.send("run", "fromKit")
            r = self.wait(lambda v: self.flag(v, "answer") in (11, 22))
            require(self.flag(r, "answer") == 11 and self.flag(r, "leftSignal") == 1 and self.flag(r, "rightSignal") == 1,
                    "child join, branch or signal broadcast failed")
            self.send("signal", "clear")
            r = self.wait(lambda v: self.flag(v, "seenSignals") >= 2)
            require(self.flag(r, "seenSignals") == 2, "signal forwarded more than once")
            self.record("broadcast, named child, condition", result=11, receipts=2)
            self.dispatch("break", points=[dict(kind="flag", id="saved", value=78)])
            self.send("flag", "saved", 78)
            r = self.wait(lambda v: v["paused"])
            self.record("variable stop", reason=r["breakpoint"], value=self.flag(r, "saved"))

    def presets(self):
        with self.session():
            for name, want in (("driver", "route"), ("beforeGate", "listen"), ("lastPower", "spare"),
                               ("rescuePlan", "promise"), ("holdGate", "return"), ("shortRadio", "station.ping")):
                self.start(entry={"op": "preset", "id": name})
                v = self.wait(lambda s: self.node(s) == want)
                v = self.wait(lambda s: s["frame"] >= 22)
                require(self.node(v) == want, self.node(v))
                self.record(name, node=want, phase=v["vars"].get("ice.beacon:phase"), hp=self.field(v, "hp2"))
            self.dispatch("break", points=[dict(kind="node", id="ignite")])
            self.send("jump", "route")
            self.send("choice", value=1)
            r = self.wait(lambda v: v["paused"])
            require(self.node(r) == "lightLine" and self.flag(r, "route") == 1, "cue and next node must be atomic")
            self.record("transient cue", frame=r["frame"], reason=r["breakpoint"], node="lightLine")
            previous = self.field(r, "ticket")
            self.send("again")
            v = self.p.ask("pause")
            require(self.field(v, "ticket") == previous + 1, "replay ticket")
            self.record("replay once", ticket=self.field(v, "ticket"))
            self.dispatch("break", points=[])
            self.send("jump", "stand")
            self.wait(lambda s: self.node(s) == "return" and s["frame"] > v["frame"] + 16)
            self.record("direct jump without dispatch", running=self.p.running)

    def chapters(self):
        with self.session("PolarBranch"):
            self.lab.command(dict(action="check"))
            for i, stage in enumerate(["west", "east", "relay"], 2):
                self.start(stage=stage, difficulty="eclipse", seed=4444 + i)
                v = self.wait(lambda s: self.flag(s, "chapterNo") == i)
                require(self.lab.active.meta["map"] == stage + ".map", "wrong map")
                self.record(stage, flag=i, frame=v["frame"], difficulty=self.lab.difficulty)
            self.archive()
            self.lab.export()
            self.record("four-stage export", **self.lab.last_build)

    def scripted(self):
        with self.session() as root:
            chapter = root / "Missions/station/chapter.json"
            spec = json.loads(chapter.read_bytes())
            spec.update(mode="script", autoEntry=False, startup="transmission", enemyType="YABRCK")
            write(chapter, encode(spec))
            data = (root / "Maps/polar.map").read_bytes()
            require(b"YACOMD" in data, "station fixture missing")
            write(chapter.with_name("map.map"), data.replace(b"YACOMD", b"YAPOWR"))
            self.start(stage="station", difficulty="story")
            require("YACOMD" not in (self.p.work / "spawnmap.ini").read_text(encoding="latin1"), "station dependency")
            v = self.wait(lambda s: self.node(s) == "station.ping" and s["frame"] > 20)
            require("ice.beacon:phase" not in v["vars"], "old station logic loaded")
            self.record("independent script and map", node=self.node(v), map=self.lab.active.meta["map"])
            self.send("run", "resupply")
            self.wait(lambda s: s["vars"].get("ice.beacon:spawned") == 1)
            self.record("scripted spawn", unit="LTNK")
            self.archive()
            self.lab.export()
            self.record("independent export", **self.lab.last_build)

    def diagnostics(self):
        raw = snapshot(self.sources / "Storywatch")[1]
        corrupt = [
            ("Missions/station/mission.lua", b"Story.shot", b"%Story.shot", "Missions/station/mission.lua"),
            ("Missions/station/mission.lua", b"Story.shot", b"Story.typo", "Missions/station/mission.lua"),
            ("Missions/station/mission.lua", b"intakePan", b"invalidShot", "unknown shot"),
            ("Missions/station/dialogue.json", b'"qi"', b'"badSpeaker"', "dialogue.json"),
            ("Missions/station/timeline.json", b'"snow": 80', b'"snow": 800', "timeline.json"),
        ]
        for path, old, new, why in corrupt:
            require(old in raw[path], f"update diagnostic fixture {path}")

            def invalid():
                draft = compile_draft({**raw, path: raw[path].replace(old, new)}, dev=True)
                return checked(self.kit, draft)
            msg = rejected(invalid, why)
            self.record("rejected invalid input", file=path, error=msg)
        live = compile_draft(raw, dev=True)
        dist = compile_draft(raw)
        for k, data in dist.files.items():
            require(not k.startswith(("Missions/", "Shared/", "Plugins/Rehearsal/")), "editor input in package")
            if k.startswith("Plugins/"):
                for marker in (b"story.lab", b"S.rehearse(", b"inspectRehearsal", b"navigateRehearsal", b"testEvent"):
                    require(marker not in data, f"debug fragment {marker!r} in {k}")
        require("flow.json" not in live.files and "flow.json" in dist.files, "rehearsal isolation")
        a = checked(self.kit, live)
        b = checked(self.kit, dist)
        self.record("no rehearsal artifacts", live=a["initCost"], release=b["initCost"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--kit", type=Path, required=True, help="Prepared muted single-player installation")
    parser.add_argument("--sources", type=Path, required=True, help="Directory containing Storywatch and PolarBranch")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--cases", nargs="+", choices=("diagnostics", "hot", "functions", "presets", "chapters", "scripted"),
                        default=("diagnostics", "hot", "functions", "presets", "chapters", "scripted"))
    args = parser.parse_args()
    args.output.mkdir(exist_ok=False, parents=True)
    run = Trial(args.kit.resolve(), args.sources.resolve(), args.output.resolve())
    for case in args.cases:
        run.test = case
        getattr(run, case)()
    print(f"Passed {len(run.rows)} checks over {run.launch} isolated starts.")


if __name__ == "__main__":
    main()
