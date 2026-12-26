"""Black-box tests for the installed Studio interface. Requires no retail data."""
from __future__ import annotations

import argparse
import base64
import concurrent.futures
import hashlib
import json
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import threading
import unittest

FLAGS = getattr(subprocess, "CREATE_NO_WINDOW", 0)
REQUEST = {"jsonrpc":"2.0","id":"test"}


def request(method, params=None, **extras):
    return json.dumps(dict(REQUEST, method=method, params=params or {}, **extras),
                      ensure_ascii=False).encode("utf-8") + b"\n"


def invoke(proc, method, params=None, *, failed=False):
    proc.stdin.write(request(method, params))
    proc.stdin.flush()
    data = json.loads(proc.stdout.readline())
    assert data["id"] == "test" and data["jsonrpc"] == "2.0", data
    if failed:
        assert "error" in data, data
        return data["error"]
    assert "error" not in data, data
    return data["result"]


def tree(root):
    return {p.relative_to(root).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in root.rglob("*") if p.is_file()}


class Smoke(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="Oreo AI 工程 ")
        self.addCleanup(temp.cleanup)
        self.mod = Path(temp.name) / "Mods" / "Range"
        shutil.copytree(EXAMPLE, self.mod)
        self.initial = tree(self.mod)
        self.proc = self.start("--serve")
        self.root = self.call("project.index")
        self.edit = self.call("edit.describe")["example"]

    def start(self, *mode):
        p = subprocess.Popen([STUDIO, "--mod", self.mod, *mode], cwd=self.mod.parent,
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             creationflags=FLAGS)
        def end():
            p.stdin.close()
            try:
                p.wait(timeout=4)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait(timeout=8)
            p.stdout.close()
        self.addCleanup(end)
        return p

    def call(self, method, params=None, **kw):
        return invoke(self.proc, method, params, **kw)

    def plan(self, *ops):
        args = {"base":self.root["revision"], "edits":list(ops)}
        dry = self.call("project.plan", args)
        self.assertEqual(self.initial, tree(self.mod))
        return dict(args, candidate=dry["candidate"]), dry

    @unittest.skipUnless(FLAGS, "Windows PowerShell launcher")
    def test_captured_concurrent_start_and_stop(self):
        # A long-lived Studio must never keep the parent's pipes open. Use an
        # isolated install with spaces and non-ASCII characters in the path.
        home = self.mod.parent.parent
        launcher = home / "forge.ps1"
        shutil.copyfile(Path(__file__).with_name("forge.ps1"), launcher)
        shutil.copyfile(STUDIO, home / "OreoStudio.exe")

        timed_out = []

        def control(action):
            cmd = ["powershell.exe", "-NoProfile", "-NonInteractive", "-File",
                   str(launcher), action, "-Project", "Range"]
            proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                    stderr=subprocess.PIPE, creationflags=FLAGS)
            try:
                out, err = proc.communicate(timeout=25)
            except subprocess.TimeoutExpired:
                # A descendant can keep the reader threads busy even after
                # PowerShell exits. Stop Studio before closing those streams.
                if proc.poll() is None:
                    proc.kill()
                    proc.wait(timeout=5)
                timed_out.append(proc)
                raise
            self.assertFalse(b'"token"' in out + err)
            self.assertEqual(proc.returncode, 0, action)
            obj = json.loads(out)
            return obj.get("result", obj)

        self.assertEqual(control("status"), {"running": False})
        try:
            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
                a, b = pool.map(control, ["start", "start"])
            self.assertEqual(a["project"], "Range")
            self.assertTrue(a["pid"] > 0)
            self.assertEqual(a, b)
            self.assertEqual(control("status"), a)
        finally:
            stopped = control("stop")
            for proc in timed_out:
                proc.communicate(timeout=5)
        self.assertTrue(stopped.get("stopping", False))
        self.assertEqual(control("status"), {"running": False})
        self.assertFalse((home / "StudioOutput/Sessions/Range.local").exists())
        self.assertEqual(tree(self.mod), self.initial)

    def test_contract(self):
        db = self.call("engine.describe",{"section":"all"})
        self.assertIn("Health", db["properties"])
        self.assertNotIn("AttachRoutine",db["actions"])
        self.assertEqual(db["ability"]["limit"]["maxByShape"]["chain"],12)
        self.assertEqual(db["events"]["OnProjectileUpdate"]["phase"],"decision")
        self.assertGreaterEqual(len(db["signatures"]),140)
        self.assertEqual(db["project"]["lab.arc"]["data"]["abilities"]["Arc"]["charges"],2)
        self.assertEqual(self.call("bad", failed=True)["code"],-32601)
        self.assertEqual(self.call("system.status",{"name":"evil"},failed=True)["code"],-32602)
        self.assertIn("lab.arc/abilities/Arc", self.root["objects"])

    def test_edit_and_reverse(self):
        args, dry = self.plan(self.edit)
        self.assertTrue(dry["recheckMultiplayer"])
        self.assertIn("Scenarios/arc.json", dry["impact"]["scenarios"])
        self.assertIn("lab.arc/behaviors/AutoArc",dry["impact"]["affected"])
        self.assertIn("lab.arc/archetypes/Emitter",dry["impact"]["affected"])
        self.call("project.apply", dict(args,candidate="stale"), failed=True)
        self.assertEqual(tree(self.mod), self.initial)
        changed = self.call("project.apply", args)
        self.assertTrue(changed["saved"])
        actual = self.call("project.index",{"target":"lab.arc/abilities/Arc"})
        self.assertEqual(actual["value"]["cost"]["attributes"]["charge"],40)
        txn = changed["transaction"]
        self.assertEqual(txn["revision"],actual["revision"])
        self.assertEqual(self.call("project.apply", args, failed=True)["code"],-32009)
        self.call("project.undo",{"undo":txn["undo"],"base":txn["revision"]})
        self.assertEqual(self.call("project.index")["revision"],self.root["revision"])
        self.assertEqual(tree(self.mod),self.initial)

    def test_safe_creation(self):
        args, _ = self.plan(
            {"op":"plugin","id":"lab.other","folder":"Other","dependencies":{"lab.arc":"^1.0"}},
            {"op":"create","target":"lab.other/components/Battery","value":{"energy":5}},
            {"op":"create","target":"lab.other/archetypes/Carrier","value":{"type":"MTNK"}},
            {"op":"add_component","target":"lab.other/archetypes/Carrier","component":"Battery"},
            {"op":"create","target":"lab.other/effects/Repair","value":{"kind":"heal","value":5}},
            {"op":"create","target":"lab.other/abilities/Fix","value":{"effects":["Repair"]}},
            {"op":"asset","name":"shot.wav","base64":base64.b64encode(b"RIFF\x04\0\0\0WAVE").decode(),"plugin":"lab.other"},
        )
        txn = self.call("project.apply",args)["transaction"]
        new = self.call("project.index")
        self.assertIn("lab.other/abilities/Fix",new["objects"])
        arc = self.call("project.index", {"target": "lab.arc/@manifest"})
        self.assertIn({"object": "lab.other/@manifest", "paths": ["/dependencies/lab.arc"]},
                      arc["usedBy"])
        other = self.call("project.index", {"target": "lab.other/@manifest"})
        self.assertEqual(other["value"]["dependencies"], {"lab.arc": "^1.0"})
        self.assertIn("Scenarios/arc.json", arc["impact"]["scenarios"])
        (self.mod / "shot.wav").write_bytes(b"edited by somebody else")
        undo = {"undo":txn["undo"],"base":txn["revision"]}
        self.call("project.undo",undo,failed=True)
        self.assertEqual((self.mod/"shot.wav").read_bytes(),b"edited by somebody else")
        (self.mod / "shot.wav").write_bytes(b"RIFF\x04\0\0\0WAVE")
        self.call("project.undo",undo)
        self.assertEqual(tree(self.mod),self.initial)

    def test_rejected_plans_leave_no_trace(self):
        for bad in [
            dict(self.edit, expected=999),
            dict(self.edit, path="/cost/attributes/typo"),
            dict(self.edit, target="wrong/abilities/Arc"),
            dict(self.edit, path="/limit",value=99, expected=3),
            {"op":"remove","target":"lab.arc/effects/Shock"},
            {"op":"scenario","name":"arc","scenario":{}},
            {"op":"ini","name":"../config.toml","text":"evil"},
            {"op":"plugin","id":"lab.other","folder":".."},
            {"op":"source","role":"layout","text":"","plugin":"lab.arc"},
            {"op":"asset","name":"NUL.png","base64":"AAAA","plugin":"lab.arc"},
        ]:
            with self.subTest(op=bad):
                self.call("project.plan",{"base":self.root["revision"],"edits":[dict(self.edit,value=32),bad]},failed=True)
                self.assertEqual(self.initial,tree(self.mod))
        (self.mod / "Scenarios"/"arc.json").write_text("{}",encoding="utf-8")
        self.assertEqual(self.call("project.plan", {"base":self.root["revision"],"edits":[self.edit]},failed=True)["code"],-32009)


    def test_reconnect_to_history_and_preserve_foreign_edits(self):
        args, _ = self.plan(self.edit)
        receipt = self.call("project.apply", args)["transaction"]
        gate = self.start("--serve")
        audit = invoke(gate, "project.history")
        self.assertTrue(audit["journals"][0]["matches"])
        self.assertEqual(receipt["undo"], audit["journals"][0]["undo"])
        path = self.mod / receipt["files"][0]
        path.write_bytes(path.read_bytes()+b" ")
        changed = tree(self.mod)
        invoke(gate,"project.undo",dict(undo=receipt["undo"],base=receipt["revision"]),failed=True)
        self.assertEqual(tree(self.mod), changed)
        self.assertFalse(invoke(gate,"project.history")["journals"][0]["matches"])

    def test_undo_restores_exact_broken_script_after_repair(self):
        path = self.mod / "Plugins/Capacitor/logic.lua"
        good = path.read_text(encoding="utf-8")
        path.write_bytes(b"-- repair this script\r\nfunction broken(\r\n")
        broken = tree(self.mod)
        base = self.call("project.index")["revision"]
        change = dict(op="source", plugin="lab.arc", role="simulation", text=good)
        args = dict(base=base, edits=[change])
        planned = self.call("project.plan", args)
        result = self.call("project.apply", dict(args, candidate=planned["candidate"]))
        receipt = result["transaction"]
        self.assertEqual(tree(self.mod), self.initial)
        undo = dict(undo=receipt["undo"], base=receipt["revision"])
        result = self.call("project.undo", undo)
        self.assertEqual(result["revision"], base)
        self.assertFalse(result["valid"])
        self.assertTrue(result["diagnostic"])
        self.assertEqual(tree(self.mod), broken)
        self.assertEqual(self.call("project.index")["revision"], base)

    def test_derived_tests_follow_time_and_original_order_within_a_tick(self):
        scenario = json.loads((self.mod / "Scenarios/arc.json").read_bytes())
        cast, after, late = scenario["actions"]
        earlier = dict(op="attribute", actor="pilot", frame=10, name="charge", value=90)
        same = dict(earlier, frame=20, value=80)
        scenario["actions"] = [late, same, cast, dict(same, value=10), earlier, after]
        auto = self.call("test.generate", dict(scenario=scenario))
        explicit = self.call("test.generate", dict(scenario=scenario, action=2))
        self.assertEqual(auto, explicit)
        self.assertEqual(explicit["sourceAction"], 2)
        self.assertTrue(auto["cases"])
        for derived in auto["cases"]:
            self.assertEqual(derived["frames"], 20)
            self.assertEqual(derived["actions"][:2], [earlier, same])
            self.assertNotIn(dict(same, value=10), derived["actions"])
            self.assertTrue(all(a["frame"] <= 20 for a in derived["actions"]))

    def test_cannot_write_unresolvable_scenarios(self):
        sample = json.loads((self.mod/"Scenarios/arc.json").read_bytes())
        for wrong in [dict(plugin="absent"),dict(map="project/not-there.map")]:
            self.call("project.plan",{"base":self.root["revision"],"edits":[
                dict(op="scenario",name="Invalid",scenario=dict(sample,**wrong))]},failed=True)
        self.assertEqual(tree(self.mod),self.initial)
        path = self.mod/"Scenarios/controller.json"
        path.write_bytes(b"\xef\xbb\xbf"+path.read_bytes())
        rev = self.call("project.index")["revision"]
        ok = self.call("project.plan",dict(base=rev,edits=[self.edit]))
        self.assertFalse(ok["saved"])
        refs = self.call("project.index",dict(target="lab.arc/abilities/Arc"))["usedBy"]
        self.assertTrue(any(x["object"]=="Scenarios/controller.json" and
                            any(p.startswith("/assertions/") for p in x["paths"]) for x in refs))

    def test_compiled_pack_and_corruption(self):
        def build():
            base = self.call("project.index")["revision"]
            return self.call("pack.build",dict(base=base))
        cold=build()
        warm=build()
        self.assertEqual(warm["id"],cold["id"])
        self.assertTrue(warm["cache"]["exactInput"])
        self.assertEqual(warm["cache"]["encoded"],0)
        self.assertGreater(warm["cache"]["reused"],0)
        record=self.call("pack.verify",dict(id=cold["id"]))
        self.assertTrue(record["verified"])
        self.assertIn("Gameplay.ogc",record["files"])
        self.assertIn("Interface.ogc",record["files"])
        self.assertFalse(any(k.startswith(("Plugins/","Scenarios/")) for k in record["files"]))
        source=Path(cold["path"])
        cache=source.parent.parent/"chunks"
        next(cache.glob("*.z1")).write_bytes(b"unusable")
        healed=build()
        self.assertEqual(healed["id"],cold["id"])
        self.assertEqual(healed["cache"]["encoded"],1)
        dest=Path(self.call("pack.extract",dict(id=cold["id"]))["path"])
        self.assertIn("Interface.ogc",tree(dest))
        self.call("pack.extract",dict(id=cold["id"]),failed=True)
        for bad in ("../../bad","", "0"*64):
            self.call("pack.verify",dict(id=bad),failed=True)
        original=source.read_bytes()
        for raw in (original[:12],original+b"X",original[:-1]+bytes([original[-1]^1])):
            source.write_bytes(raw)
            self.call("pack.verify",dict(id=cold["id"]),failed=True)
            # Reject even if the caller does not know the outer content key.
            new=self.mod.parent/"Rejected"
            r=subprocess.run([STUDIO,"--unpack",source,"--mod",new,"--json"],
                             creationflags=FLAGS,stdout=subprocess.PIPE,timeout=15)
            self.assertNotEqual(r.returncode,0)
            self.assertFalse(new.exists())
        self.assertEqual(self.initial,tree(self.mod))

    def test_content_roles_and_checked_asset_replacement(self):
        def build():
            return self.call("pack.build",dict(base=self.call("project.index")["revision"]))
        before=build()
        # An accepted test changes the editable identity, never the distributable.
        sample = json.loads((self.mod/"Scenarios/arc.json").read_bytes())
        pending, info = self.plan(dict(op="scenario",name="Clone",scenario=sample))
        self.assertTrue(info["recheckLooseMultiplayer"])
        self.assertFalse(info["recheckPackMultiplayer"])
        self.call("project.apply",pending)
        self.assertEqual(build()["id"], before["id"])
        def edit(*edits):
            changes=dict(base=self.call("project.index")["revision"],edits=edits)
            planned=self.call("project.plan",changes)
            return self.call("project.apply",dict(changes,candidate=planned["candidate"]))
        # Use two existing PNG payloads without depending on an image encoder.
        def asset(name,src):
            return dict(op="asset",plugin="lab.arc",name=name+".png",base64=src)
        a=asset("Illustration","iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
        edit(a,dict(a,name="Copy.png"))
        first=build()
        self.assertGreaterEqual(first["cache"]["deduplicated"],1)
        replacement=asset("Illustration","iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIW2P4z8DwHwAFAAH/QUVPXgAAAABJRU5ErkJggg==")
        base=self.call("project.index")["revision"]
        for entry in (replacement,dict(replacement,expected="invalid")):
            self.call("project.plan",dict(base=base,edits=[entry]),failed=True)
            self.assertEqual(self.call("project.index")["revision"],base)
        edit(dict(replacement,expected=first["files"]["Illustration.png"]["sha256"]))
        second=build()
        delta=self.call("pack.diff",dict(id=first["id"],other=second["id"]))
        self.assertTrue(delta["sameRules"])
        self.assertTrue(delta["sameMatchInputs"])
        self.assertFalse(delta["samePresentation"])
        self.assertEqual(delta["changed"],["Illustration.png"])
        edit(self.edit)
        changed=build()
        delta=self.call("pack.diff",dict(id=second["id"],other=changed["id"]))
        self.assertFalse(delta["sameRules"])
        self.assertFalse(delta["sameMatchInputs"])
        self.assertTrue(delta["samePresentation"])
        self.assertEqual(delta["changed"],["Gameplay.ogc"])

    def test_probe_uses_the_planned_content_only(self):
        args, dry = self.plan(self.edit)
        method = dict(method="project.index", params={"target":"lab.arc/abilities/Arc"})
        result = self.call("project.probe",dict(args,**method))
        self.assertFalse(result["saved"])
        self.assertEqual(result["result"]["revision"],dry["candidate"])
        self.assertEqual(result["result"]["value"]["cost"]["attributes"]["charge"],40)
        for forbidden in ("project.apply","project.undo","project.probe","pack.build","system.shutdown"):
            self.call("project.probe",dict(args,method=forbidden),failed=True)
        conflict = self.call("project.probe",dict(args,**method,candidate="stale"),failed=True)
        self.assertEqual(conflict["code"],-32009)
        conflict = self.call("project.plan",dict(base=args["base"],edits=[dict(self.edit,expected=500)]),failed=True)
        self.assertEqual(conflict["code"],-32009)
        self.assertEqual(tree(self.mod),self.initial)

    def test_name_checks_prevent_vacuous_passes(self):
        path="Scenarios/arc.json"
        source=self.call("project.index",dict(target=path))
        self.assertEqual(source["sha256"],self.initial[path])
        self.assertEqual(source["scenario"],json.loads((self.mod/path).read_bytes()))
        self.assertEqual(self.call("project.index",dict(target="mod.ini"))["text"],
                         (self.mod/"mod.ini").read_text(encoding="utf-8-sig"))
        def reject(sample,loc):
            op=dict(op="scenario",name="Invalid",scenario=sample)
            error=self.call("project.plan",dict(base=self.root["revision"],edits=[op]),failed=True)
            self.assertIn(loc,error["message"])
        case=source["scenario"]
        for metric,name in [("event","OnAbilityCast.Arcc"),("event","OnEffectApplied.Shcok"),
                            ("granted","Arcc"),("effect","Ionn")]:
            check=dict(actor="pilot",metric=metric,name=name,value=0,frame=20)
            reject(dict(case,assertions=[check]),"/assertions/0/name")
        action=dict(case["actions"][0],name="Arcc",expect=False,reason="not_granted")
        reject(dict(case,actions=[action]),"/actions/0/name")
        self.assertEqual(self.initial,tree(self.mod))

    def test_bad_envelopes_do_not_replace_the_operation(self):
        for suffix in (b',"method":"system.shutdown"', b',"id":1', b',"params":{}'):
            self.proc.stdin.write(request("system.status").rstrip()[:-1] + suffix + b'}\n')
            self.proc.stdin.flush()
            rejected = json.loads(self.proc.stdout.readline())
            self.assertEqual(rejected["error"]["code"], -32600)
            self.assertIsNone(rejected["id"])
        self.assertEqual(self.call("system.status")["pid"], self.proc.pid)
        self.assertEqual(tree(self.mod), self.initial)

    def test_persistent_endpoint(self):
        tcp = self.start("--listen","0")
        hello = json.loads(tcp.stdout.readline())
        self.assertEqual(hello["host"],"127.0.0.1")
        def send(method, token=hello["token"]):
            with socket.create_connection((hello["host"],hello["port"]),timeout=10) as sock:
                sock.sendall(request(method,token=token))
                with sock.makefile("rb") as stream:
                    return json.loads(stream.readline())
        self.assertEqual(send("system.shutdown","invalid")["error"]["code"],-32001)
        self.assertEqual(send("system.status")["result"]["pid"],tcp.pid)
        self.assertTrue(send("system.shutdown")["result"]["stopping"])
        self.assertEqual(tcp.wait(10),0)

    def test_two_writers(self):
        peer=self.start("--serve")
        args,_=self.plan(self.edit)
        args2,_=self.plan(dict(self.edit,value=55))
        gate=threading.Barrier(2)
        def commit(proc, plan):
            gate.wait(timeout=10)
            proc.stdin.write(request("project.apply",plan))
            proc.stdin.flush()
            return json.loads(proc.stdout.readline())
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            results=list(pool.map(commit,[self.proc,peer],[args,args2]))
        self.assertEqual(sum("result" in x for x in results),1,results)
        self.assertEqual(next(x["error"]["code"] for x in results if "error" in x),-32009)
        t=next(x["result"]["transaction"] for x in results if "result" in x)
        self.call("project.undo",{"base":t["revision"],"undo":t["undo"]})
        self.assertEqual(self.initial,tree(self.mod))


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("studio",type=Path)
    parser.add_argument("--example",type=Path,default=Path(__file__).resolve().parents[1]/"examples/gameplay/EngineLab")
    args=parser.parse_args()
    STUDIO=args.studio.resolve(strict=True)
    EXAMPLE=args.example.resolve(strict=True)
    unittest.main(argv=["forge_smoke"],verbosity=2)
