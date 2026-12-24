"""Bake the standing SHP geometry from YR Building Depth P5 into Oreo's ORD v1 atlas."""
import argparse
import csv
import hashlib
import io
import json
from pathlib import Path
from zipfile import ZipFile

import numpy as np
from PIL import Image

import bake_live_atlas as atlas
from depth_inputs import normalize, slope


def decode(pack, root, frame):
    """Decode and verify the little-endian Q6 samples, not a preview or locked D16."""
    def load(folder, rows):
        path = f"{root}/{folder}/{frame['name']}.png"
        with Image.open(io.BytesIO(pack.read(path))) as image:
            if image.size != (w, h * rows) or image.mode not in ('I;16', 'I'):
                raise ValueError(f"Unexpected depth plane: {path}")
            return np.asarray(image, dtype='<u2').reshape(rows, h, w)

    _, _, w, h = frame['rect']
    count = frame['planes']
    planes = load('front', 1)
    if count > 1:
        planes = np.concatenate((planes, load('volume', count - 1)))
    if hashlib.sha256(planes.astype('<u2').tobytes()).hexdigest() != frame['sha256']:
        raise ValueError(f"Depth checksum mismatch: {root}/{frame['name']}")
    return planes


def standing_layers(meta):
    """ORD has one fixed pose per type. Don't blend production, damage or water into it."""
    frames = {(f['sheet'], f['index']): f for f in meta['frames'] if 'sheet' in f}
    slots = ['Body', 'IdleAnim', 'IdleAnimTwo', 'ActiveAnim', 'ActiveAnimTwo',
             'ActiveAnimThree', 'ActiveAnimFour', 'SuperAnim']
    if meta['id'] == 'NATBNK':
        slots = ['SpecialAnim']  # The body itself is just the ground plate.
    for slot in slots:
        layer = meta['bindings'].get(slot)
        if layer is None or layer['kind'] in ('ground', 'water'):
            continue
        sheet = layer['sheet']
        frame = frames[sheet, layer.get('start', 0)]
        x, y = frame['rect'][:2]
        sx, sy = meta['sheets'][sheet]['shift']
        yield frame, x + sx, y + sy


def volume(layers, anchor):
    """Reproject each separate solid interval into the existing 2 px XY shadow grid."""
    points = []
    for planes, left, top in layers:
        if len(planes) == 1:
            continue
        for near, far in zip(planes[::2], planes[1::2]):
            j, i = np.nonzero(near)
            a, b = near[j, i].astype(float), far[j, i].astype(float)
            if np.any(b > a):
                raise ValueError("Inverted depth interval")
            # A missing back sample is a point, never a column down to the floor.
            b = np.where(b == 0, a, b)
            first = np.floor(b / 64 - anchor[1]).astype(int)
            last = np.floor(a / 64 - anchor[1]).astype(int)
            count = last - first + 1
            ids = np.repeat(np.arange(len(j)), count)
            y = np.arange(len(ids)) + (first + count - np.cumsum(count))[ids]
            x = (left + i[ids] - anchor[0]) // 2
            row = top + j[ids] + .5
            low = (np.maximum(b[ids] / 64, y + anchor[1]) - row) / atlas.CE
            high = (np.minimum(a[ids] / 64, y + anchor[1] + 1) - row) / atlas.CE
            keep = high > 0
            points.append((x[keep], y[keep], low[keep], high[keep]))

    if not points or not any(len(p[0]) for p in points):
        return np.array([[[255, 255, 0, 0]]], np.uint8), [0, 0], 0
    x, y, low, high = (np.concatenate(column) for column in zip(*points))
    ox, oy = x.min(), y.min()
    shape = (y.max() - oy + 1, x.max() - ox + 1)
    field = np.empty((*shape, 2), dtype='<u2')
    field[:] = (65535, 0)
    coord = (y - oy, x - ox)
    np.minimum.at(field[:, :, 0], coord, np.floor(low).clip(0, 65534).astype(np.uint16))
    np.maximum.at(field[:, :, 1], coord, np.ceil(high).clip(1, 65534).astype(np.uint16))
    return field.view(np.uint8), [2 * ox, 2 * oy], int(field[:, :, 1].max())


