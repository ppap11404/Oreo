"""Install the three Oreo lighting previews in the Blazor CnCNet campaign list."""
import argparse
from pathlib import Path
import re
import os
from tempfile import NamedTemporaryFile

ROOT = Path(__file__).resolve().parents[1]
EXAMPLES = ROOT / "examples" / "oreo-lighting"
DEPTH_ATLAS = ROOT / "RenderAssets" / "BuildingDepth.zip"
MISSION_DIRECTORY = "Maps/CustomMissions"
SCENES = (
    ("OREOLightingAllied", "盟军", "Allied", 0, "Americans", "Russians",
     "Oreo-Allied-Blast-Replay.map", "allied-blast-replay.wgsl"),
    ("OREOLightingSoviet", "苏军", "Soviet", 1, "Russians", "Americans",
     "Oreo-Soviet-Lighting-Test.map", "soviet-lighting.wgsl"),
    ("OREOLightingYuri", "尤里", "Yuri", 1, "YuriCountry", "Americans",
     "Oreo-Yuri-Lighting-Test.map", "yuri-lighting.wgsl"),
)


def scenario_bytes(scene):
    _, _, name, _, player, gallery, source, _ = scene
    map_ini = (EXAMPLES / source).read_text(encoding="utf-8")
    start, body = map_ini.split("[Map]", 1)
    start = re.sub(r"(?m)^Name=.*$", f"Name=Oreo {name} Lighting Campaign", start)
    start = re.sub(r"(?m)^MultiplayerOnly=yes$", "MultiplayerOnly=no", start)
    start = re.sub(r"(?m)^(?:MinPlayer|MaxPlayer)=.*\n", "", start)
    start = start.rstrip() + f"""
Player={player}
HomeCell=0
AltHomeCell=0
OneTimeOnly=yes
Intro=<none>
Brief=<none>
Action=<none>

"""
    houses = (player, gallery, "Neutral", "Special")
    house_order = "\n".join(f"{index}={house}" for index, house in enumerate(houses))
    house_rules = []
    for house, color in zip(houses, ("DarkBlue", "DarkRed", "Grey", "Grey")):
        house_rules.append(
            f"[{house}]\nCountry={house}\nColor={color}\n"
            f"Allies={','.join(houses)}\nPlayerControl={'yes' if house == player else 'no'}\n"
            "IQ=0\nTechLevel=0\nCredits=0\nEdge=North\n"
        )
    body = body.replace("[Waypoints]", "[SpecialFlags]\nFogOfWar=no\n\n[Houses]\n"
                        + house_order + "\n\n" + "\n".join(house_rules) + "\n[Waypoints]", 1)
    body = body.replace("=<human player>,", f"={player},").replace("=Computer,", f"={gallery},")
    return (start + "[Map]" + body).encode("utf-8")


def catalog_bytes(original):
    text = original.decode("utf-8-sig")
    newline = "\r\n" if "\r\n" in text else "\n"
    section_pattern = r"^[ \t]*\[([^\]\r\n]+)\][ \t]*(?:;[^\r\n]*)?\r?$"
    headers = list(re.finditer(section_pattern, text, re.MULTILINE))
    sections = {header[1].strip().lower() for header in headers}
    battle_index = next((index for index, header in enumerate(headers)
                         if header[1].strip().lower() == "battles"), None)
    if battle_index is None:
        raise ValueError("Missions.ini is missing its [Battles] list")
    body_start = headers[battle_index].end()
    body_end = headers[battle_index + 1].start() if battle_index + 1 < len(headers) else len(text)
    registered, numeric_keys = set(), []
    for line in text[body_start:body_end].splitlines():
        line = line.strip()
        if line.startswith((";", "#")):
            continue
        key, delimiter, value = line.partition("=")
        if delimiter:
            registered.add(value.split(";", 1)[0].strip().lower())
            key = key.strip()
            if key.isascii() and key.isdecimal():
                numeric_keys.append(int(key))
    next_index = max(numeric_keys, default=-1) + 1
    additions, new_sections = [], []
    for identifier, faction, name, side, _, _, _, _ in SCENES:
        if identifier.lower() not in registered:
            additions.append(f"{next_index}={identifier}")
            next_index += 1
        if identifier.lower() not in sections:
            new_sections.append(newline.join((
                f"[{identifier}]",
                f"Description=Oreo 动态光照测试 · {faction}",
                "LongDescription=三向深度光照预览。按 Ctrl+Shift+F7 打开 WGSL 滤镜参数。"
                "可调整太阳时刻，并在防御栏点击 Replay Explosions 重放爆炸补光。",
                f"Scenario={MISSION_DIRECTORY}/Oreo-{name}-Lighting-Campaign.map",
                f"Side={side}",
                f"SideName={faction}",
                "RequiredAddon=yes",
                "Enabled=yes",
            )))
    if not additions and not new_sections:
        return original
    if additions:
        offset = body_end
        before = text[:offset].rstrip("\r\n")
        text = before + newline + newline.join(additions) + newline * 2 + text[offset:]
    if new_sections:
        text = text.rstrip("\r\n") + newline * 2 + (newline * 2).join(new_sections) + newline
    prefix = b"\xef\xbb\xbf" if original.startswith(b"\xef\xbb\xbf") else b""
    return prefix + text.encode("utf-8")


def install(data, path):
    path.parent.mkdir(parents=True, exist_ok=True)
    handle = path.open("xb")
    try:
        with handle:
            handle.write(data)
    except BaseException:
        path.unlink(missing_ok=True)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("game_directory", type=Path, help="Blazor CnCNet Game directory")
    game = parser.parse_args().game_directory.resolve()
    catalog = game / "INI" / "Missions.ini"
    original = catalog.read_bytes()
    edited = catalog_bytes(original)
    assets = {game / "RenderAssets" / DEPTH_ATLAS.name: DEPTH_ATLAS.read_bytes()}
    for scene in SCENES:
        name, shader = scene[2], scene[-1]
        assets[game / MISSION_DIRECTORY / f"Oreo-{name}-Lighting-Campaign.map"] = scenario_bytes(scene)
        assets[game / "RenderFilters" / shader] = (EXAMPLES / shader).read_bytes()
    for path, data in assets.items():
        if path.exists():
            print(f"Existing file kept: {path.relative_to(game)}")
        else:
            install(data, path)
            print(f"Added: {path.relative_to(game)}")
    if edited != original:
        backup = catalog.with_name("Missions.before-oreo-lighting.ini")
        if not backup.exists():
            install(original, backup)
        with NamedTemporaryFile(dir=catalog.parent, prefix="Missions.", delete=False) as handle:
            stage = Path(handle.name)
            handle.write(edited)
        try:
            if catalog.read_bytes() != original:
                raise RuntimeError("Mission list changed during installation")
            os.replace(stage, catalog)
        finally:
            stage.unlink(missing_ok=True)
    print(f"Campaign entries: {catalog}")


if __name__ == "__main__":
    main()
