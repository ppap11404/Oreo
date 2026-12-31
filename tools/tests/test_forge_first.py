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

    def test_projectile_hints_require_runtime_support(self):
        catalog = {"methods": self.methods, **self.sdk}
        task = "超武轰炸，拦截飞行中的炮弹"
        action = "actions.CreateProjectile"
        offline = forge.lookup(task, "snapshot", catalog, {})
        self.assertIn(action, offline["unverified"])
        self.assertNotIn(action, offline["candidates"])
        catalog["actions"] = {"CreateProjectile": {"id": 1027}}
        live = forge.lookup(task, "studio", catalog, {})
        self.assertEqual(live["candidates"][action]["id"], 1027)
        self.assertIn("events.OnSuperWeapon", live["candidates"])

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
    def test_installed_tools_use_bundled_docs_without_starting_studio(self, run):
        docs = self.add_snapshot()
        with patch.object(forge, "ROOT", docs.parent):
            mode, catalog, project = forge.inventory(argparse.Namespace(studio=None, sdk_dir=None))
        self.assertEqual(mode, "snapshot")
        self.assertEqual(catalog["methods"], self.methods)
        self.assertEqual(project, {})
        run.assert_not_called()

    def test_explicit_schema_fields_preserve_case_and_exclude_project_data(self):
        source = forge.inventory(argparse.Namespace(studio=None, sdk_dir=None))
        result = forge.lookup("components.TRANSFORM ability.castTime ability.noField", *source)
        self.assertIn("Cell", result["candidates"]["components.Transform"])
        self.assertEqual(result["candidates"]["ability.castTime"]["unit"], "frames")
        self.assertIn("ability.noField", result["unverified"])
        args = argparse.Namespace(studio=None, sdk_dir=self.add_snapshot())
        actual = forge.lookup("project.private", *forge.inventory(args))
        self.assertNotIn("do not print me", json.dumps(actual))

    def test_signature_with_a_schema_prefix_is_not_also_reported_as_missing(self):
        source = forge.inventory(argparse.Namespace(studio=None, sdk_dir=None))
        result = forge.lookup("Ability.cast Events.on ability.castTime ability.unknown", *source)
        self.assertIn("signatures.Ability.cast", result["candidates"])
        self.assertIn("signatures.Events.on", result["candidates"])
        self.assertIn("ability.castTime", result["candidates"])
        self.assertEqual(result["unverified"], ["ability.unknown"])

    def test_mixed_language_terms(self):
        source = forge.inventory(argparse.Namespace(studio=None, sdk_dir=None))
        for task, topic in [("游戏内UI", "ui"), ("替换SHP", "assets"), ("给GLB加材质", "assets"),
                            ("渲染VXL", "assets"), ("给AI增加巡逻", "unit"),
                            ("修改map布局", "map"), ("给weapon加效果", "ability")]:
            with self.subTest(task=task):
                self.assertIn(topic, {t["topic"] for t in forge.lookup(task, *source)["topics"]})
        self.assertNotIn("ui", {t["topic"] for t in forge.lookup("building", *source)["topics"]})
        self.assertNotIn("map", {t["topic"] for t in forge.lookup("bitmap", *source)["topics"]})
        self.assertNotIn("ability", {t["topic"] for t in forge.lookup("SuperWeapon", *source)["topics"]})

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
                   "project.index": {"revision": "abc", "files": [{"path": "mod.ini", "text": "private"}],
                                     "roles": {"sample": {"simulation": "Plugins/Custom/order.lua"}}},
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
        self.assertEqual(project["roles"]["sample"]["simulation"], "Plugins/Custom/order.lua")
        self.assertNotIn("private", json.dumps([catalog, project]))


    def add_capability_catalog(self):
        self.sdk["capabilities"] = {
            "combat.shield": {
                "id": "combat.shield", "summary": "Typed shields",
                "fields": [{"key": "Shield.Capacity", "section": "ShieldTypes.*",
                            "aliases": ["Strength"], "type": "i32", "unit": "hp"}],
            },
            # Exercise discovery of future fields without source-side ID tables.
            "cargo.packing": {
                "id": "cargo.packing", "summary": "改变装载限制",
                "fields": [{"key": "Bay.Capacity", "aliases": ["LegacyBay"]}],
            },
        }

    def test_capabilities_are_looked_up_in_the_selected_registry(self):
        self.add_capability_catalog()
        args = argparse.Namespace(studio=None, sdk_dir=self.add_snapshot())
        for query, expected in [("护盾", "combat.shield"), ("Shield.Capacity", "combat.shield"),
                                ("strength", "combat.shield"), ("capabilities.COMBAT.SHIELD", "combat.shield"),
                                ("装载限制", "cargo.packing"), ("cargo.packing", "cargo.packing"), ("LegacyBay", "cargo.packing")]:
            with self.subTest(query=query):
                hits = forge.lookup(query, *forge.inventory(args))["candidates"]
                self.assertEqual(hits["capabilities." + expected], self.sdk["capabilities"][expected])
                self.assertNotIn("do not print me", json.dumps(hits))
        source = forge.lookup("capabilities.cargo.packing", *forge.inventory(
            argparse.Namespace(studio=None, sdk_dir=None)))
        self.assertIn("methods.engine.describe", source["candidates"])
        self.assertIn("methods.project.index", source["candidates"])
        self.assertIn("capabilities.cargo.packing", source["unverified"])

    def test_capability_project_locations_and_partial_results_are_sanitized(self):
        self.add_capability_catalog()
        self.add_plugin()
        self.methods["project.index"]["optional"] = ["target", "map", "mode", "capability"]
        self.args.mode = "Mode.ini"
        self.args.map = "project/River.map"
        layers = [{"path": "rulesmd.ini", "kind": "rules"},
                  {"path": "Mode.ini", "kind": "mode"},
                  {"path": "Maps/River.map", "kind": "map"}]
        sources = [dict(path=entry["path"], line=i + 2, section="Barrier",
                        field="Strength" if not i else "Shield.Capacity", value="private value")
                   for i, entry in enumerate(layers)]
        info = dict(
            valid=False, coverage=dict(complete=False, layers=layers,
                                      gaps=[{"path": "private path", "reason": "unresolved-include"}]),
            definitions=[dict(id="combat.shield", section="Barrier", field="Shield.Capacity",
                              value="private result", sources=sources),
                         dict(id="cargo.packing", sources=[])],
            diagnostics=[dict(id="combat.shield", code="same-layer-conflict", message="private input", sources=sources[-1:])],
        )
        replies = {"system.describe": {"methods": self.methods}, "engine.describe": self.sdk,
                   "project.index": {"revision": "fresh", "files": layers, "capabilityReport": info},
                   "edit.describe": {"operations": {"ini": "name,text"}}}

        def send(command, **kw):
            request = json.loads(kw["input"])
            if request["method"] == "project.index":
                self.assertEqual(request["params"], {"mode": "Mode.ini", "map": "project/River.map"})
            return subprocess.CompletedProcess(command, 0, json.dumps(
                dict(jsonrpc="2.0", id=1, result=replies[request["method"]])).encode())

        with patch("tools.forge_first.subprocess.run", side_effect=send):
            result = forge.lookup("Shield.Capacity", *forge.inventory(self.args))
        report = result["project"]["capabilityReport"]
        self.assertFalse(report["valid"])
        self.assertFalse(report["complete"])
        self.assertEqual(report["definitionsTotal"], 2)
        self.assertEqual(len(report["definitions"]), 1)
        self.assertEqual(report["gaps"][0]["reason"], "unresolved-include")
        self.assertEqual(report["diagnostics"][0]["sources"][0]["line"], 4)
        self.assertEqual([r["path"] for r in report["definitions"][0]["sources"]],
                         ["rulesmd.ini", "Mode.ini", "Maps/River.map"])
        human = StringIO()
        with redirect_stdout(human):
            forge.explain(result)
        self.assertIn("Maps/River.map:4 [Barrier] Shield.Capacity", human.getvalue())
        self.assertIn("覆盖不完整", human.getvalue())
        self.assertIn("同层冲突", human.getvalue())
        self.assertIn("[ShieldTypes.*] Shield.Capacity", human.getvalue())
        self.assertNotIn("private", human.getvalue() + json.dumps(result))

    def test_rule_layer_selectors_cannot_run_unadvertised_or_mutating_calls(self):
        self.add_plugin()
        self.args.map = "project/Case.map"
        with patch("tools.forge_first.rpc", return_value={"methods": self.methods}) as call:
            with self.assertRaisesRegex(ValueError, "rule-layer selectors"):
                forge.inventory(self.args)
            call.assert_called_once_with(self.exe, self.project, "system.describe")
        with self.assertRaisesRegex(ValueError, "project.index"):
            forge.rpc(self.exe, self.project, "engine.describe", index_params={"mode": "Mode.ini"})
        with self.assertRaisesRegex(ValueError, "project.index"):
            forge.rpc(self.exe, self.project, "project.index", index_params={"edits": []})
        with self.assertRaisesRegex(ValueError, "require --studio"):
            forge.inventory(argparse.Namespace(studio=None, sdk_dir=None, mode="Mode.ini"))
        with self.assertRaisesRegex(ValueError, "capability report"):
            forge.capability_report({}, [])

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

    def test_cli_and_rpc_errors_are_distinct_without_echoing_mod_text(self):
        self.add_plugin()
        cases = [
            (dict(ok=False, error="private 没有启用的玩法插件"), "startup.*no enabled gameplay plugin"),
            (dict(jsonrpc="2.0", id=1, error=dict(code=-32000, message="private")), "RPC error -32000"),
        ]
        for body, hint in cases:
            result = subprocess.CompletedProcess([], 1, json.dumps(body).encode())
            with self.subTest(hint=hint), patch("tools.forge_first.subprocess.run", return_value=result):
                with self.assertRaisesRegex(ValueError, hint + ".*--sdk-dir") as error:
                    forge.inventory(self.args)
                self.assertNotIn("private", str(error.exception))
