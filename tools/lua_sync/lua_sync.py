"""Compare two Oreo OREO_LUA_SYNC_LOG streams or start a local two-player test."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import time
import uuid
from itertools import zip_longest

if __package__:
    from . import compiled_probe, hud_probe, probe_runtime
else:
    import compiled_probe
    import hud_probe
    import probe_runtime

FIELDS = ("started", "disabled", "calls", "rng", "ops", "budget", "globals", "pages")


def rows(path):
    with Path(path).open(encoding="utf-8") as stream:
        header = json.loads(next(stream, ""))
        if header["format"] != 1:
            raise ValueError("unknown trace version")
        identities = header["modules"]
        if not identities:
            raise ValueError(f"{path}: no rules modules")
        for item in identities:
            if item["slot"] not in ("Mod", "Map") or len(item["sha256"]) != 64:
                raise ValueError(f"{path}: invalid module identity")
        yield identities
        last = None
        for line in stream:
            row = json.loads(line)
            frame = row["frame"]
            if last is not None and frame != last + 1:
                raise ValueError(f"{path}: nonconsecutive frames {last} -> {frame}")
            if [m["slot"] for m in row["slots"]] != [m["slot"] for m in identities]:
                raise ValueError(f"{path}: module list changed at {frame}")
            for slot in row["slots"]:
                if not all(k in slot["calls"] for k in (
                    "draws", "random_order", "events", "event_order", "first_events"
                )):
                    raise ValueError(f"{path}: incomplete calls at {frame}")
            last = frame
            yield row


def difference(a, b):
    for left, right in zip(a["slots"], b["slots"], strict=True):
        if left.get("gameplay") != right.get("gameplay"):
            return left["slot"], "gameplay", left.get("gameplay"), right.get("gameplay")
        for field in FIELDS:
            x, y = left[field], right[field]
            if x == y:
                continue
            if field == "pages":
                i, (x, y) = next((i, pair) for i, pair in enumerate(zip_longest(x, y))
                                 if pair[0] != pair[1])
                field = f"memory.page[{i}]"
            elif field == "calls":
                key = next(k for k in ("events", "event_order", "first_events", "draws", "random_order")
                           if x[k] != y[k])
                if key == "event_order" and x["first_events"] != y["first_events"]:
                    i, (x, y) = next((i, pair) for i, pair in enumerate(
                        zip_longest(x["first_events"], y["first_events"])) if pair[0] != pair[1])
                    field = f"event[{i}]"
                else:
                    x, y, field = x[key], y[key], key
            return left["slot"], field, x, y
    for key in ("before", "digests", "checksum"):
        if a[key] != b[key]:
            return ("shared" if key == "digests" else "match", key, a[key], b[key])
    return None


def compare(path_a, path_b):
    left, right = rows(path_a), rows(path_b)
    try:
        return compare_rows(left, right)
    finally:
        left.close()
        right.close()


def compare_rows(left, right):
    a, b = next(left), next(right)
    if a != b:
        return dict(status="different", field="module_identity", left=a, right=b)
    summary = dict(status="equal", frames=0, draws=0, events=0,
                   probe_draws=0, probe_events=0, peak_ops=0, modules=a)
    digest = hashlib.sha256()
    for a, b in zip_longest(left, right):
        if a is None or b is None:
            return dict(summary, status="incomplete", reason="unequal trace lengths")
        frame = a["frame"]
        if frame != b["frame"]:
            return dict(summary, status="incomplete", reason="different frame ranges")
        diff = difference(a, b)
        if diff:
            slot, field, x, y = diff
            return dict(summary, status="different", frame=frame, module=slot, field=field,
                        left=x, right=y, checksum=[a["checksum"], b["checksum"]])
        for slot in a["slots"]:
            if slot["disabled"]:
                return dict(summary, status="stopped", frame=frame, module=slot["slot"])
            details = slot.get("gameplay", {})
            if not isinstance(details, dict) or not all(isinstance(v, int) and v >= 0 for v in details.values()):
                raise ValueError(f"invalid gameplay counters at {frame}")
            suspended = {key: value for key, value in details.items() if key.endswith(":disabled")}
            if suspended:
                return dict(summary, status="stopped", frame=frame, module=slot["slot"],
                            plugins=suspended)
            if slot["slot"] == "Mod" and details:
                summary["gameplay"] = details
            summary["events"] += slot["calls"]["events"]
            summary["draws"] += slot["calls"]["draws"]
            # Embedded map scripts have their own event queue and RNG.
            if slot["slot"] == "Mod":
                summary["probe_draws"] += slot["calls"]["draws"]
                summary["probe_events"] += slot["calls"]["events"]
            summary["peak_ops"] = max(summary["peak_ops"], slot["ops"])
        digest.update(a["checksum"].to_bytes(4, "little"))
        summary.setdefault("first", frame)
        summary["last"] = frame
        summary["frames"] += 1
    if not summary["frames"]:
        raise ValueError("empty frame stream")
    summary["checksum_sha256"] = digest.hexdigest()
    return summary


def prepare_aegis(mod, i, args):
    lab = mod / "Plugins" / "Prism"
    shutil.copytree(args.aegis / "Plugins" / "Prism", lab)
    with (lab / "logic.lua").open("ab") as script:
        script.write(b"\n" + Path(__file__).with_name("aegis_probe.lua").read_bytes())
    if i and args.mismatch:
        path = lab / "game.json"
        data = json.loads(path.read_bytes())
        data["abilities"]["Mirror"]["cost"]["attributes"]["charge"] += 1
        path.write_text(json.dumps(data), encoding="utf8")
    if i and args.ui_difference:
        with (lab / "ui.lua").open("ab") as script:
            script.write(b'\nUI.set("manual","text","Help")\n')


def aegis_report(logs):
    fields = ["returned", "outbound", "flashes", "absorbed", "gun_before", "gun_after",
              "pilot_before", "pilot_after"]
    records = [[list(map(int, row)) for row in re.findall(
        r"AEGIS_SHOT (\d+) (\d+) (\d+) (\d+) (\d+) (\d+) (\d+) (\d+)", log)] for log in logs]
    a, b = records
    ok = (a == b and len(a) == 1 and a[0][:4] == [1, 1, 1, 0]
          and a[0][4] > a[0][5] and a[0][6] == a[0][7] > 0)
    return dict(ok=ok, fields=fields, host=a, guest=b)


def shield_report(logs):
    records = [[list(map(int, row)) for row in re.findall(
        r"SDK_SHIELD_BREAK (\d+) (\d+) (\d+)", log)] for log in logs]
    passed = [log.count("SDK_SHIELD_OK") == 1 for log in logs]
    valid = (all(passed) and len(records) == 2 and records[0] == records[1]
             and len(records[0]) == 1 and records[0][0][1] != records[0][0][2])
    return dict(ok=valid, states_verified=passed, fields=["frame", "victim", "attacker"],
                transitions=records)


def install_shield(mod, scenario):
    """Only change the disposable map and the lab copy, never the supplied project."""
    probe = Path(__file__).with_name("shield_probe.lua").read_bytes()
    with (mod / "Plugins" / "NetworkLab" / "logic.lua").open("ab") as script:
        script.write(b"\n" + probe)
    with scenario.open("ab") as file:
        file.write(b"\n[ShieldTypes]\n0=ProbeShield\n"
                   b"[ProbeShield]\nShield.Capacity=100\nArmor=none\nRespawn=0\nSelfHealing=0\n"
                   b"[AMCV]\nStrength=500\nArmor=none\nShieldType=ProbeShield\nSelfHealing=no\n"
                   b"[SA]\nVerses=" + b",".join([b"100%"] * 11) + b"\n")


def prepare(w, i, ports, args):
    mod = w / "Mods" / "SyncProbe"
    mod.mkdir(parents=True)
    (mod / "mod.ini").write_text("[Mod]\nName=SyncProbe\nVersion=1\n", encoding="ascii")
    shutil.copyfile(Path(__file__).with_name("sync_probe.lua"), mod / "rules.lua")
    if args.aegis:
        prepare_aegis(mod, i, args)
    elif args.gameplay:
        src = Path(__file__).with_name("NetworkLab")
        lab = mod / "Plugins" / "NetworkLab"
        shutil.copytree(src, lab)
        if i and args.mismatch:
            data = lab / "game.json"
            parsed = json.loads(data.read_text(encoding="utf8"))
            parsed["abilities"]["Warmup"]["cost"]["attributes"]["charge"] += 1
            data.write_text(json.dumps(parsed), encoding="utf8")
        if i and args.ui_difference:
            with (lab / "ui.lua").open("a", encoding="utf8") as f:
                f.write('\nUI.set("counter", "text", "GUEST {value}")\n')
            view = lab / "ui.json"
            view.write_text(view.read_text(encoding="utf8").replace('"x":14', '"x":48'), encoding="utf8")
        if args.hud_clicks:
            hud_probe.install(lab, i)
    elif args.mismatch and i:
        with (mod / "rules.lua").open("ab") as f:
            f.write(b"\n-- deliberately different source\n")
    shutil.copyfile(args.map, w / "spawnmap.ini")
    if args.shield:
        install_shield(mod, w / "spawnmap.ini")
    width, height = [(1024, 768), (1280, 720)][i]
    settings = f"""[VERA]