def surface(codes, left, top, original, entry, meta):
    y, x = np.indices(codes.shape)
    v = top + y + .5
    g = codes / 64.
    height = np.rint((g - v) / atlas.CE).clip(0, 1023).astype(np.uint32)
    # Camera depth is the projection of (u, 2g, H) onto (0, cos30, sin30).
    d = np.where(codes != 0, (2 * g - .5 * v) / atlas.CE, np.nan)
    normal = normalize(np.stack([-slope(d, 1), slope(d, 0), np.ones_like(d)], axis=-1))
    normal = normalize(.65 * normal + .35 * np.array([0., .36, .93]))
    material = np.ones(codes.shape, dtype=np.uint32)
    # P5 contains geometry only. Transfer authored materials in reference coordinates.
    if 'reference' in meta:
        dx, dy = meta['reference']['offset']
        rx, ry = x + left + dx, y + top + dy
        def read(key):
            with Image.open(io.BytesIO(original.read(entry['files'][key]))) as image:
                return np.asarray(image)
        ids = read('material_index')
        valid = (rx >= 0) & (rx < ids.shape[1]) & (ry >= 0) & (ry < ids.shape[0])
        material[valid] = ids[ry[valid], rx[valid]] // 85 + 1
        # Preserve the hand-calibrated weather-control spheres.
        sphere = material == 3
        if sphere.any():
            normal[sphere] = read('front_normal')[ry[sphere], rx[sphere], :3] / 127.5 - 1
    nx, ny, nz = np.moveaxis(np.rint((normal + 1) * 31.5).clip(0, 63).astype(np.uint32), 2, 0)
    word = nx | ny << 6 | nz << 12 | height << 18 | material << 28
    return np.where(codes != 0, word, 0).astype('<u4').view(np.uint8).reshape(*codes.shape, 4)


def bake(pack, path, registered, original, entry):
    meta = json.loads(pack.read(path))
    root = path.rsplit('/', 1)[0]
    layers = [(decode(pack, root, f), x, y) for f, x, y in standing_layers(meta)]
    left = min(x for _, x, y in layers)
    top = min(y for _, x, y in layers)
    right = max(x + p.shape[2] for p, x, y in layers)
    bottom = max(y + p.shape[1] for p, x, y in layers)
    codes = np.zeros((bottom - top, right - left), dtype=np.uint16)
    for p, x, y in layers:
        patch = codes[y-top:y-top+p.shape[1], x-left:x-left+p.shape[2]]
        np.maximum(patch, p[0], out=patch)
    if not codes.any():
        raise ValueError(f"Empty geometry: {path}")

    anchor = np.array(meta.get('anchor') or registered)
    # Keep the source's local origin (including the shipyards' special anchor).
    # The live renderer supplies the actual cropped body origin, not the canvas center.
    body = None
    if 'Body' in meta['bindings']:
        sheet = meta['bindings']['Body']['sheet']
        rect = next(f['rect'] for f in meta['frames'] if f['sheet'] == sheet and f['index'] == 0)
        body = np.array(rect[:2]) + meta['sheets'][sheet]['shift'] - anchor
    else:
        # NAMISL has no body sprite. Use the SuperAnim canvas at the back cell.
        anchor = np.array(registered) - [0, 30]
    front = surface(codes, left, top, original, entry, meta)
    field, origin, height = volume(layers, anchor)
    return front, field, np.array([left, top]) - anchor, origin, height, body


def build(source, original, dest, overrides=None):
    items = []
    with ZipFile(source) as pack, ZipFile(original) as legacy:
        index = json.loads(pack.read('index.json'))
        if index['format'] != 'P5' or index['projection'] != 'orthographic-30':
            raise ValueError("Expected P5 orthographic-30 depth pack")
        entries = index['buildings'] | index['supplement']
        old = json.loads(legacy.read('index.json'))['buildings']
        if entries.keys() - old.keys():
            raise ValueError("Missing original materials for new building IDs")
        rows = csv.DictReader(io.StringIO(pack.read('placement.csv').decode('utf-8-sig')))
        registered = {r['id']: [int(r['anchorX']), int(r['anchorY'])] for r in rows}
        for key, entry in sorted(old.items()):
            if key in entries:
                data = bake(pack, entries[key]['path'], registered[key], legacy, entry)
                if overrides:
                    atlas.write_building(overrides, key, data)
            else:
                data = atlas.bake(legacy.read, entry)
            items.append((key, *data))
    dest.mkdir(exist_ok=True, parents=True)
    atlas.write_atlas(items, dest, "bake_p5.py", "YR Building Depth P5 + BuildingDepth.zip")
    print(f"{len(entries)} P5, {len(old)-len(entries)} retained")


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("--original", type=Path, default=atlas.ROOT / 'RenderAssets/BuildingDepth.zip')
    parser.add_argument("--dest", type=Path, default=atlas.ROOT / 'src/render')
    parser.add_argument("--overrides", type=Path, help="Also write individual ORD v1 PNGs")
    args = parser.parse_args()
    build(args.source, args.original, args.dest, args.overrides)
