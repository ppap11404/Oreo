"""Bridge a native SHP canvas or an indexed depth pack to Oreo's ORD v1 exporter."""
import argparse
import json
from pathlib import Path
import re
import shutil
import sys
from tempfile import TemporaryDirectory
from zipfile import BadZipFile, ZipFile

import numpy as np
from PIL import Image


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def safe_id(value):
    require(re.fullmatch(r"[a-zA-Z0-9_-]+", value), f"Invalid ID: {value!r}")
    return value


def check_texture(path):
    with path.open("rb") as stream:
        require(stream.read(26)[24:26] == bytes([8, 6]), "Expected 8-bit RGBA IHDR")
    with Image.open(path) as image:
        require(image.format == "PNG" and image.mode == "RGBA", "Expected RGBA8 PNG")
        require(11 < image.height <= 4096 and image.width <= 4096, "Invalid ORD size")
        image.load()
        require(image.getpixel((0, 7)) == (79, 82, 68, 1), "Missing ORD v1 marker")
        header = np.asarray(image)[:11, 0].copy().view("<u2").astype(int)
        regions = []
        for row in (1, 4):
            x, y = header[row]
            w, h = header[row + 1]
            require(w > 0 and h > 0 and y >= 11 and x+w <= image.width and y+h <= image.height,
                    f"Invalid ORD rectangle at row {row}")
            regions.append(np.asarray(image.crop((x, y, x+w, y+h))))
        require(tuple(header[1]) == (0, 11) and tuple(header[4]) == (0, 11 + header[2, 1]),
                "Bad ORD v1 patch layout")
        labels = regions[0][:, :, 3] >> 4
        require(labels.any() and labels.max() <= 3, "Invalid material IDs or empty surface")
        low, high = np.moveaxis(regions[1].copy().view("<u2"), -1, 0)
        require(high.any() and not np.any((high > 0) & (low > high)), "Invalid occlusion heights")
        require(header[6, 0] == high.max() and header[6, 1] in (0, 1), "Bad height or anchor mode")
        require(np.all(header[9] < header[10]), "Empty render bounds")
        return dict(size=list(image.size), surface_pixels=int(np.count_nonzero(labels)),
                    material_pixels=np.bincount(labels.ravel(), minlength=4)[1:].tolist(),
                    occluder_pixels=int(np.count_nonzero(high)), top=int(high.max()),
                    anchor="shp_canvas" if header[6, 1] else "rendered_sprite_crop",
                    surface_offset=(header[0]-32768).tolist(),
                    body_origin=(header[8]-32768).tolist() if header[6, 1] else None)


def prepare_folder(args, stage):
    from source import compose
    from deliver import verify
    from depth_inputs import surface

    meta = json.loads((args.source / "depth.json").read_text(encoding="utf-8-sig"))
    prefix = safe_id(args.source_id or meta["id"])
    projection = meta["projection"]
    front = projection["front"]
    require(front.get("elevation_deg", 30) == 30, "ORD v1 uses a 30-degree viewing angle")
    require(front["pixels_per_unit"] > 0 and projection["side"]["units_per_pixel"] > 0,
            "Invalid projection scale")
    # Stage under a neutral name so the legacy GAWEAT crop-specific code cannot run on a full SHP.
    for suffix in ("front", "east", "west", "source", "front-mask", "normal", "material"):
        file = args.source / f"{prefix}-{suffix}.png"
        if file.is_file():
            shutil.copyfile(file, stage / f"BODY-{suffix}.png")
    source = meta.get("source", {})
    sprite_file = stage / "BODY-source.png"
    if args.recipe:
        recipe = json.loads(args.recipe.read_text(encoding="utf-8-sig"))
        sprite, source = compose(args.assets or args.root / "vera20k-game-data", recipe)
        if sprite_file.exists():
            with Image.open(sprite_file) as original:
                require(sprite.size == original.size and sprite.tobytes() == original.convert("RGBA").tobytes(),
                        "SHP frames and the depth reference differ")
        else:
            sprite.save(sprite_file)
    require(sprite_file.exists(), "Provide the native *-source.png or a matching --recipe")
    with Image.open(sprite_file) as image:
        require(image.mode == "RGBA" and list(image.size) == front["size"], "SHP canvas mismatch")
        rgba = np.array(image)
    mask_path = stage / "BODY-front-mask.png"
    if not mask_path.exists():
        with Image.open(stage / "BODY-front.png") as depth:
            require(depth.size == tuple(front["size"]), "Front size mismatch")
            confidence = np.where(rgba[..., 3] == 0, 0, np.where(np.asarray(depth) > 0, 255, 64))
        Image.fromarray(confidence.astype("uint8")).save(mask_path)
        print("No front mask. Nonzero depths treated as direct hits, extrapolation unknown.", file=sys.stderr)
    with Image.open(mask_path) as mask:
        require(mask.mode == "L" and mask.size == tuple(front["size"]), "Expected an L8 front mask")
    if args.anchor is None:
        if "rect" not in source and source.get("layers"):
            body = source["layers"][0]
            x, y, w, h = body["rect"]
            dx, dy = body.get("paste", [0, 0])
            source["rect"] = [x + dx, y + dy, w, h]
        require("rect" in source, "Missing body rect. Use the indexed ZIP or supply a measured --anchor X Y")
    # Validate the actual staged inputs, retaining available upstream hashes for the corresponding files.
    hashes = meta.get("sha256", {})
    checked = {}
    for suffix in ("front", "east", "west", "source", "front-mask"):
        name = f"{prefix}-{suffix}.png"
        if name in hashes and (args.source / name).is_file():
            checked[f"BODY-{suffix}.png"] = hashes[name]
    meta.update(id="BODY", source=source, sha256=checked)
    (stage / "depth.json").write_text(json.dumps(meta), encoding="utf8")
    quality = verify(stage)
    normal_path, material_path = stage / "BODY-normal.png", stage / "BODY-material.png"
    if args.rebuild_surface or not (normal_path.exists() and material_path.exists()):
        surface(stage, args.weather_spheres)
    with Image.open(normal_path) as normal, Image.open(material_path) as material:
        require(normal.mode == "RGBA" and material.mode == "L" and normal.size == material.size == tuple(front["size"]),
                "Normals must be RGBA8 and materials L8, both matching the SHP canvas")
        require(np.array_equal(np.asarray(normal)[..., 3] > 0, rgba[..., 3] > 0), "SHP and normal coverage differ")
        require(np.isin(np.asarray(material), [0, 85, 170]).all(), "Unknown material code")
    return quality


