"""Regenerate the editor's Lua inventory from its actual SDK entry points.

Run python -m tools.forge_schema --check in a clean checkout. This reads
source, never runs project Lua. Runtime name/feature tables stay in Rust.
"""
import argparse
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
SDK = ROOT / "src/sim/gameplay_sdk"
LUA = ROOT / "wasm-ext/lua"
OUTPUT = ROOT / "src/bin/gameplay_studio/forge/bindings.json"


def read(path):
    return path.read_text(encoding="utf-8")


def table(text, key):
    body = re.search(r"\b" + re.escape(key) + r"\s*=\s*\{([^}]*)\}", text)
    if not body:
        raise ValueError("missing table " + key)
    return dict(re.findall(r'(\w+)\s*=\s*"?(\w+)"?', body[1]))


def variables(args):
    return [x.strip() for x in args.split(",") if x.strip()]


def inventory():
    sdk = {}
    lua = {p.stem: read(p) for p in SDK.glob("*.lua")}
    events = {}
    for group, phase in [("decision_ids", "decision"), ("engine_ids", "after"), ("locals", "sdk")]:
        for name, value in table(lua["events"], group).items():
            events[name] = {"phase": phase}
            if phase == "decision":
                events[name]["id"] = int(value)
            if phase == "after":
                events[name]["via"] = value

    for module, src in lua.items():
        for name in re.findall(r"locals\.(\w+)", src):
            events[name] = {"phase": "sdk"}
        for body in re.findall(r"ipairs\(\{([^}]+)\}\) do locals\[name\]=true", src):
            for name in re.findall(r'"(\w+)"', body):
                events[name] = {"phase": "sdk"}

        aliases = {"UI": "UI", "FX": "FX", "plugin": "Plugin"}
        for names, refs in re.findall(r"^\s*(env\.\w+(?:,env\.\w+)*)\s*=\s*([A-Za-z]\w*(?:,\w+)*)\s*$", src, re.M):
            aliases.update(zip(variables(refs), [x[4:] for x in variables(names)], strict=True))

        def add(prefix, name, args):
            key = prefix + "." + name
            if key in sdk and sdk[key] != variables(args):
                raise ValueError("conflicting signatures " + key)
            sdk[key] = variables(args)

        for owner, name, args in re.findall(r"function\s+(?:env\.)?(\w+)\.(\w+)\(([^)]*)\)", src):
            if owner not in aliases and owner != "Commands":
                raise ValueError(f"unmapped SDK export {module} {owner}.{name}")
            add(aliases.get(owner, owner), name, args)
        for name, body in re.findall(r"env\.(\w+)\s*=\s*\{(?!})(.+?)(?:\n\s*}|end})", src, re.S):
            # Do not walk past empty tables such as Commands.
            if body.startswith("}"):
                continue
            for key, args in re.findall(r"(\w+)\s*=\s*function\(([^)]*)\)", body):
                add(name, key, args)
        for alias, method, target in re.findall(r"^\s*(\w+)\.(\w+)\s*=\s*(\w+)\s*$", src, re.M):
            if alias in aliases and (signature := re.search(r"local function " + target + r"\(([^)]*)\)", src)):
                add(aliases[alias], method, signature[1])

    for name in re.findall(r'name=="(On\w+Area)"', lua["events"]):
        events[name] = {"phase": "after", "requires": "area"}
    api = read(LUA / "api.lua")
    for name, args in re.findall(r"function v\.(\w+)\(([^)]*)\)", api):
        sdk["vera." + name] = variables(args)
    for name, args in re.findall(r"v\.(\w+)=function\(([^)]*)\)", lua["runtime"]):
        sdk["vera." + name] = variables(args)
    bindings = read(LUA / "bindings.h").split("static void install_api", 1)[1]
    native = {
        "get": "ref,property", "get_many": "refs,properties", "set": "ref,property,value",
        "name_of": "kind,id", "lookup": "kind,name", "try_lookup": "kind,name",
        "action": "name,target?,options?", "modify": "ref,property,operation,value,frames,source?,group?",
        "var_get": "scope,index", "var_set": "scope,index,value",
        "frame": "", "random": "low,high", "release_effect": "viewer,handle",
        "model_frame": "refs", "draw_model_frame": "viewer,frame,options,token?",
    }
    for name in re.findall(r'\{"([a-z]\w*)",', bindings):
        if "vera." + name not in sdk:
            sdk["vera." + name] = variables(native[name])

    global_events = set(table(api, "global"))
    for name, value in table(api, "events").items():
        events["vera." + name] = {"phase": "subscription", "id": int(value)}

    # The same registration API accepts unfiltered SDK events, area watches,
    # typed native callbacks and global events. Derive the latter from the
    # actual subscription switch instead of maintaining a second list.
    for key, item in events.items():
        phase = item["phase"]
        item["subscribe"] = "vera.on" if phase == "subscription" else "Events.on"
        if phase == "sdk":
            selector = "none"
        elif phase == "decision":
            selector = {
                "BeforeDefeat": "global", "OnProjectileUpdate": "projectile",
                "BeforeProduction": "productionType", "ProductionAllowed": "productionType",
            }.get(key, "decisionTarget")
        elif item.get("requires") == "area":
            selector = "area"
        else:
            native_name = item.get("via", key.removeprefix("vera."))
            if "vera." + native_name not in events:
                raise ValueError("unknown native subscription " + native_name)
            selector = "timer" if native_name == "Timer" else (
                "global" if native_name in global_events else "targetOrType")
        item["selector"] = selector
        item["optionsRequired"] = selector not in ("global", "none")

    # The name kinds understood by lookup differ from the find scopes.
    kinds = read(LUA / "simulation.h").split("static int kind_of(", 1)[1]
    kinds = kinds.split("names[] = {", 1)[1].split("};", 1)[0]
    name_kinds = {k.strip('"'): i for i, k in enumerate(variables(kinds)) if k != "NULL"}
    if name_kinds.get("Property") != 19 or name_kinds.get("ActionKind") != 21:
        raise ValueError("Lua lookup kinds changed")
    projections = re.search(r"local projections = \{(.*?)\n}", lua["entities"], re.S)[1]
    components = {k: re.findall(r'"(\w+)"', fields)
                  for k, fields in re.findall(r"(\w+)=\{([^}]+)}", projections)}
    columns = read(SDK / "components.rs").split("const ENGINE_COLUMNS:", 1)[1].split("];", 1)[0]
    if set(components) != set(re.findall(r'"(\w+)"', columns)):
        raise ValueError("Lua/engine component table mismatch")
    # Derive allowed fields and simple integer/enum ranges from validation.
    body = read(SDK / "abilities.rs").split("fn ability(", 1)[1].split("pub(super) fn validate", 1)[0]
    names = re.search(r'fields\(\s*v,\s*"([^"]+)"', body)[1].split()
    ability = {name: {} for name in names}
    for key, values, default in re.findall(r'one\(\s*v,\s*"(\w+)",\s*"([\w ]+)",\s*"(\w*)"', body):
        ability[key] = {"enum": values.split()}
        if default:
            ability[key]["default"] = default
    for key, low, high, default in re.findall(
        r'number\(v, "(\w+)", ([0-9_]+), ([0-9_]+), (?:Some\((\d+)\)|None)', body
    ):
        ability[key] = {"min": int(low), "max": int(high)}
        if default:
            ability[key]["default"] = int(default)
    for k in ["cooldown", "castTime", "duration", "recharge", "period"]:
        ability[k]["unit"] = "frames"
    for k in ["range", "radius", "width"]:
        ability[k]["unit"] = "cells"
    ability["angle"].update(enum=[30, 45, 60, 90, 120, 180], unit="degrees")
    ability["limit"].update(min=1, maxByShape={"single": 1, "chain": 12, "other": 32},
                            defaultByShape={"single": 1, "other": 8})
    ability["period"].update(min=1, maximumExclusive="duration")
    ability["falloff"]["unit"] = "basisPoints"
    ability["effects"].update(type="effects[]", minItems=1, maxItems=8)
    ability["cost"].update(type="object", fields=["resources", "attributes", "ammo", "money"])
    for key in ["required", "blocked", "targetRequired", "targetBlocked"]:
        ability[key].update(type="tags[]", maxItems=8)
    for key in ["cue", "linkCue", "endCue"]:
        ability[key]["type"] = "timeline"
    ability["command"]["type"] = "identifier"
    for key, item in ability.items():
        if not item:
            raise ValueError("unmapped skill field " + key)
        item.setdefault("type", "enum" if "enum" in item else "int")
    for name in ["Ability.cast", "AI.stats", "View.object", "View.set", "Timer.after", "State.get",
                 "Commands.register", "Targets.select", "UI.send", "Entity.get", "Plugin.data"]:
        if name not in sdk:
            raise ValueError("missing export " + name)
    return dict(signatures=sdk, events=events, components=components, ability=ability, nameKinds=name_kinds,
                scopes={k: int(v) for k, v in table(api, "scopes").items()})


def render():
    return json.dumps(inventory(), ensure_ascii=False, sort_keys=True, indent=2) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    text = render()
    if args.check:
        if not OUTPUT.exists() or read(OUTPUT) != text:
            raise SystemExit("SDK contract changed. Run python -m tools.forge_schema")
    else:
        OUTPUT.write_text(text, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
