"""Build GPU lookup textures from the indexed depth pack. All geometry is object-local."""
import argparse
import io
import json
import math
import re
from tempfile import NamedTemporaryFile
from pathlib import Path
from zipfile import ZipFile

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
WIDTH = 4096
CE = np.sqrt(.75)
EXTERNAL_HEADER_ROWS = 11


def bake(read_source, entry):
    def read(role):
        return np.asarray(Image.open(io.BytesIO(read_source(entry["files"][role]))))
    meta = json.loads(read_source(entry["files"]["depth_metadata"]))
    projection = meta["projection"]
    front = projection["front"]
    scale = front["pixels_per_unit"]
    floor = projection["ground_z_estimate"]
    alignment = entry["alignment"]
    from_body = alignment["kind"] == "shp_canvas"
    anchor = np.array(alignment.get("map_anchor_offset_px", [0, 0]))
    body_rect = meta["source"].get("rect", [0, 0])[:2] if from_body else None
    origin = np.array(front["origin_px"])
    normals = read("front_normal")
    material = read("material_index").astype(np.uint32) // 85 + 1
    code = read("front_depth").astype(float)
    near, far = front["bounds"]
    depth = np.where(code>0, near + (code-1)*(far-near)/65534, floor)
    yy = np.arange(len(code))[:,None]+.5
    height = np.clip(np.rint((origin[1]-yy)*CE + (.5*depth-floor)*scale), 0, 1023).astype(np.uint32)
    nx,ny,nz=np.moveaxis(np.rint(normals[:,:,:3]*(63./255)).astype(np.uint32),2,0)
    mask=normals[:,:,3]>0
    bits=np.where(mask, nx | ny<<6 | nz<<12 | height<<18 | material<<28, 0).astype("<u4")
    ys,xs=np.nonzero(mask)
    crop=np.array([xs.min(),ys.min()])
    surface=bits[ys.min():ys.max()+1,xs.min():xs.max()+1].copy().view(np.uint8).reshape(np.ptp(ys)+1,np.ptp(xs)+1,4)

    side=projection["side"]
    east,west=read("east_depth")[::2,::2],read("west_depth")[::2,::2]
    r,c=np.nonzero((east>0)&(west>0))
    lo,hi=side["x_bounds"]
    xmin=hi-(west[r,c].astype(float)-1)*(hi-lo)/65534
    xmax=lo+(east[r,c].astype(float)-1)*(hi-lo)/65534
    n=max(8,math.ceil(np.max(np.abs(xmax-xmin))*scale))
    x=(xmin[:,None]+(xmax-xmin)[:,None]*np.linspace(0,1,n))*scale
    y=(side["u_min"]+(2*c[:,None]+.5)*side["units_per_pixel"])*scale
    h=(side["z_max"]-(2*r[:,None]+.5)*side["units_per_pixel"]-floor)*scale
    px=np.floor((anchor[0]+origin[0]+(x+y)/np.sqrt(2))/2).astype(int)
    py=np.floor((2*(anchor[1]+origin[1]-scale*CE*floor)+(x-y)/np.sqrt(2))/2).astype(int)
    ox,oy=px.min(),py.min()
    field=np.zeros((py.max()-oy+1,px.max()-ox+1,4),np.uint8)
    # Each texel stores min/max occluder height at a 2px ground pitch.
    low=np.full(field.shape[:2],65535,dtype=np.uint16)
    high=np.zeros_like(low)
    heights=np.clip(np.rint(np.broadcast_to(h,x.shape)),0,65534).astype(np.uint16)
    active=heights>0
    coord=py[active]-oy,px[active]-ox
    np.minimum.at(low,coord,heights[active])
    np.maximum.at(high,coord,heights[active])
    field[:,:,0]=low&255
    field[:,:,1]=low>>8
    field[:,:,2]=high&255
    field[:,:,3]=high>>8
    return surface, field, anchor+crop, [2*ox,2*oy], int(high.max()), body_rect


def build(source, dest):
    with ZipFile(source) as archive:
        for key, entry in sorted(json.loads(archive.read("index.json"))["buildings"].items()):
            write_building(dest, key, bake(archive.read, entry))


