"""Unit tests for stream comparison. Run beside lua_sync.py."""
import copy
import unittest
import json
import tempfile
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

if __package__:
    from . import compiled_probe, hud_probe, local_suite, probe_runtime
    from .lua_sync import aegis_report, compare, compare_rows, difference, launch_order, prepare, rejection_report, shield_report
else:
    import compiled_probe
    import hud_probe
    import local_suite
    import probe_runtime
    from lua_sync import aegis_report, compare, compare_rows, difference, launch_order, prepare, rejection_report, shield_report


class Installations(unittest.TestCase):
    def test_reuse_keeps_executables_and_separates_traces_even_after_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            source, runtime = root / "engine", root / "fixed"
            source.write_bytes(b"one")
            options = SimpleNamespace(aegis=None, shield=False, gameplay=False, mismatch=False, seed=1215,
                                      data=root, map=Path(__file__).with_name("SyncCheck.map"))
            for name in ("first", "second"):
                archive = root / name
                archive.mkdir()
                with self.assertRaisesRegex(ValueError, "simulated failure"):
                    with probe_runtime.installations(runtime, source, archive) as dirs:
                        self.assertEqual(dirs, [runtime / "Host", runtime / "Guest"])
                        for i, work in enumerate(dirs):
                            self.assertFalse((work / "sync.jsonl").exists())
                            self.assertEqual((work / "Oreo.exe").read_bytes(), source.read_bytes())
                            prepare(work, i, [10001, 10002], options)
                            for ini in ("spawn.ini", "RA2MD.ini", "VERA.INI"):
                                settings = (work / ini).read_text().splitlines()
                                for volume in ("Sound", "Voice", "Score", "Music"):
                                    self.assertIn(volume + "Volume=0", settings)
                            self.assertIn("Ip=127.0.0.1", (work / "spawn.ini").read_text())
                            (work / "sync.jsonl").write_text(name)
                        raise ValueError("simulated failure")
                source.write_bytes(b"two")
            for name in ("first", "second"):
                for role in ("host", "guest"):
                    self.assertEqual((root / name / role / "sync.jsonl").read_text(), name)

    def test_foreign_or_unfinished_directory_prevents_both_updates(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            source, runtime = root / "engine", root / "fixed"
            source.write_bytes(b"new")
            (runtime / "Guest").mkdir(parents=True)
            foreign = runtime / "Guest" / "Oreo.exe"
            foreign.write_bytes(b"old")
            with self.assertRaisesRegex(ValueError, "unowned"):
                with probe_runtime.installations(runtime, source, root):
                    self.fail("should not reach launch")
            self.assertEqual(foreign.read_bytes(), b"old")
            self.assertFalse((runtime / "Host" / "Oreo.exe").exists())

    def test_concurrent_runner_cannot_update_a_live_pair(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            source, runtime = root / "engine", root / "fixed"
            source.write_bytes(b"original")
            for name in ("current", "other"):
                (root / name).mkdir()
            with probe_runtime.installations(runtime, source, root / "current") as dirs:
                source.write_bytes(b"replacement")
                with self.assertRaises(OSError):
                    with probe_runtime.installations(runtime, source, root / "other"):
                        self.fail("concurrent setup was allowed")
                for work in dirs:
                    self.assertEqual((work / "Oreo.exe").read_bytes(), b"original")

    def test_compiled_ui_and_rules_changes_are_disjoint(self):
        host = dict(rules="a", matchInputs="b", presentation="c", loadOrder=["plugin"],
                    files={"Gameplay.ogc": 1, "Interface.ogc": 2})
        ui = dict(host, presentation="d", files={"Gameplay.ogc": 1, "Interface.ogc": 3})
        rules = dict(host, rules="e", matchInputs="f", files={"Gameplay.ogc": 4, "Interface.ogc": 2})
        compare = compiled_probe.compare_packages
        self.assertTrue(compare([host, ui], False, True)["same_match_inputs"])
        self.assertFalse(compare([host, rules], True, False)["same_match_inputs"])
        for guest in (host, rules, dict(ui, rules="other"), dict(ui, matchInputs="other")):
            with self.assertRaises(ValueError):
                compare([host, guest], False, True)

    def test_compiled_probe_must_load_the_built_rules_and_hud(self):
        packages = [{"rules": "first"}, {"rules": "first"}]
        modules = [{"slot": "Mod", "sha256": "first"}, {"slot": "Map", "sha256": "second"}]
        log = "Oreo compiled gameplay loaded\nGameplay HUD installed"
        self.assertTrue(compiled_probe.loaded(packages, modules, [log, log]))
        for missing in ("", "Oreo compiled gameplay loaded", "Gameplay HUD installed"):
            self.assertFalse(compiled_probe.loaded(packages, modules, [log, missing]))
        packages[1]["rules"] = "second"
        self.assertFalse(compiled_probe.loaded(packages, modules, [log, log]))

    def test_compiled_suite_keeps_one_runtime_and_archives_six_cases(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "Oreo.exe").write_bytes(b"test")
            studio = root / "OreoStudio.exe"
            studio.write_bytes(b"test")
            runtime, out = root / "fixed", root / "reports"

            def mock_case(cmd, **_):
                self.assertEqual(Path(cmd[cmd.index("--runtime") + 1]), runtime)
                self.assertEqual(Path(cmd[cmd.index("--studio") + 1]), studio)
                case = Path(cmd[cmd.index("--out") + 1]) / "sync-test"
                case.mkdir(parents=True)
                status = "rejected" if "--mismatch" in cmd else "equal"
                (case / "report.json").write_text(json.dumps({"status": status}))
                return SimpleNamespace(returncode=0)

            with patch.object(local_suite.subprocess, "run", mock_case), patch("builtins.print"):
                self.assertEqual(local_suite.run(root, root, out, runtime, studio, root), 0)
            report, = out.glob("Network-*/report.json")
            cases = json.loads(report.read_bytes())["cases"]
            self.assertEqual(set(cases), {"sdk", "ui", "host-first", "guest-first",
                                          "aegis-ui", "aegis-rules"})
            self.assertTrue(all((report.parent / case["report"]).is_file() for case in cases.values()))

    def test_reflection_requires_confirmed_reversal_and_shooter_damage(self):
        good = "AEGIS_SHOT 1 1 1 0 400 310 800 800"
        self.assertTrue(aegis_report([good, good])["ok"])
        for bad in ("", good + "\n" + good, good.replace("1 1 1", "1 0 1"),
                    good.replace("310", "400"), good.replace("800 800", "800 780")):
            self.assertFalse(aegis_report([bad, bad])["ok"])
        self.assertFalse(aegis_report([good, good.replace("310", "311")])["ok"])


def row():
    return {
        "frame": 7, "before": 19, "checksum": 8, "digests": [10],
        "slots": [{
            "slot": "Mod", "started": True, "disabled": False,
            "globals": 1, "pages": [11, 22], "rng": [0, 1, 2, 77], "ops": 555, "budget": 999,
            "calls": {"events": 2, "event_order": 177, "first_events": [[1], [2]],
                      "draws": 12, "random_order": 12},
        }],
    }


class Comparison(unittest.TestCase):
    def test_both_peers_must_finish_the_same_break_once(self):
        line = "SDK_SHIELD_BREAK 12 24 36\nSDK_SHIELD_OK\n"
        self.assertTrue(shield_report([line, line])["ok"])
        for other in ["", "SDK_SHIELD_OK", line * 2, line.replace("36", "37"),
                      line.replace("12", "13"), line.replace("OK", "ERROR")]:
            self.assertFalse(shield_report([line, other])["ok"])
        self.assertFalse(shield_report([line * 2, line * 2])["ok"])
        self.assertFalse(shield_report(["", ""])["ok"])

    def test_launch_order_is_bounded(self):
        self.assertEqual(launch_order(False, 0), (0, 1))
        self.assertEqual(launch_order(True, 5000), (1, 0))
        for gap in (-1, 5001):
            with self.assertRaises(ValueError):
                launch_order(True, gap)

    def test_mismatch_needs_both_peers_to_diagnose_the_same_problem(self):
        good = [dict(result="failed", frames=0, mode="direct", source_index=i,
                     reason=why, exit_code=1) for i, why in
                enumerate(["different rules files", "玩家们的游戏规则文件不同。"])]

        def status(peers, codes=(1, 1), started=False):
            return rejection_report(peers, list(codes), started)["status"]

        self.assertEqual(status(good), "rejected")
        self.assertEqual(status(good[:1]), "unexpected")
        self.assertEqual(status(good, started=True), "unexpected")
        self.assertEqual(status(good, (0, 1)), "unexpected")
        for key, bad in [("reason", "timeout"), ("source_index", 1), ("frames", 3),
                         ("exit_code", 0), ("mode", "single"), ("result", "quit")]:
            wrong = copy.deepcopy(good)
            wrong[0][key] = bad
            self.assertEqual(status(wrong), "unexpected", key)

    def test_hud_centers_use_the_actual_battlefield(self):
        self.assertEqual(hud_probe.center(0, 1024, 768), (91, 134))
        self.assertEqual(hud_probe.center(1, 1280, 720), (403, 163))

    def test_hud_equal_traces_still_require_both_senders_and_exact_costs(self):
        left = [f"HUD_OK 9 11 {70+i*12} {i+1} 15 13" for i in range(3)]
        right = [f"HUD_OK 7 22 {76+i*12} {i+1} 12 10" for i in range(3)]
        good = "\n".join(v for pair in zip(left, right) for v in pair)
        self.assertTrue(hud_probe.summarize([good, good])["ok"])
        for bad in ("", "\n".join(left), good.replace("7 22", "9 22"),
                    good.replace("15 13", "15 11"), good.replace("82 2", "71 2"),
                    good.replace("2 12 10", "1 12 10"), good + "\n" + left[0]):
            self.assertFalse(hud_probe.summarize([bad, bad])["ok"])
        self.assertFalse(hud_probe.summarize([good, good.replace("76 1", "77 1")])["ok"])

    def test_embedded_map_does_not_inflate_probe_counts(self):
        frame = row()
        extra = copy.deepcopy(frame["slots"][0])
        extra["slot"] = "Map"
        extra["calls"].update(draws=5, events=3)
        frame["slots"].append(extra)
        report = compare_rows(iter([[], frame]), iter([[], frame]))
        self.assertEqual((report["draws"], report["events"]), (17, 5))
        self.assertEqual((report["probe_draws"], report["probe_events"]), (12, 2))

    def test_event_order_and_rng(self):
        a = row()
        b = copy.deepcopy(a)
        b["slots"][0]["calls"]["first_events"].reverse()
        b["slots"][0]["calls"]["event_order"] += 1
        self.assertEqual(difference(a, b)[:2], ("Mod", "event[0]"))
        b = copy.deepcopy(a)
        b["slots"][0]["rng"][3] += 1
        self.assertEqual(difference(a, b)[:2], ("Mod", "rng"))

    def test_first_frame_even_if_rolling_checksum_agrees(self):
        header = [{"slot": "Mod", "sha256": "a"}]
        a, b = row(), row()
        b["slots"][0]["pages"][1] += 1
        prev = dict(row(), frame=6)
        report = compare_rows(iter([header, prev, a]), iter([header, prev, b]))
        self.assertEqual(report["field"], "memory.page[1]")
        self.assertEqual(report["frame"], 7)
        self.assertEqual(report["frames"], 1)

    def test_matching_failure_is_not_success(self):
        a = row()
        a["slots"][0]["disabled"] = True
        self.assertEqual(compare_rows(iter([[], a]), iter([[], a]))["status"], "stopped")
        self.assertEqual(compare_rows(iter([[], row()]), iter([[]]))["status"], "incomplete")

    def test_stopped_gameplay_plugin_and_mismatched_scheduler_are_failures(self):
        a = row()
        a["slots"][0]["gameplay"] = {"test:disabled": 2}
        report = compare_rows(iter([[], a]), iter([[], a]))
        self.assertEqual((report["status"], report["plugins"]), ("stopped", {"test:disabled": 2}))
        a["slots"][0]["gameplay"] = {"test:ai.total": 10}
        b = copy.deepcopy(a)
        b["slots"][0]["gameplay"]["test:ai.total"] += 1
        self.assertEqual(difference(a, b)[:2], ("Mod", "gameplay"))
        report = compare_rows(iter([[], a]), iter([[], a]))
        self.assertEqual(report["gameplay"]["test:ai.total"], 10)

    def test_missing_frame_invalid_even_when_both_sides_match(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "sync.jsonl"
            header = {"format": 1, "modules": [{"slot": "Mod", "sha256": "a" * 64}]}
            path.write_text("\n".join(map(json.dumps, [header, row(), dict(row(), frame=9)])))
            with self.assertRaisesRegex(ValueError, "nonconsecutive"):
                compare(path, path)

    def test_module_and_shared_state(self):
        report = compare_rows(iter([["one"]]), iter([["two"]]))
        self.assertEqual(report["field"], "module_identity")
        a = row()
        b = copy.deepcopy(a)
        b["slots"][0]["calls"]["draws"] += 1
        self.assertEqual(difference(a,b)[:2], ("Mod","draws"))

    def test_other_simulation_state(self):
        self.assertEqual(difference(row(), dict(row(), before=1))[:2], ("match", "before"))
        self.assertEqual(difference(row(), dict(row(), digests=[55]))[:2], ("shared", "digests"))


if __name__ == "__main__":
    unittest.main()
