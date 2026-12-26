"""Run the standalone Engine Kit's offline lockstep checks (Windows, Python 3.10+)."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def game_data(config):
    source = config.read_text(encoding="utf-8-sig")
    if sys.version_info >= (3, 11):
        import tomllib
        value = tomllib.loads(source)["paths"]["ra2_dir"]
    else:
        # The shipped config uses a JSON-compatible basic string, also valid TOML.
        section, value = None, None
        for line in source.splitlines():
            line = line.strip()
            if line.startswith("["):
                section = line
            key, _, raw = line.partition("=")
            if section == "[paths]" and key.strip() == "ra2_dir":
                value = json.loads(raw)
                break
    if not isinstance(value, str) or not value.strip():
        raise ValueError("Missing [paths] ra2_dir in config.toml")
    base = Path(value)
    if not base.is_absolute() or not base.is_dir():
        raise ValueError("Set ra2_dir in config.toml to an existing absolute game data path")
    return base


def run(game, data):
    tool = Path(__file__).resolve().parent
    exe = game / "Oreo.exe"
    if not exe.is_file():
        raise ValueError(f"Cannot find {exe}")
    out = game / "StudioOutput"
    out.mkdir(exist_ok=True)
    dest = Path(tempfile.mkdtemp(prefix="Network-", dir=out))
    env = os.environ.copy()
    for key in ("RA2_DIR", "RA2_QUICKPLAY", "VERA20K_REQUIRE_RETAIL_ASSETS",
                "OREO_STUDIO_PREVIEW", "OREO_STUDIO_PROBE"):
        env.pop(key, None)
    env["PYTHONIOENCODING"] = "utf-8"
    cases = [
        ("ui", "equal", ["--frames", "1650", "--hud-clicks"]),
        ("host-first", "rejected", ["--frames", "100", "--gameplay", "--mismatch",
                                    "--start-gap-ms", "2100"]),
        ("guest-first", "rejected", ["--frames", "100", "--gameplay", "--mismatch",
                                     "--guest-first", "--start-gap-ms", "2300"]),
    ]
    print(dest, flush=True)
    checks = {}
    for name, expected, options in cases:
        print(f"{name}   expected {expected}", flush=True)
        work = dest / name
        command = [sys.executable, "-B", str(tool / "lua_sync.py"), "stress",
                   "--exe", str(exe), "--data", str(data), "--map", str(tool / "SyncCheck.map"),
                   "--out", str(work), "--seed", "1215", "--timeout",
                   "240" if expected == "equal" else "60", *options]
        rc = subprocess.run(command, env=env, cwd=game).returncode
        reports = list(work.glob("sync-*/report.json"))
        found = json.loads(reports[0].read_bytes()) if len(reports) == 1 else {}
        ok = rc == 0 and found.get("status") == expected
        checks[name] = dict(ok=ok, status=found.get("status"), exit_code=rc, expected=expected,
                            report=reports[0].relative_to(dest).as_posix() if len(reports) == 1 else None)
        print("  PASS" if ok else "  FAIL", flush=True)
    passed = all(c["ok"] for c in checks.values())
    report = dest / "report.json"
    report.write_text(json.dumps(dict(ok=passed, cases=checks), indent=2), encoding="utf8")
    print("PASS" if passed else "FAIL", report, flush=True)
    return 0 if passed else 1


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--game", type=Path, default=Path.cwd())
    args = cli.parse_args()
    if sys.version_info < (3, 10) or sys.platform != "win32":
        cli.error("Use Windows with Python 3.10 or newer.")
    try:
        game = args.game.resolve()
        return run(game, game_data(game / "config.toml"))
    except (OSError, TypeError, KeyError, ValueError) as exc:
        print(f"Cannot finish the offline test: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
