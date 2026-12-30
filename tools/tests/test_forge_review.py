"""Keep the advisory useful for gameplay, quiet for unrelated rendering fixes."""
import unittest
from unittest.mock import patch

from tools import forge_review


class ForgeReview(unittest.TestCase):
    def test_paired_native_superweapon_effect(self):
        notes = forge_review.review({"src/sim/superweapon/sample.rs": "M",
                                     "src/app/presentation/cloud.rs": "A",
                                     "src/render/cloud.wgsl": "A"})
        self.assertEqual(len(notes), 2)

    def test_new_gameplay_module_without_a_renderer(self):
        self.assertTrue(forge_review.review({"src/sim/superweapon/new_power.rs": "A"}))
        self.assertTrue(forge_review.review({"src/sim/combat/chain.rs": "A"}))

    def test_excludes_general_fixes_tests_and_project_files(self):
        self.assertFalse(forge_review.review({"src/render/depth.rs": "M",
                                             "src/app/presentation/mod.rs": "A",
                                             "src/render/mod.rs": "A",
                                             "src/sim/superweapon/tests/fixture.rs": "A",
                                             "src/sim/superweapon/launch_tests.rs": "A",
                                             "src/sim/combat/old.rs": "D",
                                             "examples/forge/LaunchCue/logic.lua": "A"}))
        self.assertFalse(forge_review.review({"src/sim/superweapon/launch.rs": "M"}))

    @patch("tools.forge_review.git")
    def test_only_local_reviews_include_untracked_files(self, run):
        run.side_effect = ["\n", "base\n", "M\0src/render/a.rs\0", "", "src/sim/combat/b.rs\0"]
        self.assertEqual(forge_review.changes("HEAD", None), {"src/render/a.rs": "M", "src/sim/combat/b.rs": "A"})
        run.side_effect = ["\n", "base\n", "head\n", "A\0src/new file.rs\0"]
        self.assertEqual(forge_review.changes("main", "HEAD"), {"src/new file.rs": "A"})

    @patch("tools.forge_review.git")
    def test_staged_changes_survive_an_unstaged_reversal(self, run):
        run.side_effect = ["\n", "base\n", "", "A\0src/sim/superweapon/pulse.rs\0", ""]
        changes = forge_review.changes("HEAD", None)
        self.assertIn("--cached", run.call_args_list[3].args)
        self.assertEqual(changes, {"src/sim/superweapon/pulse.rs": "A"})
        self.assertTrue(forge_review.review(changes))
