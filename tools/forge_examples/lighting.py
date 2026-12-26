"""Preview a lighting change on the installed AegisLab without saving it.

Run python -m tools.forge_examples.lighting --studio PATH --data PATH.
Use matching OreoStudio.exe, Oreo.exe, config.toml and Mods/AegisLab.
The two muted, offline trials retain their screenshots in StudioOutput.
"""
from __future__ import annotations

import argparse
import copy
import json
from pathlib import Path

from .workflow import connect, plan, require


def lighting(call):
    index = call("project.index")
    stored = next(item for item in index["files"] if item["path"] == "Maps/range.map")
    spec = call("map.describe")["examples"]["range"]
    day = call("map.generate", {"spec": spec})
    require(day["sha256"] == stored["sha256"], "Use the original AegisLab training map")
    night = copy.deepcopy(spec)
    night["lighting"] = {"ambient": 0.45, "red": 0.62, "green": 0.75, "blue": 1.0}
    changes = [dict(op="map", name="range", expected=stored["sha256"], spec=night)]
    candidate = plan(call, index["revision"], changes)

    case = call("project.index", {"target": "Scenarios/01-reflect.json"})["scenario"]
    case.update(visual=True, captures=[30])
    a = call("test.parity", {"scenario": case})
    probe = call("project.probe", dict(candidate, method="test.parity", params={"scenario": case}))
    b = probe["result"]
    require(a["ok"] and b["ok"] and not probe["saved"], "Trial or parity check failed")
    for key in ("actions", "assertions"):
        require(a["desktop"][key] == b["desktop"][key], f"{key} changed with lighting")
    shots = [q["desktop"]["captures"][0] for q in (a, b)]
    args = {"trial": a["desktop"]["trial"], "frame": 30, "other": b["desktop"]["trial"]}
    comparisons = {}
    for name in ("final", "ground", "objects", "bodies", "depth", "lightDelta"):
        item = call("visual.compare", dict(args, layer=name))
        comparisons[name] = {k: item[k] for k in ("pixels", "rawChanged", "identical", "preview")}
    for name in ("objects", "bodies", "depth"):
        require(comparisons[name]["identical"], f"{name} changed with lighting")
    for name in ("ground", "final"):
        require(comparisons[name]["rawChanged"] > 0, f"No visible lighting change in {name}")
    require(call("project.index")["revision"] == index["revision"], "Project changed during preview")
    return dict(ok=True, saved=False, revision=index["revision"], candidate=probe["candidate"],
                observations=a["matched"], day=shots[0]["file"], night=shots[1]["file"],
                layers=comparisons)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--studio", required=True, type=Path)
    parser.add_argument("--data", required=True, type=Path)
    args = parser.parse_args()
    studio = args.studio.resolve(strict=True)
    project = studio.parent / "Mods/AegisLab"
    with connect(studio, args.data.resolve(strict=True), project) as call:
        result = lighting(call)
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
