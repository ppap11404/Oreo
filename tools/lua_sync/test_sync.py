"""Unit tests for stream comparison. Run beside lua_sync.py."""
import copy
import unittest
import json
import tempfile
from pathlib import Path

if __package__:
    from . import hud_probe
    from .lua_sync import compare, compare_rows, difference, launch_order, rejection_report
else:
    import hud_probe
    from lua_sync import compare, compare_rows, difference, launch_order, rejection_report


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
