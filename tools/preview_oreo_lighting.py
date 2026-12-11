"""Launch an Oreo dynamic lighting preview with an isolated, muted profile."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

EXAMPLES = Path(__file__).resolve().parents[1] / "examples" / "oreo-lighting"
SCENES = {
    "allied": ("Oreo-Allied-Blast-Replay.map", "allied-blast-replay.wgsl", 0, 9, 1620, 1030),
    "soviet": ("Oreo-Soviet-Lighting-Test.map", "soviet-lighting.wgsl", 8, 6, 2010, 1270),
    "yuri": ("Oreo-Yuri-Lighting-Test.map", "yuri-lighting.wgsl", 9, 8, 2010, 1270),
}


def prepare(profile, scene, assets, hour):
    map_name, shader, side, opponent, width, height = SCENES[scene]
    filters = profile / "RenderFilters"
    filters.mkdir()
    (filters / shader).write_bytes((EXAMPLES / shader).read_bytes())
    (profile / "spawnmap.ini").write_bytes((EXAMPLES / map_name).read_bytes())
    (profile / "config.toml").write_text(
        f'[paths]\nra2_dir = {json.dumps(assets.as_posix(), ensure_ascii=False)}\n'
        'settings_dir = "."\n',
        encoding="utf-8",
    )
    (profile / "oreo-render-preset.json").write_text(
        json.dumps({
            "water": 0, "cloud": 0, "water_speed": 1, "cloud_speed": 1,
            "wgsl_filter": shader, "wgsl_values": {"hour": hour, "blast": 1, "glare": 1},
        }),
        encoding="utf-8",
    )
    (profile / "spawn.ini").write_text(
        f"""[Settings]
Name=Oreo Lighting
Scenario=spawnmap.ini
PlayerCount=1
AIPlayers=1
Side={side}
Color=0
Seed=305419896
GameSpeed=2
Host=Yes
SpecialHouseIsAlly=No
ShortGame=No
Superweapons=Yes
Bases=No
Crates=No
FogOfWar=No
Credits=0
UnitCount=0
TechLevel=1
[HouseHandicaps]
Multi2=2
[HouseCountries]
Multi2={opponent}
[HouseColors]
Multi2=1
[SpawnLocations]
Multi1=0
Multi2=1
""",
        encoding="ascii",
    )
    (profile / "VERA.INI").write_text(
        f"""[VERA]
Language=zh-CN
SkipIntro=yes
GraphicsAPI=Vulkan
GameResolution={width}x{height}
FullScreen=no
Zoom=100
[Video]
ScreenWidth={width}
ScreenHeight={height}
[Intro]
Play=no
[Audio]
SoundVolume=0
VoiceVolume=0
ScoreVolume=0
InGameMusic=no
""",
        encoding="ascii",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scene", choices=SCENES)
    parser.add_argument("--game", required=True, type=Path, help="Built Oreo executable")
    parser.add_argument("--assets", required=True, type=Path, help="Game-data directory")
    parser.add_argument("--hour", type=float, default=8.5, help="Initial solar hour (0–24)")
    options = parser.parse_args()
    game, assets = options.game.resolve(), options.assets.resolve()
    if not game.is_file():
        parser.error(f"Game executable not found: {game}")
    if not assets.is_dir():
        parser.error(f"Game-data directory not found: {assets}")
    if not 0 <= options.hour <= 24:
        parser.error("--hour must be between 0 and 24")

    profile = Path(tempfile.mkdtemp(prefix="oreo-lighting-"))
    prepare(profile, options.scene, assets, options.hour)
    print(f"Oreo lighting preview profile: {profile}", flush=True)
    env = dict(os.environ)
    env.pop("VERA20K_RESHADE_WGSL", None)
    env["VERA20K_GRAPHICS_API"] = "vulkan"
    return subprocess.run([str(game), "-SPAWN", "-WIN"], cwd=profile, env=env).returncode


if __name__ == "__main__":
    raise SystemExit(main())