def encode_pair(values):
    a, b = map(int, values)
    if not (0 <= a <= 65535 and 0 <= b <= 65535):
        raise ValueError("Geometry offsets and dimensions must fit the 16-bit texture header")
    return [a & 255, a >> 8, b & 255, b >> 8]


def headers(surface, field, offset, field_origin, top, surface_pos, field_pos, use_rect=False):
    return [encode_pair(values) for values in [
        np.array(offset) + 32768, surface_pos, surface.shape[:2][::-1],
        np.array(field_origin) + 32768, field_pos, field.shape[:2][::-1],
        (top, int(use_rect)),
    ]]


def render_bounds(surface, field, offset, field_origin):
    vx, vy = field_origin
    fh, fw = field.shape[:2]
    sx, sy = offset
    sh, sw = surface.shape[:2]
    return list(map(int, [
        min(sx, vx - 435), min(sy, vy // 2 - 170),
        max(sx + sw, vx + 2 * fw + 435), max(sy + sh, vy // 2 + fh + 170),
    ]))


def export_building(source, dest, building_id, source_id):
    if source.is_dir():
        entry = {
            "alignment": {"kind": "shp_canvas"},
            "files": {
                "depth_metadata": "depth.json",
                "front_depth": f"{source_id}-front.png",
                "east_depth": f"{source_id}-east.png",
                "west_depth": f"{source_id}-west.png",
                "front_normal": f"{source_id}-normal.png",
                "material_index": f"{source_id}-material.png",
            },
        }
        data = bake(lambda filename: (source / filename).read_bytes(), entry)
    else:
        with ZipFile(source) as archive:
            entry = json.loads(archive.read("index.json"))["buildings"][source_id]
            data = bake(archive.read, entry)
    return write_building(dest, building_id, data)


def write_building(dest, building_id, data):
    if not re.fullmatch(r"[A-Z0-9_-]+", building_id):
        raise ValueError("Invalid building ID")
    surface, field, offset, field_origin, top, body = data
    sh, sw = surface.shape[:2]
    fh, fw = field.shape[:2]
    field_y = EXTERNAL_HEADER_ROWS + sh
    if max(sw, fw, field_y + fh) > WIDTH:
        raise ValueError(f"{building_id} exceeds the {WIDTH}px geometry texture limit")
    patch = np.zeros((field_y + fh, max(sw, fw), 4), np.uint8)
    patch[EXTERNAL_HEADER_ROWS:field_y, :sw] = surface
    patch[field_y:, :fw] = field
    patch[:7, 0] = headers(
        surface, field, offset, field_origin, top,
        (0, EXTERNAL_HEADER_ROWS), (0, field_y), body is not None,
    )
    patch[7, 0] = [ord("O"), ord("R"), ord("D"), 1]
    if body is not None:
        patch[8, 0] = encode_pair(np.array(body) + 32768)
    bounds = np.array(render_bounds(surface, field, offset, field_origin)) + 32768
    patch[9, 0] = encode_pair(bounds[:2])
    patch[10, 0] = encode_pair(bounds[2:])
    dest.mkdir(parents=True, exist_ok=True)
    output = dest / f"{building_id}.png"
    with NamedTemporaryFile(dir=dest, suffix=".tmp", delete=False) as file:
        temporary = Path(file.name)
    try:
        Image.fromarray(patch).save(temporary, format="PNG")
        temporary.replace(output)
    finally:
        temporary.unlink(missing_ok=True)
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, nargs="?", default=ROOT / "RenderAssets/BuildingDepth.zip")
    parser.add_argument("dest", type=Path, nargs="?")
    parser.add_argument("--building", help="export one drop-in PNG named after this Rules building ID")
    parser.add_argument("--source-id", help="entry in the depth ZIP or filename prefix in the source folder")
    args = parser.parse_args()
    if args.building:
        building = args.building.upper()
        if not re.fullmatch(r"[A-Z0-9_-]+", building):
            parser.error("invalid building ID")
        source_id = args.source_id or building
        if not re.fullmatch(r"[A-Za-z0-9_-]+", source_id):
            parser.error("invalid source ID")
        print(export_building(args.source, args.dest or Path("RenderAssets/BuildingDepth"), building, source_id))
    elif args.source_id:
        parser.error("--source-id requires --building")
    else:
        build(args.source, args.dest or ROOT / "RenderAssets/BuildingDepth")