SkipIntro=yes
FullScreen=no
GameResolution={width}x{height}
HighRefreshRateInBattle={['no','yes'][i]}
VSync={['yes','no'][i]}
[Video]
FullScreen=no
ScreenWidth={width}
ScreenHeight={height}
[Intro]
Play=no
[Audio]
SoundVolume=0
VoiceVolume=0
ScoreVolume=0
MusicVolume=0
InGameMusic=no
"""
    for name in ("VERA.INI", "RA2MD.ini"):
        (w / name).write_text(settings, encoding="ascii")
    config = f"""[paths]
ra2_dir = {json.dumps(args.data.resolve().as_posix(), ensure_ascii=False)}
settings_dir = "."
[graphics]
vxl_breakup = {['true','false'][i]}
ts_voxel_lighting = {['false','true'][i]}
"""
    (w / "config.toml").write_text(config, encoding="utf8")
    ini = f"""[Settings]
Name=Player{i}
Side={i}
Color={5-i}
PlayerCount=2
SourceIndex={i}
Seed={args.seed}
GameSpeed=0
Scenario=spawnmap.ini
SpecialHouseIsAlly=No
Credits=10000
AIPlayers=0
Host={['True','False'][i]}
Port={ports[i]}
FrameSendRate=3
[Other1]
Name=Player{1-i}
Side={1-i}
Color={4+i}
SourceIndex={1-i}
Ip=127.0.0.1
Port={ports[1-i]}
[SpawnLocations]
Multi1={i}
Multi2={1-i}
[Intro]
Play=no
[Audio]
SoundVolume=0
VoiceVolume=0
ScoreVolume=0
MusicVolume=0
InGameMusic=no
"""
    (w / "spawn.ini").write_text(ini, encoding="ascii")


RULE_MISMATCH = ("different rules files", "游戏规则文件不同")


def rejection_report(results, exits, started):
    valid = [
        r.get("result") == "failed" and r.get("frames") == 0
        and r.get("mode") == "direct" and r.get("source_index") == index
        and r.get("exit_code") == 1 and code == 1
        and any(msg in (r.get("reason") or "") for msg in RULE_MISMATCH)
        for index, (r, code) in enumerate(zip(results, exits))
    ]
    ok = len(results) == len(exits) == 2 and all(valid) and not started
    return dict(status="rejected" if ok else "unexpected", results=results,
                rejected=valid, exit_codes=exits, trace_started=started)


def launch_order(guest_first, gap_ms):
    if not 0 <= gap_ms <= 5000:
        raise ValueError("--start-gap-ms must be between 0 and 5000")
    return (1, 0) if guest_first else (0, 1)


def duel(args):
    order = launch_order(args.guest_first, args.start_gap_ms)
    timing = {"order": list(order), "start_gap_ms": args.start_gap_ms}
    if args.hud_clicks:
        import ctypes
        ctypes.windll.user32.SetProcessDPIAware()
    if not args.exe.is_file() or not args.data.is_dir() or not args.map.is_file():
        raise ValueError("check --exe, --data and --map")
    if args.frames < 60 or args.timeout < 1:
        raise ValueError("use at least 60 frames and a positive timeout")
    args.out.mkdir(exist_ok=True, parents=True)
    root = args.out.resolve() / ("sync-" + uuid.uuid4().hex[:12])
    root.mkdir()
    print(root, file=sys.stderr, flush=True)
    runtime = args.runtime or probe_runtime.workspace(args.exe.resolve().parent) / "GameTest" / "Oreo"
    with probe_runtime.installations(runtime, args.exe.resolve(), root) as dirs:
        procs, packs = launch(args, order, root, dirs)
    dirs = [root / role.lower() for role in probe_runtime.ROLES]
    report = evaluate(args, timing, dirs, procs, packs)
    if packs:
        report["compiled"] = packs
    (root / "report.json").write_text(json.dumps(report, indent=2), encoding="utf8")
    return report


def launch(args, order, root, dirs):
    packs = None
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as a, \
            socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as b:
        for s in (a,b):
            s.bind(("127.0.0.1", 0))
        ports = [s.getsockname()[1] for s in (a,b)]
        for i, w in enumerate(dirs):
            prepare(w, i, ports, args)
            initial = root / "startup" / w.name
            initial.mkdir(parents=True)
            for name in ("VERA.INI", "RA2MD.ini", "spawn.ini"):
                shutil.copyfile(w / name, initial / name)
        if args.studio:
            packages = [compiled_probe.build(args.studio.resolve(), w, root / "build" / w.name)
                        for w in dirs]
            packs = compiled_probe.compare_packages(packages, args.mismatch, args.ui_difference)
    procs = []
    try:
        for pos, i in enumerate(order):
            if pos and args.start_gap_ms:
                time.sleep(args.start_gap_ms / 1000)
            w = dirs[i]
            env = dict(os.environ, OREO_LUA_SYNC_PROBE="1", OREO_LUA_SYNC_LOG=str(w / "sync.jsonl"),
                       VERA20K_SPAWN_LEAVE_AT_FRAME=str(args.frames),
                       VERA20K_SPAWN_HIDDEN_WINDOW="1", VERA20K_GRAPHICS_API="vulkan",
                       RAYON_NUM_THREADS=str([1,4][i]), RUST_LOG="info")
            for key in ("RA2_DIR", "RA2_QUICKPLAY", "VERA20K_REQUIRE_RETAIL_ASSETS",
                        "OREO_STUDIO_PREVIEW", "OREO_STUDIO_PROBE"):
                env.pop(key, None)
            with (w / "console.log").open("wb") as f:
                procs.append(subprocess.Popen(
                    [str(w / "Oreo.exe"), "--mod", "SyncProbe", "-SPAWN", "-WIN"],
                    cwd=w, env=env, stdout=f, stderr=subprocess.STDOUT,
                    creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0)))
        if args.guest_first:
            procs.reverse()  # All observations and HUD messages use roster order.
        deadline = time.monotonic()+args.timeout
        waiting_for_hud = args.hud_clicks
        while any(p.poll() is None for p in procs):
            if waiting_for_hud:
                logs = [w / "logs" / "ra2.log" for w in dirs]
                if all(log.exists() and "SDK_NETWORK_TIMELINES_OK" in log.read_text(
                        encoding="utf8", errors="replace") for log in logs):
                    hud_probe.send(procs)
                    waiting_for_hud = False
            if time.monotonic() >= deadline:
                raise ValueError(f"match timeout, inspect {root}")
            time.sleep(0.2)
    finally:
        for p in procs:
            if p.poll() is None:
                p.kill()
            p.wait()
        (root / "processes.json").write_text(json.dumps([
            dict(exe=p.args[0], pid=p.pid, exit_code=p.returncode) for p in procs
        ], indent=2), encoding="utf8")
    return procs, packs


def evaluate(args, timing, dirs, procs, packs):
    results = [json.loads((w / "spawn_result.json").read_text(encoding="utf-8-sig")) for w in dirs]
    if args.mismatch:
        # Do not kill one client as soon as its peer rejects the setup.
        # A disconnect, timeout or malformed result is not a rules mismatch.
        report = rejection_report(results, [p.returncode for p in procs],
                                  any((w / "sync.jsonl").exists() for w in dirs))
        report["seed"] = args.seed
        report["startup"] = timing
        return report
    summary = compare(*(w / "sync.jsonl" for w in dirs))
    logs = [(w / "logs" / "ra2.log").read_text(encoding="utf8", errors="replace") for w in dirs]
    if packs and summary["status"] == "equal":
        packs["loaded"] = compiled_probe.loaded(packs["packages"], summary["modules"], logs)
        if not packs["loaded"]:
            summary["status"] = "package-load-failure"
    if args.aegis:
        summary["aegis"] = aegis_report(logs)
        if summary["status"] == "equal" and not summary["aegis"]["ok"]:
            summary["status"] = "reflection-failure"
    elif args.gameplay:
        summary["sdk"] = {
            "ui_difference": args.ui_difference,
            "components_and_casts": ["SDK_ENGINE_KIT_OK" in log for log in logs],
            "timelines_completed": ["SDK_NETWORK_TIMELINES_OK" in log for log in logs],
        }
        if summary["status"] == "equal" and (not all(
            summary["sdk"]["timelines_completed"] + summary["sdk"]["components_and_casts"]
        ) or not summary.get("gameplay", {}).get("sdk.networklab:ai.total", 0)):
            summary["status"] = "incomplete"
        if args.shield:
            summary["shield"] = shield_report(logs)
            if summary["status"] == "equal" and not summary["shield"]["ok"]:
                summary["status"] = "shield-failure"
        if args.hud_clicks:
            summary["inputs"] = hud_probe.summarize(logs)
            if summary["status"] == "equal" and not summary["inputs"]["ok"]:
                summary["status"] = "input-failure"
    summary["results"] = results
    summary["seed"] = args.seed
    summary["startup"] = timing
    if summary["status"] == "equal" and (
        any(p.returncode for p in procs)
        or any(r["exit_code"] != 0 or r["mode"]!="direct" or r["source_index"]!=i
               or r["frames"] < args.frames or r["frames"] != summary["last"]
               for i, r in enumerate(results))
        or summary["first"] != 0 or summary["probe_draws"] != 12 * summary["frames"]
        or summary["probe_events"] == 0
    ):
        summary["status"] = "incomplete"
    return summary


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cmd = cli.add_subparsers(dest="cmd", required=True)
    diff = cmd.add_parser("compare")
    diff.add_argument("left", type=Path)
    diff.add_argument("right", type=Path)
    run = cmd.add_parser("stress")
    for key in ("exe","data","map","out"):
        run.add_argument("--"+key, type=Path, required=True)
    run.add_argument("--runtime", type=Path, help="Persistent Host and Guest parent directory")
    run.add_argument("--studio", type=Path, help="Build and run compiled SDK probes with OreoStudio")
    run.add_argument("--aegis", type=Path, help="Exercise AegisLab's reflection with two human houses")
    run.add_argument("--frames", type=int, default=1200)
    run.add_argument("--timeout", type=int, default=240)
    run.add_argument("--seed", type=int, default=77)
    run.add_argument("--mismatch", action="store_true")
    run.add_argument("--guest-first", action="store_true", help="Start the guest before the host")
    run.add_argument("--start-gap-ms", type=int, default=0, help="Delay second launch by 0..5000 ms")
    run.add_argument("--shield", action="store_true", help="Verify shield damage and the one queued break on SyncCheck.map")
    run.add_argument("--gameplay", action="store_true", help="Run the SDK network lab alongside rules.lua")
    run.add_argument("--ui-difference", action="store_true", help="Give the guest a different local HUD")
    run.add_argument("--hud-clicks", action="store_true", help="Windows: click both test HUDs and check all six commands")
    args = cli.parse_args()
    if args.cmd == "stress" and args.shield:
        if args.aegis or args.mismatch or args.hud_clicks or not args.map.is_file() or (
            args.map.read_bytes() != Path(__file__).with_name("SyncCheck.map").read_bytes()
        ):
            cli.error("--shield requires SyncCheck.map and excludes --aegis, --mismatch and --hud-clicks")
        args.gameplay = True
    if args.cmd == "stress" and args.aegis:
        if args.hud_clicks or not (args.aegis / "Plugins" / "Prism" / "plugin.toml").is_file():
            cli.error("--aegis requires the AegisLab example and is incompatible with --hud-clicks")
        args.gameplay = True
    if args.cmd == "stress" and args.studio:
        if not args.studio.is_file():
            cli.error("--studio requires an OreoStudio executable")
        args.gameplay = True
    if args.cmd == "stress" and args.hud_clicks:
        if sys.platform != "win32" or args.mismatch or args.frames < 360:
            cli.error("--hud-clicks requires Windows, at least 360 frames and no --mismatch")
        args.gameplay = args.ui_difference = True
    if args.cmd == "stress" and args.ui_difference and (not args.gameplay or args.mismatch):
        cli.error("--ui-difference requires --gameplay without --mismatch")
    try:
        result = compare(args.left, args.right) if args.cmd == "compare" else duel(args)
    except (OSError, ValueError, TypeError, KeyError, IndexError, subprocess.TimeoutExpired) as error:
        print(f"Invalid or incomplete run: {error}", file=sys.stderr)
        return 2
    print(json.dumps(result, indent=2))
    return 0 if result["status"] in ("equal", "rejected") else 1


if __name__=="__main__":
    sys.exit(main())
