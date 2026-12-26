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
