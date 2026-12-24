"""Restore optional developer files from an Oreo release or a local download."""
from __future__ import annotations

import argparse
import hashlib
from io import BytesIO
from pathlib import Path
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[1]
BASE = 'https://github.com/ppap11404/Oreo/releases/download/oreo-dev-assets-617ea0e8/'
ASSETS = {
    'depth': ('BuildingDepth.zip', '58b9b156929621023a6a9c3ac1c23c8816a24f099fcb94c8a848749f0e81e3ca'),
    'extras': ('Oreo-DevExtras.zip', 'a11a9e0f38b4d717d54ac6caf9b6de17ff5f2a85cb3fd8bcf72bab46af89099f'),
}


def restore(root: Path, name: str, archive: bytes) -> int:
    filename, digest = ASSETS[name]
    if hashlib.sha256(archive).hexdigest() != digest:
        raise ValueError(f'{filename} did not match its release checksum')
    if name == 'depth':
        files = {'RenderAssets/BuildingDepth.zip': archive}
    else:
        with zipfile.ZipFile(BytesIO(archive)) as package:
            # The original snapshot also included these two scripts. CI uses the
            # current tracked versions even in a checkout without the optional maps.
            tracked = {"tools/run_test_map.py", "tools/tests/test_test_map.py"}
            files = {p: package.read(p) for p in package.namelist() if p not in tracked}
    pending = {}
    root = root.resolve()
    for path, data in files.items():
        target = root / path
        if target.resolve() != target or not target.is_relative_to(root):
            raise ValueError(f'Unsafe destination {path}')
        if target.exists():
            if target.read_bytes() != data:
                raise FileExistsError(f'Local copy differs, refusing to overwrite {path}')
        else:
            pending[target] = data
    for target, data in pending.items():
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open('xb') as stream:
            stream.write(data)
    return len(pending)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('package', choices=[*ASSETS, 'all'])
    parser.add_argument('--from-dir', type=Path, help='Read downloaded ZIP files from this directory')
    args = parser.parse_args()
    for name in ASSETS if args.package == 'all' else [args.package]:
        filename, _ = ASSETS[name]
        if args.from_dir is not None:
            data = (args.from_dir / filename).read_bytes()
        else:
            with urllib.request.urlopen(BASE + filename, timeout=90) as response:
                data = response.read()
        count = restore(ROOT, name, data)
        print(f'{filename} restored {count} files')


if __name__ == '__main__':
    main()
