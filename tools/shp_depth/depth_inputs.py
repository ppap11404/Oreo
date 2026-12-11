"""Derive camera-space normals and material IDs from the SHP and its front depth."""
import json

import numpy as np
from PIL import Image, ImageDraw


# Each circle describes the whole sphere. A polygon clips its visible surface
# where the arch, collar or antenna mount stands in front of the sphere.
SPHERES = [
    ("center", 76.5, 67.6, 22.6, None),
    ("rear_left", 46.3, 83.8, 10.2,
     [(35,78),(41,77),(47,76),(52,76),(58,81),(57,86),(50,90),(50,94),(40,94),(35,88)]),
    ("rear_right", 110.3, 85.8, 10.3,
     [(99,81),(104,78),(110,78),(116,79),(121,84),(121,88),(118,90),(117,94),(106,97),(100,92)]),
    ("front_left", 44.0, 116.3, 10.1,
     [(38,116),(40,113),(43,110),(46,108),(49,110),(51,114),(50,119),(49,122),(46,124),(42,124),(38,122)]),
    ("front_right", 101.6, 119.0, 10.1,
     [(95,114),(98,111),(100,111),(102,113),(105,115),(107,118),(109,122),(109,125),(106,126),(101,127),(96,125),(95,122)]),
]


def sphere_surfaces(source, depth_normals, direct_depth):
    labels = np.zeros(source.shape[:2], dtype=np.uint8)
    y, x = np.indices(labels.shape) + .5
    result = depth_normals.copy()
    for index, (_, cx, cy, radius, outline) in enumerate(SPHERES, 1):
        nx, ny = (x-cx)/radius, (cy-y)/radius
        rr = nx*nx + ny*ny
        mask = (rr < 1) & (source[:,:,3] > 0)
        if outline:
            clip = Image.new("L", (labels.shape[1], labels.shape[0]))
            ImageDraw.Draw(clip).polygon(outline, fill=255)
            mask &= np.asarray(clip) > 0
        normal = np.stack([nx, ny, np.sqrt(np.maximum(0,1-rr))], axis=-1)
        relief = np.where(direct_depth[mask], .10, 0)[:,None]
        mixed = normal[mask]*(1-relief) + depth_normals[mask]*relief
        result[mask] = mixed / np.linalg.norm(mixed,axis=-1,keepdims=True)
        labels[mask] = index
    return labels, result


def shift(a,k,axis):
    b=np.roll(a,k,axis)
    edge=[slice(None)]*2
    edge[axis]=slice(0,k) if k>0 else slice(k,None)
    b[tuple(edge)]=np.nan
    return b


def slope(z,axis):
    total,weight=np.zeros_like(z),np.zeros_like(z)
    for sign in (-1,1):
        valid=np.isfinite(z)
        prev=z
        for k in (1,2,3):
            neighbor=shift(z,-sign*k,axis)
            valid &= np.isfinite(neighbor)&(abs(neighbor-prev)<4.2)
            total += np.where(valid,(neighbor-z)*sign,0)
            weight += valid*k
            prev=neighbor
    return total/np.maximum(weight,1)


def normalize(a):
    return a/np.maximum(1e-6,np.linalg.norm(a,axis=-1,keepdims=True))


def surface(directory, weather_spheres=False):
    bid = "BODY"
    def read(suffix):
        return np.asarray(Image.open(directory/f"{bid}-{suffix}.png"))
    source=read("source")
    quality=read("front-mask")
    meta=json.loads((directory/"depth.json").read_text(encoding="utf8"))["projection"]
    pose=meta["front"]
    scale=pose["pixels_per_unit"]
    lo,hi=pose["bounds"]
    code=read("front").astype(float)
    depth=np.where(code>0,(lo+(code-1)*(hi-lo)/65534)*scale,np.nan)
    normal=normalize(np.stack([-slope(depth,1),slope(depth,0),np.ones_like(depth)],axis=-1))
    # Infer a conservative finish from palette colors. Painted trim keeps its own color.
    r,g,b=np.moveaxis(source[:,:,:3].astype(float)/255,-1,0)
    bright=np.maximum(np.maximum(r,g),b)
    chroma=bright-np.minimum(np.minimum(r,g),b)
    material=np.where((bright>.33)&(chroma<.20)&(r-b<.10)&(quality==255),1,0).astype(np.uint32)
    if weather_spheres:
        if source.shape[:2] != (154, 154):
            raise ValueError("Weather sphere fit requires the native 154x154 canvas")
        labels, normal = sphere_surfaces(source, normal, quality == 255)
        if set(np.unique(labels)) != set(range(6)):
            raise ValueError("Weather sphere masks are incomplete")
        material[labels > 0] = 2
    visible=source[:,:,3]>0
    direct=quality==255
    standard=normalize(.65*normal+.35*np.array([0,.36,.93]))
    normal=np.where(((material==2)|direct)[...,None],np.where((material==2)[...,None],normal,standard),
                    np.array([0,.42,.91]))
    norm_img=np.dstack([np.uint8(np.clip(normal*.5+.5,0,1)*255),visible*255]).astype(np.uint8)
    Image.fromarray(norm_img).save(directory/f"{bid}-normal.png")
    Image.fromarray(np.uint8(material*85*visible)).save(directory/f"{bid}-material.png")
