"""Regression journey for Storywatch. Run via python -m tools.story_workshop.verify_campaign.

The input is a prepared, isolated single-player installation of this branch.
All runs are hidden and muted. We use fresh, non-menu slots and never write
player progress to the default slot. No image, direct commands or injected
match outcomes are used by the compiled campaign tests.
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
from uuid import uuid4

from tools.forge_examples.workflow import connect, require


def plan(project: Path, case: str, mode: str):
    data = json.loads((project / "Acceptance" / (case + ".json")).read_text(encoding="utf-8"))
    steps = data["inputs"]
    if mode == "loss":
        return 2480, [s for s in steps if s["frame"] < 200]
    if mode == "auto":
        return 3560, [
            dict(frame=190, op="check", widget="speaker", text="祁远", plugin="story.radio"),
            dict(frame=855, op="click", widget="answer2", plugin="story.radio", command="read", arg=42),
            dict(frame=1520, op="click", widget="answer1", plugin="story.radio", command="read", arg=73),
        ]
    if mode == "counter":
        for tick, action in [(264, "pulse"), (508, "pulse"), (657, "repair"),
                             (824, "pulse"), (1111, "pulse"), (1234, "repair")]:
            steps.append(dict(frame=tick, op="click", widget=action, command=action, arg=0))
        steps.sort(key=lambda s: s["frame"])
    previous = next(s["arg"] for s in reversed(steps)
                    if s.get("widget") == "advance" and s.get("command") == "read")
    steps.append(dict(frame=data["frames"], plugin="story.radio", op="click",
                      widget="advance", command="read", arg=previous + 8))
    return data["frames"] + 330, steps


def opening(call, mod: Path, record, reel: bool) -> None:
    """Compare actual tactical framing across sizes, including skipped shots."""
    def observe(name, ticks, source=None):
        case = json.loads((mod / "Acceptance" / ((source or name) + ".json")).read_text(encoding="utf-8"))
        case.update(visual=True, captures=ticks)
        result = record(name, call("acceptance.run", dict(case=case)))
        require(result["ok"], f"Invalid opening input: {name}")
        frames = {}
        for item in result["runs"][0]["captures"]:
            f = Path(item["file"])
            report = json.loads(f.with_name(f.stem + "-visual.json").read_text(encoding="utf-8"))
            g = report["geometry"]
            story = g.get("story", {})
            require(story.get("filter") == "polar-signal.wgsl", f"Missing shot: {name} {item['frame']}")
            x, y, width, height = g["tactical"]
            g["center"] = [g["worldCamera"][i] + v / g["zoom"]
                           for i, v in enumerate((x + width / 2, y + height / 2))]
            if story["movie"]:
                require([width, height] == g["size"], "Film lost full viewport")
                # The final camera move deliberately opens the letterbox.
                if item["frame"] < 820:
                    require(story["bars"] > 0, "Letterbox dropped before the handoff")
            else:
                require(story["bars"] == 0 and width < g["size"][0], "HUD was not restored")
            frames[item["frame"]] = g
        require(sorted(frames) == ticks, f"Missing visual capture: {name}")
        record(name + "-geometry", frames)
        return frames

    complete = observe("opening", [47, 184, 651, 840])
    # The script announces a new page on frame N, which first appears at
    # post-commit frame N+1. The old shot must still cover N, including on
    # the last transition to the interactive decision.
    cuts = {126: 125, 348: 221, 575: 226, 820: 244}
    boundaries = observe("boundaries", list(cuts), "opening")
    for tick, elapsed in cuts.items():
        state = boundaries[tick]["story"]
        require(state["movie"] and state["elapsed"] == elapsed, f"Movie gap at {tick}")
    title = observe("skip", [11, 17, 18, 25])
    trucks = observe("truckskip", [174, 182, 187, 192])
    speaker = complete[184]["story"]
    require(speaker["follow"] and speaker["follow"] == complete[651]["story"]["follow"],
            "Camera should reacquire the same truck")
    require(complete[47]["story"]["ambient"] > 1 and speaker["ambient"] < 0.9,
            "The relay lighting did not change")
    normal = complete[840]
    require(speaker["snow"] > complete[651]["story"]["snow"] > normal["story"]["snow"],
            "The storm did not clear")
    require(not normal["story"]["movie"], "The decision must be interactive")
    for view in [normal, title[17], title[25], trucks[182], trucks[192]]:
        require(not view["story"]["movie"] and abs(view["zoom"] - normal["zoom"]) < 0.001,
                "Zoom or control did not return to the player")
        # The shipped map's North Gate, waypoint 4, projects to (90, 2505).
        require(max(abs(v - ref) for v, ref in zip(view["center"], (90, 2505))) <= 2,
                f"Incorrect North Gate handoff: {view['center']}")
    print("Full opening and both skips hand off to the North Gate", flush=True)
    if reel:
        case = json.loads((mod / "Acceptance/opening.json").read_text(encoding="utf-8"))
        case.update(frames=900, assertions=[dict(frame=899, actor="pilot", metric="alive", value=1)])
        case["inputs"][-1]["frame"] = 898
        result = record("reel", call("acceptance.run", dict(case=case)))
        require(result["ok"], "Reel not captured")
        frames = Path(result["runs"][0]["captures"][0]["file"]).parent / "Frames"
        require(all((frames / f"frame-{tick:04}.png").is_file() for tick in range(1, 901)),
                "Reel missing frames")
        print(f"Captured 900 frames in {frames}", flush=True)


def battlefield(call, mod: Path, record) -> None:
    """Check actual projected geometry, HUD handoff and objective lifecycle."""
    def intersects(a, b):
        x, y, w, h = a
        i, j, u, v = b
        return x < i + u and y < j + v and x + w > i and y + h > j

    layers = {}

    def observe(name, ticks, size=(1280, 720), focus=False):
        case = json.loads((mod / "Acceptance/rescue.json").read_text(encoding="utf-8"))
        end = max(240, max(ticks) + 4)
        case.update(visual=True, captures=ticks, frames=end, resolutions=[list(size)])
        case["inputs"] = [s for s in case["inputs"] if s["frame"] < min(end, 1339)]
        if focus:
            for tick, widget, arg in [(53, "focus2", 3), (137, "focus1", 2)]:
                case["inputs"].append(dict(frame=tick, op="click", plugin="story.goals",
                                           widget=widget, command="focus", arg=arg))
            case["inputs"].sort(key=lambda s: s["frame"])
        case["assertions"] = [a for a in case["assertions"] if a["frame"] < end]
        case["assertions"].append(dict(frame=end - 2, actor="pilot", metric="attribute",
                                       name="choice", value=1))
        result = record(name, call("acceptance.run", dict(case=case)))
        require(result["ok"], f"Scenario failed: {name}")
        samples = {}
        for capture in result["runs"][0]["captures"]:
            file = Path(capture["file"])
            report = json.loads(file.with_name(file.stem + "-visual.json").read_text(encoding="utf-8"))
            hud, geometry = report["hud"], report["geometry"]
            tick = capture["frame"]
            guides = {item["id"]: item for item in hud.get("ground", [])}
            layers.setdefault(name, {})[tick] = dict(guides=guides, camera=geometry["worldCamera"],
                                                     zoom=geometry["zoom"])
            require("fence" not in guides, "An invisible area reached the renderer")
            require(all(v["patches"] > 0 for v in guides.values()), "Empty drawing reported")
            x, y, w, h = geometry["tactical"]
            panels = [e["rect"] for e in hud["hits"]]
            notes = {}
            for n in hud["callouts"]:
                r = n["rect"]
                require(x <= r[0] <= x+w-r[2] and y <= r[1] <= y+h-r[3], f"Clipped {name} {tick}")
                require(not any(intersects(r, p) for p in panels), f"Collision {name} {tick} {n['id']}")
                require(n["kind"] == "marker" or not n["edge"], "Speech should never become an arrow")
                require(n["id"] not in notes, "Duplicate callout")
                panels.append(r)
                notes[n["id"]] = n
            samples[tick] = notes
        require(sorted(samples) == ticks, f"Missing samples: {name}")
        record(name + "-callouts", samples)
        print(name, size, sum(map(len, samples.values())), "visible callouts", flush=True)
        return samples

    # A short skip leaves the convoy outside the small view until it reaches the gate.
    early = observe("handoff", [14, 22, 84, 197], (800, 600))
    require(not early[14] and set(early[22]) == {"gate", "reply"}, "Film or route UI leaked")
    require(early[22]["reply"]["edge"] and "reply" not in early[84], "Inactive reply marker")
    require(early[84]["east"]["object"] == early[22]["gate"]["object"], "Sentry changed")
    require(early[197]["doctor"]["object"] == early[197]["scarf"]["object"] > 0, "Wrong rescue actor")
    require(early[197]["knock"]["waypoint"] == 5, "Missing outpost")
    camera = observe("focus", [48, 73, 125, 152], focus=True)
    require(camera[48]["convoy"]["edge"] and not camera[73]["convoy"]["edge"], "Follow truck")
    require(camera[73]["convoy"]["point"] != camera[125]["convoy"]["point"], "Static tracking")
    require(not camera[152]["hold"]["edge"], "Command centre focus failed")
    wide = observe("convoy-1280", [413, 457, 518, 574], (1280, 720))
    small = observe("convoy-800", [413, 457, 518, 574], (800, 600))
    a, b = wide[413]["dispatch"], wide[457]["dispatch"]
    require(a["object"] == b["object"] > 0 and a["point"] != b["point"], "Speaker not followed")
    require(b["age"] - a["age"] == 44, "Bubble clock did not follow simulation")
    # At 413 the second truck is just outside the 590px tactical view. It must
    # enter with the same words and age, never as a border arrow or a new line.
    require("dispatch" not in small[413], "Offscreen dialogue leaked")
    for key in ("object", "speaker", "text", "age"):
        require(small[457]["dispatch"][key] == b[key], f"Re-entered speech changed {key}")
    for moving in (wide, small):
        require("dispatch" not in moving[518], "Bubble lifetime")
        require(moving[518]["convoy"]["object"] != moving[574]["convoy"]["object"], "Leader switch")
        require(moving[574]["convoy"]["object"] == b["object"], "Wrong escort target")
        require("doctor" not in moving[574] and "back" in moving[574], "Rescue did not complete")
    final = observe("withdraw", [643, 754, 1200, 1350])
    require("close" in final[643] and "convoy" not in final[643], "Convoy still marked")
    require(set(final[754]) == set(final[1200]) == {"hold", "snow"}, "Inactive items left behind")
    require(not final[1350], "Victory did not clear the field")
    if (mod / "Plugins/Tactics/game.json").is_file():
        observe("guides", [84, 211, 356, 620], (1920, 1080))
        record("ground", layers)
        sample = layers["guides"]
        require(set(sample[84]["guides"]) == {"intake", "inbound"}, "Incorrect dispatch guides")
        require(sample[84]["zoom"] == 2 and sample[84]["guides"]["inbound"]["patches"] >= 115,
                "Route cropped at 2x zoom")
        require({"return", "north", "inbound"} <= set(sample[211]["guides"]),
                "Doctor route or defence zone missing")
        require(sample[356]["camera"] != sample[211]["camera"], "No pan back to gate")
        require(set(sample[620]["guides"]) == {"north"}, "Completed paths not released")
        require(not layers["withdraw"][1350]["guides"], "Ground layers leaked into ending")
        require(layers["focus"][48]["camera"] != layers["focus"][73]["camera"],
                "Tactical focus did not change viewport")
    print("Verified dialogue, ground guides, scroll, actor changes, focus, expiry and withdrawal", flush=True)


def chapters(studio, game, assets, mod, output, record, *, large=False):
    """Prove a different entry per chapter, a two-key unlock and first-clear rewards.

    Three playable chapters or a boundary fixture reuse the actual station map.
    Nothing under the user's mod directory, including flow.json, is edited.
    """
    import copy
    import shutil

    replica = output / "Storywatch"
    shutil.copytree(mod, replica)
    flow_file = replica / "flow.json"
    radio_file = replica / "Plugins/Radio/game.json"
    tactic_file = replica / "Plugins/Tactics/game.json"
    flow, radio, tactics = [
        json.loads(f.read_text(encoding="utf-8-sig")) for f in [flow_file, radio_file, tactic_file]
    ]
    start = flow["stages"][0]
    start["reward"] = 30
    flow["id"] = "polar-workshop-qa"
    nodes = radio["hud"]["nodes"]
    card = next(n for n in nodes if n["id"] == "polar")
    titles = {"station": card["title"], "west": "西  站  来  电", "relay": "中  继  恢  复"}
    if large:
        # Force both data sets beyond a single SDK copy. The test enters the
        # last open stage and checks its unique title, not 128 playthroughs.
        flow["id"] = "polar-size-qa"
        first = len(nodes) + 1
        for i in range(first, 512):
            nodes.append(dict(id=f"line{i}", op="line", who="qi", text=f"中继测试 {i}",
                              next=f"line{i + 1}" if i < 511 else "contact",
                              frames=84, bubble="gate", camera=dict(waypoint=2, speed=0)))
        for i in range(2, 128):
            key = f"outpost{i}"
            flow["stages"].append(dict(start, id=key, title=f"哨站 {i}"))
            # Only retain the area and actors that ice.beacon uses by name.
            sheet = tactics["hud"]["sheets"][0]
            tactics["hud"]["sheets"].append(dict(sheet, id=key, marks=sheet["marks"][:3],
                                                  entry=f"line{first + (i - 2) * 3}"))
            tactics["act_" + key] = tactics["act_station"]
            tactics["events_" + key] = []
        titles = {"station": card["title"], "edge": "极  地  终  站"}
    for index, act in enumerate(list(titles)[1:], 1):
        entry = "intro" + act
        nodes.append(dict(copy.deepcopy(card), id=entry, title=titles[act]))
        flow["stages"].append(dict(copy.deepcopy(start), id=act, title=titles[act],
                                   reward=30 + index, requires=[] if large else list(titles)[:index]))
        sheet = copy.deepcopy(tactics["hud"]["sheets"][0])
        sheet.update(id=act, title=titles[act], entry=entry)
        if not large:
            # An extra waypoint unique to each test copy proves that the
            # workshop opened the selected map, not the campaign default.
            map_file = replica / "Maps" / f"{act}.map"
            point = 80 + index
            raw = (replica / "Maps/polar.map").read_bytes()
            assert b"[Waypoints]" in raw
            map_file.write_bytes(raw.replace(b"[Waypoints]", f"[Waypoints]\n{point}=80080".encode(), 1))
            flow["stages"][-1]["map"] = f"project/{act}.map"
            sheet["marks"].append(dict(id="probe", kind="circle", points=[point], radius=1,
                                       color="#FFFFFF", triggerOnly=True))
        tactics["hud"]["sheets"].append(sheet)
        for key in ["act_", "events_"]:
            tactics[key + act] = copy.deepcopy(tactics[key + "station"])
    for f, table in [(flow_file, flow), (radio_file, radio), (tactic_file, tactics)]:
        raw = json.dumps(table, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
        require(len(raw) < 256 * 1024, f"Oversized fixture: {f.name}")
        f.write_bytes(raw + b"\n")
    # The workshop only runs loose projects under this installation's Mods.
    # Retain the fixture for diagnostics, use a fresh sibling to build it.
    from tempfile import TemporaryDirectory
    require(mod.resolve().parent == game.resolve().parent / "Mods", "Unexpected mod root")
    with TemporaryDirectory(dir=mod.parent, prefix="QaChapter") as scratch:
        stage_copy = Path(scratch)
        shutil.copytree(replica, stage_copy, dirs_exist_ok=True)
        with connect(studio, assets, stage_copy, game=game) as call:
            revision = call("project.index")["revision"]
            bundle = record("package", call("pack.build", dict(base=revision)))
            require(bundle["verified"], "Could not build chapter proof")
    slot = dict(slot="qa" + uuid4().hex[:10])
    package = Path(bundle["path"])
    if large:
        require(len(nodes) == 512 and len(tactics["hud"]["sheets"]) == 128, "Invalid stress fixture")
        with connect(studio, assets, package, game=game) as call:
            state = record("initial", call("flow.status", slot))
            require(len(state["stages"]) == 128 and state["stages"][-1]["unlocked"], "Missing open stage")
            state = call("flow.change", dict(slot, version=state["version"], action="select", id="edge"))
            require(state["stage"] == "edge", "Last stage was not selected")
            frames, inputs = plan(replica, "rescue", "win")
            next(i for i in inputs if i.get("widget") == "slateTitle")["text"] = titles["edge"]
            end = record("boundary", call("flow.play", dict(
                slot, version=state["version"], frames=frames, inputs=inputs)))
            require(end["ok"] and end["settled"] and end["inputsPassed"]
                    and end["last"]["outcome"] == "won" and end["credits"] == 31
                    and end["cleared"] == 1, "Last scene or chapter lost")
        print("Verified stage 128 starting at node 512 through victory", flush=True)
        return
    for index, act in enumerate(titles):
        with connect(studio, assets, package, game=game) as call:
            state = record(f"before-{act}", call("flow.status", slot))
            require(state["cleared"] == index, f"Lost progress before {act}")
            require([v["unlocked"] for v in state["stages"]] == [i <= index for i in range(3)],
                    f"Wrong prerequisites at {act}")
            if index:
                require(state["next"] == act and state["canAdvance"], "Wrong next chapter")
            state = call("flow.change", dict(slot, version=state["version"],
                                              action="next" if index else "continue"))
            require(state["stage"] == act, "Chapter selection failed")
            frames, inputs = plan(replica, "rescue", "win")
            title = next(i for i in inputs if i.get("widget") == "slateTitle")
            title["text"] = titles[act]
            state = record(f"play-{act}", call("flow.play", dict(
                slot, version=state["version"], frames=frames, inputs=inputs)))
            require(state["ok"] and state["settled"] and state["inputsPassed"]
                    and state["last"]["outcome"] == "won", f"Entry or victory failed: {act}")
            require(state["credits"] == sum(range(30, 31 + index)), "Wrong campaign credits")
            print("Verified chapter", act, state["credits"], "credits", flush=True)
    with connect(studio, assets, package, game=game) as call:
        state = record("after", call("flow.status", slot))
        require(state["finished"] and state["cleared"] == 3 and not state["canAdvance"],
                "Campaign did not finish after reopening")
        state = call("flow.change", dict(slot, version=state["version"], action="select", id="station"))
        frames, inputs = plan(replica, "rescue", "win")
        again = record("replay", call("flow.play", dict(
            slot, version=state["version"], frames=frames, inputs=inputs)))
        require(again["ok"] and again["settled"] and again["inputsPassed"]
                and again["last"]["outcome"] == "won" and again["cleared"] == 3 and again["credits"] == 93,
                "First-clear reward repeated or replay failed")
        print("Verified final reopen, replay and first-clear rewards", flush=True)


def verify(install: Path, assets: Path, output: Path, mode="campaign", project="Storywatch") -> None:
    studio = install / "OreoStudio.exe"
    game = install / "Oreo.exe"
    mod = install / "Mods" / project
    require(mod.resolve().parent == install.resolve() / "Mods", "Expected an isolated mod directory")
    for name in ("VERA.INI", "RA2MD.ini"):
        cfg = (install / name).read_text(encoding="utf-8-sig").splitlines()
        for field in ("VoiceVolume=0", "SoundVolume=0", "ScoreVolume=0",
                      "MusicVolume=0", "InGameMusic=no"):
            require(field in cfg, f"Please mute {field} in the isolated {name}")
    os.environ["OREO_STUDIO_VOICE_VOLUME"] = "0"
    os.environ.pop("OREO_STUDIO_REEL", None)
    if mode == "reel":
        os.environ["OREO_STUDIO_REEL"] = "1"
    output.mkdir(parents=True, exist_ok=False)

    def record(name, data):
        (output / (name + ".json")).write_text(json.dumps(data, ensure_ascii=False, indent=2),
                                               encoding="utf-8")
        return data

    if mode == "events":
        from tools.story_workshop.verify_events import verify_events
        verify_events(studio, game, assets, mod, record)
        return
    if mode in ("chapters", "scale"):
        chapters(studio, game, assets, mod, output, record, large=mode == "scale")
        return
    with connect(studio, assets, mod, game=game) as call:
        if mode == "field":
            battlefield(call, mod, record)
            return
        if mode in ("opening", "reel"):
            opening(call, mod, record, mode == "reel")
            return
        suite = record("suite", call("acceptance.suite"))
        require(suite["ok"] and suite["passed"] == suite["total"] >= 9, "HUD scenario failed")
        for case in suite["cases"]:
            print(case["file"], sum(r["steps"] for r in case["runs"]), "steps", flush=True)
        revision = call("project.index")["revision"]
        bundle = record("package", call("pack.build", dict(base=revision)))
        check = record("verification", call("pack.verify", dict(id=bundle["id"])))
        require(check["verified"] and check["id"] == bundle["id"], "Invalid package")
        require(bundle["id"] == call("pack.build", dict(base=revision))["id"], "Rebuild differs")
    package = Path(bundle["path"])
    for number, (case, level, attempts) in enumerate((
        ("rescue", "normal", ["win"]), ("rescue", "eclipse", ["loss", "counter"]),
        ("silence", "story", ["auto"]), ("timeout", "normal", ["win"]),
    ), 1):
        slot = dict(slot="qa" + uuid4().hex[:10])
        with connect(studio, assets, package, game=game) as call:
            state = call("flow.status", slot)

            def change(action, **extra):
                return call("flow.change", dict(slot, version=state["version"], action=action, **extra))

            if level != state["difficulty"]:
                state = change("difficulty", id=level)
            state = change("continue")
            require(state["difficulty"] == level, "Difficulty mismatch")
            for seq, attempt in enumerate(attempts):
                if seq:
                    require(state["canRetry"], "Defeat should offer a retry")
                    state = change("retry")
                frames, steps = plan(mod, case, attempt)
                state = record(f"play-{number}-{attempt}", call("flow.play", dict(
                    slot, version=state["version"], frames=frames, inputs=steps)))
                require(state["ok"] and state["settled"] and state["inputsPassed"], "Input failed")
                expected = "lost" if attempt == "loss" else "won"
                require(state["last"]["outcome"] == expected, f"Expected {expected}")
                print(level, case, attempt, expected, state["last"]["frames"], flush=True)
        with connect(studio, assets, package, game=game) as call:
            after = record(f"reopen-{number}", call("flow.status", slot))
            require(after["last"] == state["last"] and after["version"] == state["version"],
                    "Campaign progress did not survive reopening")


def verify_source(install: Path, assets: Path, output: Path, mode: str, source: Path) -> None:
    """Run the same workflow as an author export without writing into the source tree."""
    import sys
    from tempfile import TemporaryDirectory
    sys.path.insert(0, str(Path(__file__).resolve().parent / "live"))
    try:
        from authoring import compile_draft, snapshot
        from control import validate_book
        from studio import checked, materialize
        # Source validation imports the audit and route policy lazily.
        files = snapshot(source)[1]
        validate_book(install, files)
        # validate_book returns a single mission preview. The suite plays
        # the exported multi-mission campaign, including all branch routes.
        draft = compile_draft(files)
        checked(install, draft)
    finally:
        sys.path.pop(0)

    with TemporaryDirectory(dir=install / "Mods", prefix="QaBook") as temporary:
        project = Path(temporary)
        materialize(project, draft.files)
        # Acceptance inputs are intentionally absent from player exports.
        materialize(project, {n: b for n, b in files.items()
                              if n.startswith("Acceptance/") and n.endswith(".json")})
        verify(install, assets, output, mode, project.name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--install", type=Path, required=True, help="Prepared, muted single-player test directory")
    parser.add_argument("--data", type=Path, required=True, help="Original game data")
    parser.add_argument("--output", type=Path, required=True, help="New report directory")
    parser.add_argument("--mode", default="campaign",
                        choices=["campaign", "opening", "reel", "field", "chapters", "scale", "events"],
                        help="Full campaign, opening, 900-frame recording, battlefield overlays, "
                             "chapter progression, 128-stage boundary check or isolated event assertions")
    projects = parser.add_mutually_exclusive_group()
    projects.add_argument("--project", default="Storywatch", help="Isolated assembled project under Mods")
    projects.add_argument("--source", type=Path, help="Assemble the entire editable Storywatch source first")
    opts = parser.parse_args()
    if opts.source:
        verify_source(opts.install.resolve(), opts.data.resolve(), opts.output.resolve(), opts.mode, opts.source.resolve())
    else:
        verify(opts.install.resolve(), opts.data.resolve(), opts.output.resolve(), opts.mode, opts.project)