def cropped_pack(stage, offset):
    files = dict(front_depth="BODY-front.png", east_depth="BODY-east.png", west_depth="BODY-west.png",
                 front_normal="BODY-normal.png", material_index="BODY-material.png", depth_metadata="depth.json")
    entry = dict(files=files, alignment=dict(kind="rendered_sprite_crop", map_anchor_offset_px=offset))
    path = stage / "cropped.zip"
    with ZipFile(path, "w") as archive:
        archive.writestr("index.json", json.dumps({"buildings": {"BODY": entry}}))
        for name in files.values():
            archive.write(stage / name, name)
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="Depth directory, indexed ZIP or ORD PNG to inspect")
    parser.add_argument("--building", help="Output Rules ID")
    parser.add_argument("--out", type=Path, help="Destination directory")
    parser.add_argument("--source-id", help="Source filename prefix or ZIP entry")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--recipe", type=Path, help="Composite a matching SHP recipe")
    parser.add_argument("--assets", type=Path, help="Root for the recipe's SHP and palette")
    parser.add_argument("--anchor", nargs=2, type=int, metavar=("X", "Y"), help="Crop origin minus map anchor")
    parser.add_argument("--rebuild-surface", action="store_true", help="Regenerate both normal and material maps")
    parser.add_argument("--weather-spheres", action="store_true", help="Fit five spheres on original GAWETH canvas")
    args = parser.parse_args()
    if args.source.suffix.lower() == ".png" and args.source.is_file():
        if args.building or args.out:
            parser.error("An ORD PNG can only be inspected. To export, supply a depth folder or indexed ZIP.")
        print(json.dumps(check_texture(args.source)))
        return
    if not args.building or args.out is None:
        parser.error("Export requires --building and --out")
    building = safe_id(args.building).upper()
    if args.assets and not args.recipe:
        parser.error("--assets requires --recipe")
    if args.weather_spheres and args.anchor is not None:
        parser.error("--weather-spheres requires the original SHP canvas, not a crop")
    from bake_live_atlas import export_building
    args.out.mkdir(parents=True, exist_ok=True)
    target = args.out / f"{building}.png"
    with TemporaryDirectory(dir=args.out) as tmp:
        stage = Path(tmp)
        source = args.source
        quality = {}
        if source.is_dir():
            args.rebuild_surface |= args.weather_spheres
            quality = prepare_folder(args, stage)
            source = cropped_pack(stage, args.anchor) if args.anchor is not None else stage
            key = "BODY"
        else:
            if args.anchor or args.recipe or args.assets or args.rebuild_surface or args.weather_spheres:
                parser.error("ZIP inputs already contain their own alignment and surface maps")
            key = safe_id(args.source_id or building)
            with ZipFile(source) as archive:
                entry = json.loads(archive.read("index.json"))["buildings"][key]
                alignment = entry["alignment"]
                require(alignment["kind"] == "shp_canvas" or
                        (alignment["kind"] == "rendered_sprite_crop" and len(alignment["map_anchor_offset_px"]) == 2),
                        "Unknown alignment or missing anchor")
        candidate = export_building(source, stage / "output", building, key)
        metrics = check_texture(candidate)
        candidate.replace(target)
        print(json.dumps(dict(path=str(target), **metrics, **quality), ensure_ascii=False))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, KeyError, BadZipFile) as error:
        sys.exit(f"Export error: {error}")
