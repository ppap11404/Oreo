"""Read-only Forge discovery should work even without game data or a Studio install."""

import argparse
from contextlib import redirect_stdout
from io import StringIO
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from tools import forge_first as forge


class ForgeDiscovery(unittest.TestCase):
    def setUp(self):
        home = tempfile.TemporaryDirectory()
        self.addCleanup(home.cleanup)
        self.root = Path(home.name).resolve()
        self.project = self.root / "My Mod"
        self.project.mkdir()
        (self.project / "mod.ini").write_text("[Mod]\nName=MyMod\n", encoding="utf-8")
        self.exe = self.root / "OreoStudio.exe"
        self.exe.touch()
        self.args = argparse.Namespace(studio=self.exe, project=self.project, sdk_dir=None)
        self.methods = {name: {"access": "read"} for name in forge.DISCOVERY}
        self.sdk = {"events": {"OnSuperWeapon": {"phase": "after"}}, "signatures": {"Example.fn": ["size"]},
                    "project": {"private": "do not print me"}}

    def add_plugin(self):
        folder = self.project / "Plugins/Test"
        folder.mkdir(parents=True)
        (folder / "plugin.toml").touch()

    def add_snapshot(self):
        docs = self.root / "Forge/docs"
        docs.mkdir(parents=True)
        (docs / "engine-sdk.json").write_text(json.dumps(self.sdk), encoding="utf-8")
        (docs / "forge-api.json").write_text(json.dumps({"methods": self.methods}), encoding="utf-8")
        return docs

    @patch("tools.forge_first.subprocess.run")
    def test_real_tables_and_launch_guidance(self, run):
        raw = StringIO()
        with redirect_stdout(raw):
            forge.main(["超级武器落点预警", "--json"])
        result = json.loads(raw.getvalue())
        run.assert_not_called()
        self.assertEqual(result["source"], "source")
        self.assertFalse(result["project"])
        hits = result["candidates"]
        self.assertEqual(hits["events.OnSuperWeapon"]["phase"], "after")
        self.assertEqual(hits["events.OnSuperWeapon"]["selector"], "global")
        self.assertIn("signatures.Timeline.play", hits)
        self.assertIn("timelineKeys.light", hits)
        self.assertNotIn("actions.LaunchSuperWeapon", {**hits, **dict.fromkeys(result["unverified"])})
        self.assertEqual(hits["methods.project.plan"]["access"], "read")
        self.assertEqual(hits["methods.project.verify"]["access"], "test")

    def test_source_hints_track_bindings_and_guides(self):
        source = forge.inventory(argparse.Namespace(studio=None, sdk_dir=None))
        for topic, (_, hints, _, guide) in forge.TOPICS.items():
            with self.subTest(topic=topic):
                self.assertTrue((forge.ROOT / guide).is_file())
                for ref in hints.split() + forge.GENERAL.split():
                    family, name = ref.split(".", 1)
                    if family != "actions":
                        self.assertIn(name, source[1][family])
        # A runtime action is not verified by a name in the source tree.
        self.assertIn("actions.SuperWeaponSetCharge", forge.lookup("超武充能", *source)["unverified"])

    def test_specific_names_and_missing_apis_do_not_guess_support(self):
        args = argparse.Namespace(studio=None, sdk_dir=self.add_snapshot())
        result = forge.lookup("Use example.FN. Check events.NoSuchStrike and OnSuperWeapon", *forge.inventory(args))
        self.assertEqual(result["source"], "snapshot")
        self.assertIn("signatures.Example.fn", result["candidates"])
        self.assertIn("events.NoSuchStrike", result["unverified"])
        self.assertIn("timelineKeys.light", result["unverified"])
        self.assertNotIn("do not print me", json.dumps(result))

    @patch("tools.forge_first.subprocess.run")
    def test_ini_only_mod_is_not_opened_or_changed(self, run):
        for expected in ["source", "snapshot"]:
            if expected == "snapshot":
                self.add_snapshot()
            mode, _, project = forge.inventory(self.args)
            self.assertEqual(mode, expected)
            self.assertEqual(project["status"], "needs-plugin")
            self.assertIsNone(project["revision"])
            self.assertEqual(project["edits"], [])
            self.assertFalse((self.project / "Plugins").exists())
        run.assert_not_called()

    def test_live_query_is_read_only_and_does_not_emit_mod_contents(self):
        self.add_plugin()
        replies = {"system.describe": {"methods": self.methods}, "engine.describe": self.sdk,
                   "project.index": {"revision": "abc", "files": [{"path": "mod.ini", "text": "private"}]},
                   "edit.describe": {"operations": {"plugin": "id", "ini": "name,text"}}}
        calls = []

        def send(command, **kw):
            self.assertEqual(command, [str(self.exe), "--mod", str(self.project), "--rpc", "-"])
            request = json.loads(kw["input"])
            method = request["method"]
            calls.append(method)
            self.assertEqual(request["params"], {"section": "all"} if method == "engine.describe" else {})
            return subprocess.CompletedProcess(command, 0, json.dumps(dict(jsonrpc="2.0", id=1, result=replies[method])).encode())

        with patch("tools.forge_first.subprocess.run", side_effect=send):
            mode, catalog, project = forge.inventory(self.args)
        self.assertEqual(calls, ["system.describe", "engine.describe", "project.index", "edit.describe"])
        self.assertEqual(mode, "studio")
        self.assertEqual(project["revision"], "abc")
        self.assertEqual(project["edits"], ["ini", "plugin"])
        self.assertEqual(project["files"], ["mod.ini"])
        self.assertNotIn("private", json.dumps([catalog, project]))

    def test_bad_live_replies_fail_instead_of_claiming_project_support(self):
        self.add_plugin()
        self.add_snapshot()
        errors = [b"", b"not json", b'{"jsonrpc":"2.0","id":1,"error":{}}',
                  b'{"jsonrpc":"2.0","id":2,"result":{}}', b'{"jsonrpc":"2.0","id":1,"result":{"ok":false}}']
        for reply in errors:
            with self.subTest(reply=reply), patch("tools.forge_first.subprocess.run",
                    return_value=subprocess.CompletedProcess([], 0, reply)):
                with self.assertRaisesRegex(ValueError, "system.describe"):
                    forge.inventory(self.args)
        with patch("tools.forge_first.subprocess.run", side_effect=subprocess.TimeoutExpired("studio", 30)):
            with self.assertRaisesRegex(ValueError, "system.describe.*--sdk-dir"):
                forge.inventory(self.args)

    def test_discovery_will_not_invoke_mutations(self):
        self.add_plugin()
        with self.assertRaises(ValueError):
            forge.rpc(self.exe, self.project, "project.apply")
        self.methods["engine.describe"]["access"] = "write"
        with patch("tools.forge_first.rpc", return_value={"methods": self.methods}) as call:
            with self.assertRaisesRegex(ValueError, "read-only"):
                forge.inventory(self.args)
            call.assert_called_once_with(self.exe, self.project, "system.describe")
