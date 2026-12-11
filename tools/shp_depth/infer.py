"""Geometry-only TRELLIS.2 inference with offline weights and reusable GPU pipeline."""
import argparse
import json
import os
import sys
import tempfile
from pathlib import Path

root = Path(os.environ.get("OREO_DEPTH_WORKSPACE", Path(__file__).resolve().parents[2]))
os.environ.update(HF_HOME=str(root/"cache/huggingface"), HF_HUB_OFFLINE="1",
                  TRANSFORMERS_OFFLINE="1", PYOPENGL_PLATFORM="egl", CUDA_HOME="/usr/local/cuda-12.8")
os.environ.setdefault("PYTORCH_CUDA_ALLOC_CONF","expandable_segments:True")
sys.path.insert(0,str(root/"sources/TRELLIS.2"))
import numpy as np
from PIL import Image
import torch
from huggingface_hub import hf_hub_download
from trellis2.pipelines import Trellis2ImageTo3DPipeline

repo = "microsoft/TRELLIS.2-4B"
config_path = Path(hf_hub_download(repo,"pipeline.json",local_files_only=True))
cfg = json.loads(config_path.read_text())
args = cfg["args"]
args["models"] = {k:(f"{repo}/{v}" if v.startswith("ckpts/") else v) for k,v in args["models"].items()
                  if "tex_slat" not in k}
args["image_cond_model"]["args"]["model_name"] = str(root/"models/dinov3")
args["rembg_model"]["args"]["model_name"] = str(root/"models/rmbg-2.0")
with tempfile.TemporaryDirectory() as folder:
    (Path(folder)/"pipeline.json").write_text(json.dumps(cfg))
    pipe = Trellis2ImageTo3DPipeline.from_pretrained(folder)
def infer(job, seed, resolution=1024, *, sampling=None, max_tokens=49152):
    image = pipe.preprocess_image(Image.open(job/"reference.png"))
    torch.manual_seed(seed)
    c512 = pipe.get_cond([image],512)
    sampler_params = sampling or {}
    coords = pipe.sample_sparse_structure(c512,32,1,sampler_params)
    if resolution == 512:
        latent = pipe.sample_shape_slat(c512,pipe.models["shape_slat_flow_model_512"],coords,sampler_params)
        res = resolution
    else:
        c1024 = pipe.get_cond([image],1024)
        latent,res = pipe.sample_shape_slat_cascade(c512,c1024,pipe.models["shape_slat_flow_model_512"],
            pipe.models["shape_slat_flow_model_1024"],512,1024,coords,sampler_params,max_tokens)
    meshes,_ = pipe.decode_shape_slat(latent,res)
    save_mesh(job, meshes[0], res)


def save_mesh(job, shell, resolution):
    shell.simplify(150000)
    temp = job/f"mesh-{os.getpid()}.npz"
    np.savez_compressed(temp,v=shell.vertices.cpu().numpy().astype("float32"),
                        f=shell.faces.cpu().numpy().astype("int32"),revision=config_path.parent.name,
                        resolution=resolution)
    temp.replace(job/"mesh.npz")
    print("Inferred surface:",len(shell.vertices),"vertices,",len(shell.faces),"faces",flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target",type=Path)
    parser.add_argument("seed",type=int,nargs="?",default=42)
    parser.add_argument("--batch",action="store_true")
    parser.add_argument("--resolution",type=int,choices=[512,1024],default=1024)
    parser.add_argument("--fast-bake",action="store_true",
                        help="Use eight sampling steps and keep the 512 models resident between assets.")
    options = parser.parse_args()
    entries = json.loads(options.target.read_text(encoding="utf8")) if options.batch else [
        {"job":str(options.target),"id":options.target.name,"seed":options.seed}
    ]
    if options.fast_bake:
        # The SHP references include alpha. Background removal is unused for this batch.
        pipe.rembg_model = None
        pipe.low_vram = True
        entries.sort(key=lambda entry: entry.get("resolution",options.resolution),reverse=True)
    pipe.cuda()
    errors = {}
    for entry in entries:
        job = Path(entry["job"])
        if (job/"mesh.npz").is_file():
            continue
        resolution = entry.get("resolution",options.resolution)
        if options.fast_bake and resolution == 512 and pipe.low_vram:
            pipe.models.pop("shape_slat_flow_model_1024",None)
            pipe.low_vram = False
            pipe.cuda()
            pipe.models["shape_slat_decoder"].low_vram = True
        print("Inferring",entry["id"],job.name,flush=True)
        try:
            with torch.inference_mode():
                infer(job,entry["seed"],resolution,sampling={"steps":8} if options.fast_bake else None)
        except Exception as error:
            if not options.batch:
                raise
            errors[entry["id"]] = str(error)
            print("Inference failed",entry["id"],repr(error),flush=True)
        torch.cuda.empty_cache()
    if errors:
        raise SystemExit(json.dumps(errors,ensure_ascii=False))
