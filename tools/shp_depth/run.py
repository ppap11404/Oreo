"""Generate front, east and west 16-bit depth maps from a layered SHP recipe."""
import argparse
import configparser
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from PIL import Image
from source import asset, compose

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def wsl_path(path):
    path = path.resolve()
    return "/mnt/"+path.drive[0].lower()+"/"+"/".join(path.parts[1:])


def prepare(recipe, assets, workspace):
    sprite, source = compose(assets,recipe)
    if recipe.get("art"):
        raw = asset(assets,recipe["art"])
        art = configparser.ConfigParser(strict=False,interpolation=None,allow_no_value=True,inline_comment_prefixes=(";",))
        art.read_string(raw.decode("latin1"))
        section = art[recipe["id"]]
        source["art"] = dict(source=recipe["art"],sha256=hashlib.sha256(raw).hexdigest(),
                             superanim=section.get("superanim"),foundation=section.get("foundation"))
    ref = sprite.crop(sprite.getbbox())
    # Transparent padding survives preprocessing. Preserve the SHP palette and geometry, including gaps.
    r = 512/max(ref.size)
    ref = ref.resize(tuple(max(1,round(n*r)) for n in ref.size),Image.Resampling.NEAREST)
    packed = Image.new("RGBA",(640,640))
    packed.alpha_composite(ref,((640-ref.width)//2,(640-ref.height)//2))
    version = hashlib.sha256((HERE/"infer.py").read_bytes()+packed.tobytes()+str(recipe["seed"]).encode()).hexdigest()
    job = workspace/"cache/shp-depth"/version[:20]
    job.mkdir(parents=True,exist_ok=True)
    tmp = job/f"reference-{os.getpid()}.png"
    packed.save(tmp)
    tmp.replace(job/"reference.png")
    return sprite,source,job


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--recipe",type=Path,default=HERE/"weather.json")
    parser.add_argument("--assets",type=Path,default=ROOT/"vera20k-game-data")
    parser.add_argument("--output",type=Path)
    parser.add_argument("--workspace", type=Path, default=ROOT)
    parser.add_argument("--stage",choices=["all","prepare","verify"],default="all")
    parser.add_argument("--distro",default="GPT-Ubuntu")
    parser.add_argument("--linux-python",default="/opt/miniforge3/envs/trellis2/bin/python")
    parser.add_argument("--blender",type=Path,default=ROOT/"blender5.3/blender.exe")
    args = parser.parse_args()
    recipe = json.loads(args.recipe.read_text(encoding="utf8"))
    name = recipe["id"]
    if not re.fullmatch(r"[A-Za-z0-9_-]+",name):
        raise ValueError("Use a filename-safe building ID")
    out = (args.output or ROOT/"results"/(name.lower()+"-shp-depth")).resolve()
    if args.stage=="verify":
        from deliver import verify
        print(json.dumps(verify(out),indent=2))
        return
    sprite,source,job = prepare(recipe,args.assets,args.workspace.resolve())
    print("Geometry cache:",job,flush=True)
    if args.stage=="prepare":
        return
    if not (job/"mesh.npz").is_file():
        subprocess.run(["wsl.exe","-d",args.distro,"--","env",f"OREO_DEPTH_WORKSPACE={wsl_path(args.workspace)}",
                        args.linux_python,wsl_path(HERE/"infer.py"),
                        wsl_path(job),str(recipe["seed"])],check=True)
    from align import fit
    from deliver import publish
    with tempfile.TemporaryDirectory(dir=job) as stage:
        work = Path(stage)
        sprite.save(work/"source.png")
        pose = fit(sprite,job/"mesh.npz",recipe)
        params = dict(recipe=recipe,source=source,pose=pose,mesh=str(job/"mesh.npz"))
        (work/"inputs.json").write_text(json.dumps(params,indent=2),encoding="utf8")
        subprocess.run([str(args.blender),"-b","-noaudio","--python-exit-code","1","-P",str(HERE/"raster.py"),
                        "--",str(work)],check=True)
        publish(work,out)
    print("Output:",out)


if __name__=="__main__":
    main()
