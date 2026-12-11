import hashlib
import json
from collections import deque
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory

import numpy as np
from PIL import Image, ImageDraw, ImageFont


def encode(values,bounds,reverse=False):
    valid=np.isfinite(values)
    lo,hi=bounds
    if not hi>lo:
        raise ValueError("Degenerate depth range")
    d=np.clip((values[valid].astype(float)-lo)/(hi-lo),0,1)
    out=np.zeros(values.shape,np.uint16)
    out[valid]=1+np.rint(65534*(1-d if reverse else d)).astype(np.uint16)
    return out


def fill_front(raw,alpha):
    # Extrapolate within individual connected sprite components only. Preserve transparency and source holes.
    out=np.where(alpha,raw,np.nan)
    mask=np.where(np.isfinite(out),255,0).astype(np.uint8)
    missing=alpha & ~np.isfinite(out)
    seen=np.zeros_like(alpha)
    distances=[]
    H,W=alpha.shape
    for sy,sx in np.argwhere(missing):
        if seen[sy,sx]:
            continue
        q=deque([(sy,sx)])
        seen[sy,sx]=True
        component=[]
        while q:
            y,x=q.popleft()
            component.append((y,x))
            for dy,dx in ((0,1),(0,-1),(1,0),(-1,0)):
                j,i=y+dy,x+dx
                if 0<=j<H and 0<=i<W and alpha[j,i] and not seen[j,i]:
                    seen[j,i]=True
                    q.append((j,i))
        pts=np.array(component)
        ok=np.isfinite(out[pts[:,0],pts[:,1]])
        if not ok.any():
            mask[pts[:,0],pts[:,1]]=64
            continue
        good=pts[ok]
        for batch in np.array_split(pts[~ok],max(1,(~ok).sum()//96+1)):
            if len(batch)==0:
                continue
            squared=((batch[:,None]-good[None,:,:])**2).sum(2)
            selected=np.argmin(squared,axis=1)
            qy,qx=good[selected].T
            py,px=batch.T
            out[py,px]=out[qy,qx]
            mask[py,px]=128
            distances.extend(np.sqrt(squared[np.arange(len(batch)),selected]).tolist())
    return out,mask,max(distances,default=0.0)


def verify(folder):
    folder=Path(folder)
    meta=json.loads((folder/"depth.json").read_text(encoding="utf8"))
    name=meta["id"]
    def read(s):
        path=folder/f"{name}-{s}.png"
        if path.read_bytes()[24:26]!=bytes([16,0]):
            raise ValueError(f"{path.name} must be single-channel 16-bit PNG")
        return np.asarray(Image.open(path)).astype(np.int32)
    for filename,digest in meta["sha256"].items():
        if hashlib.sha256((folder/filename).read_bytes()).hexdigest()!=digest:
            raise ValueError(f"Checksum mismatch: {filename}")
    front,east,west=[read(s) for s in ("front","east","west")]
    src=np.asarray(Image.open(folder/f"{name}-source.png"))[:,:,3]>0
    quality=np.asarray(Image.open(folder/f"{name}-front-mask.png"))
    if front.shape != src.shape or list(front.shape)!=meta["projection"]["front"]["size"][::-1]:
        raise ValueError("Front canvas mismatch")
    if not np.all(np.isin(quality,[0,64,128,255])) or not np.array_equal(quality!=0,src):
        raise ValueError("Front confidence mask disagrees with SHP alpha")
    if not np.array_equal(front!=0,quality>=128) or not (quality==255).any():
        raise ValueError("Invalid front support")
    if east.shape!=west.shape or list(east.shape)!=meta["projection"]["side"]["size"][::-1]:
        raise ValueError("Side canvas mismatch")
    valid=east>0
    if not valid.any() or not np.array_equal(valid,west>0) or np.any((east+west)[valid]<65536):
        raise ValueError("Inconsistent east/west coverage or negative thickness")
    # Independently transform front hits back to 3D and compare with the two decoded side PNGs.
    p=meta["projection"]
    view,side=p["front"],p["side"]
    y,x=np.where(quality==255)
    ox,oy=view["origin_px"]
    s=view["pixels_per_unit"]
    lo,hi=view["bounds"]
    d=lo+(front[y,x]-1)/65534*(hi-lo)
    xyz=np.outer((x+.5-ox)/s,p["screen_right"])+np.outer((oy-y-.5)/s,p["screen_up"])+np.outer(d,p["toward_game_camera"])
    pitch=side["units_per_pixel"]
    col=np.floor((xyz@p["north"]-side["u_min"])/pitch).astype(int)
    row=np.floor((side["z_max"]-xyz@p["up"])/pitch).astype(int)
    east_x=xyz@p["east"]
    covered=np.zeros(len(y),bool)
    lo,hi=side["x_bounds"]
    for dy in (-1,0,1):
        for dx in (-1,0,1):
            iy=np.clip(row+dy,0,east.shape[0]-1)
            ix=np.clip(col+dx,0,east.shape[1]-1)
            near=lo+(east[iy,ix]-1)/65534*(hi-lo)
            far=hi-(west[iy,ix]-1)/65534*(hi-lo)
            inside=(row+dy==iy)&(col+dx==ix)
            covered |= inside & valid[iy,ix] & (east_x>=far-2*pitch) & (east_x<=near+2*pitch)
    return dict(shp_visible=int(src.sum()),front_direct=int((quality==255).sum()),
                front_extrapolated=int((quality==128).sum()),front_unknown=int((quality==64).sum()),
                paired_side_pixels=int(valid.sum()),negative_thickness=0,
                front_inside_side_interval_fraction=float(covered.mean()))


def preview(directory,name):
    size=(1184,350)
    sheet=Image.new("RGB",size,(241,244,246))
    draw=ImageDraw.Draw(sheet)
    font=lambda file,n:ImageFont.truetype("C:/Windows/Fonts/"+file,n)
    title=font("msyhbd.ttc",24)
    normal=font("msyh.ttc",17)
    draw.text((20,14),name+"  /  SHP 三向深度",font=title,fill=(29,43,56))
    draw.text((1164,22),"有效像素近白远暗  ·  深度值 0 为空",anchor="rt",font=normal,fill=(62,77,88))
    labels=["原始 SHP 合成","游戏镜头看入","从东向西看","从西向东看 · 与东图对齐"]
    for j,suffix in enumerate(("source","front","east","west")):
        x=16+292*j
        tile=Image.new("RGB",(284,240),(25,31,39))
        im=Image.open(directory/f"{name}-{suffix}.png")
        if suffix=="source":
            box=im.getbbox()
        else:
            a=np.asarray(im).astype(float)
            valid=a>0
            # Lift the lowest hit only in the display copy, to separate the dark endpoint from the background.
            a=np.uint8(np.where(valid,35+220*np.maximum(a-1,0)/65534,0))
            box=Image.fromarray(a).getbbox()
            im=Image.fromarray(a).convert("RGBA")
            im.putalpha(Image.fromarray(np.uint8(valid)*255))
        im=im.crop(box)
        factor=min(258/im.width,218/im.height)
        im=im.resize((round(im.width*factor),round(im.height*factor)),Image.Resampling.NEAREST)
        tile.paste(im,((284-im.width)//2,(240-im.height)//2),im)
        draw.text((x+3,59),labels[j],font=normal,fill=(32,47,58))
        sheet.paste(tile,(x,89))
    sheet.save(directory/"preview.png")


def publish(work,out):
    info=json.loads((work/"inputs.json").read_text(encoding="utf8"))
    pr=json.loads((work/"projection.json").read_text(encoding="utf8"))
    raw=np.load(work/"depths.npz")
    name=info["recipe"]["id"]
    alpha=np.asarray(Image.open(work/"source.png"))[:,:,3]>0
    src_hits=np.isfinite(raw["front"])
    front,quality,radius=fill_front(raw["front"],alpha)
    a,b=raw["east"].copy(),raw["west"].copy()
    both=np.isfinite(a)&np.isfinite(b)
    single=int((np.isfinite(a)^np.isfinite(b)).sum())
    if single>max(4,.001*both.sum()):
        raise ValueError("Opposed rays disagree over a significant area")
    a[~both]=np.nan
    b[~both]=np.nan
    lo,hi=pr["side"]["x_bounds"]
    if not both.any() or np.min((a-b)[both]) < -(hi-lo)/65534:
        raise ValueError("Reversed or empty side surface")
    east=encode(a,(lo,hi))
    west=encode(b,(lo,hi),True)
    repair=both & (east.astype(np.int32)+west<65536)
    west[repair]=65536-east[repair].astype(np.int32)
    for suffix,data in [("front",encode(front,pr["front"]["bounds"])),("east",east),("west",west),("front-mask",quality)]:
        Image.fromarray(data).save(work/f"{name}-{suffix}.png")
    shutil.copyfile(work/"source.png",work/f"{name}-source.png")
    preview(work,name)
    files=[f"{name}-{k}.png" for k in ("source","front","east","west","front-mask")]+["preview.png"]
    meta=dict(id=name,state=info["recipe"]["state"],model=info["recipe"].get("model","microsoft/TRELLIS.2-4B"),seed=info["recipe"]["seed"],
        source=info["source"],projection=pr,units="Normalized model units, positive depth toward each observer.",
        encoding="uint16 linear grayscale; 0 is no data; d=(value-1)/65534 for values>=1.",
        front_decode="Camera coordinate = front.bounds[0] + d * (front.bounds[1] - front.bounds[0]).",
        side_decode="At equal UV: east_x=x_min+dEast*(x_max-x_min); west_x=x_max-dWest*(x_max-x_min).",
        side_layout="Both PNGs: column increases north, rows descend from high to low. Do not mirror west for computation.",
        front_mask={"0":"transparent","64":"no inferred surface in this SHP component","128":"nearest depth extrapolated in component","255":"inferred mesh ray hit"},
        quality=dict(raw_front_silhouette_iou=float((src_hits&alpha).sum()/(src_hits|alpha).sum()),
            max_front_fill_radius_px=radius,single_sided_rays_discarded=single,side_rounding_repairs=int(repair.sum())),
        sha256={n:hashlib.sha256((work/n).read_bytes()).hexdigest() for n in files})
    def write_meta():
        (work/"depth.json").write_text(json.dumps(meta,indent=2,ensure_ascii=False),encoding="utf8")
    write_meta()
    meta["quality"].update(verify(work))
    write_meta()
    out.mkdir(parents=True,exist_ok=True)
    # Stage on the destination volume. Publish the checksum manifest last, so a partial
    # publication is detectable on verification and a retry repairs the set.
    targets=files+["depth.json"]
    with TemporaryDirectory(dir=out) as tmp:
        stage=Path(tmp)
        for n in targets:
            shutil.copyfile(work/n,stage/n)
        for n in targets:
            (stage/n).replace(out/n)
    print(json.dumps(verify(out),indent=2))
