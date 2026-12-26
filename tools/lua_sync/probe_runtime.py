"""Own two stable game installations. Only the evidence directory changes per run."""
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat

ROLES = ("Host", "Guest")
MARKER = ".oreo-sync-probe"
OWNER = b"Oreo Lua sync test v1\n"
ASSETS = ("RenderAssets", "RenderFilters", "languages", "dxcompiler.dll")
KEEP = {"Oreo.exe", MARKER, *ASSETS}


def workspace(game):
    project = Path(__file__).resolve().parents[2]
    return project.parent if (project / "Cargo.toml").is_file() else game


def check_plain(path):
    info = path.lstat()
    if (stat.S_ISLNK(info.st_mode)
            or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
            or stat.S_ISREG(info.st_mode) and info.st_nlink != 1):
        raise ValueError(f"refusing linked test path: {path}")


def check_idle(work):
    if not work.exists():
        return
    check_plain(work)
    files = {p.name for p in work.iterdir()}
    if not files:
        return
    marker = work / MARKER
    if MARKER not in files or files - KEEP:
        raise ValueError(f"unowned or unfinished test directory: {work}")
    for p in work.rglob("*"):
        check_plain(p)
    if marker.read_bytes() != OWNER:
        raise ValueError(f"unowned test directory: {work}")
    exe = work / "Oreo.exe"
    if exe.exists():
        # Windows denies write access to an image that is still in use.
        with exe.open("r+b"):
            pass


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


@contextmanager
def installations(runtime, source, archive):
    runtime.mkdir(parents=True, exist_ok=True)
    check_plain(runtime)
    runtime = runtime.resolve()
    dirs = [runtime / name for name in ROLES]
    if any(archive.resolve().is_relative_to(p) or source.is_relative_to(p) for p in dirs):
        raise ValueError("keep the source game and reports outside the two test installations")
    # Serialize setup, both clients and archiving. The engine separately locks
    # its own marker until all exit writes finish.
    lock = runtime / ".oreo-sync-run"
    if lock.exists():
        check_plain(lock)
    with lock.open("a+b") as guard:
        if os.name == "nt":
            import msvcrt
            guard.seek(0)
            msvcrt.locking(guard.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(guard, fcntl.LOCK_EX | fcntl.LOCK_NB)
        for work in dirs:
            check_idle(work)
        engine = sha256(source)
        for work in dirs:
            work.mkdir(exist_ok=True)
            marker = work / MARKER
            if not marker.exists():
                marker.write_bytes(OWNER)
            exe = work / "Oreo.exe"
            if not exe.exists() or sha256(exe) != engine:
                shutil.copyfile(source, exe)
                if sha256(exe) != engine:
                    raise ValueError("engine changed during staging")
            for name in ASSETS:
                path = source.parent / name
                if path.is_dir():
                    shutil.copytree(path, work / name, dirs_exist_ok=True)
                elif path.is_file():
                    shutil.copyfile(path, work / name)
        (archive / "runtime.json").write_text(json.dumps({
            "sha256": engine, "clients": [str(w / "Oreo.exe") for w in dirs],
        }, indent=2), encoding="utf8")
        try:
            yield dirs
        finally:
            for work in dirs:
                dest = archive / work.name.lower()
                dest.mkdir()
                for path in list(work.iterdir()):
                    if path.name not in KEEP:
                        check_plain(path)
                        shutil.move(path, dest / path.name)
