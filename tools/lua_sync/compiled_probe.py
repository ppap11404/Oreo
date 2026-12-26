"""Build both probe projects through Studio and deploy only the extracted files."""
import json
import os
from pathlib import Path
import shutil
import subprocess

if __package__:
    from .probe_runtime import sha256
else:
    from probe_runtime import sha256


def build(studio, work, output):
    target = work / "Mods" / "SyncProbe"
    project = output / "Mods" / target.name
    project.parent.mkdir(parents=True)
    shutil.move(target, project)
    temp = output / "Temp"
    temp.mkdir()

    def rpc(method, **params):
        request = dict(jsonrpc="2.0", id=1, method=method, params=params)
        proc = subprocess.run(
            [str(studio), "--mod", str(project), "--rpc", "-"],
            cwd=output, input=json.dumps(request).encode(), capture_output=True,
            env=dict(os.environ, TEMP=str(temp), TMP=str(temp)), timeout=60,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        (output / (method + ".json")).write_bytes(proc.stdout)
        if proc.stderr:
            (output / (method + ".log")).write_bytes(proc.stderr)
        if proc.returncode or not proc.stdout:
            raise ValueError(f"Studio {method} exited {proc.returncode}, see {output}")
        response = json.loads(proc.stdout)
        if response.get("id") != 1 or "error" in response:
            raise ValueError(f"Studio {method}: {response.get('error')}")
        return response["result"]

    revision = rpc("project.index")["revision"]
    pack = rpc("pack.build", base=revision)
    if not pack["verified"] or pack["revision"] != revision or sha256(Path(pack["path"])) != pack["id"]:
        raise ValueError("invalid probe package")
    extracted = rpc("pack.extract", id=pack["id"])
    runtime = Path(extracted["path"]).resolve()
    if not extracted["ok"] or extracted["id"] != pack["id"] or not runtime.is_relative_to(output):
        raise ValueError("unexpected extraction target")
    expected = {"Gameplay.ogc", "Interface.ogc", "mod.ini"}
    if set(pack["files"]) != expected or {p.name for p in runtime.iterdir()} != expected:
        raise ValueError("compiled probe must contain only two records and mod.ini")
    shutil.copytree(runtime, target)
    for name in expected:
        if sha256(target / name) != pack["files"][name]["sha256"]:
            raise ValueError(f"changed runtime file {name}")
    return {k: pack[k] for k in ("id", "rules", "matchInputs", "presentation", "files", "loadOrder")}


def compare_packages(packages, mismatch, ui_difference):
    host, guest = packages
    changed = sorted(k for k in host["files"] if host["files"][k] != guest["files"][k])
    expected = ["Gameplay.ogc"] if mismatch else ["Interface.ogc"] if ui_difference else []
    if (changed != expected or host["loadOrder"] != guest["loadOrder"]
            or (host["matchInputs"] != guest["matchInputs"]) != mismatch
            or (host["rules"] != guest["rules"]) != mismatch
            or (host["presentation"] != guest["presentation"]) != ui_difference):
        raise ValueError(f"unexpected package changes: {changed}")
    return dict(changed=changed, same_rules=not mismatch, same_match_inputs=not mismatch,
                same_presentation=not ui_difference, packages=packages)


def loaded(packages, modules, logs):
    """A matching trace is useful only if it actually used the built rules."""
    active = [m["sha256"] for m in modules if m["slot"] == "Mod"]
    checks = [
        active == [package["rules"]] and "Oreo compiled gameplay loaded" in log
        and "Gameplay HUD installed" in log
        for package, log in zip(packages, logs, strict=True)
    ]
    return len(checks) == 2 and all(checks)
