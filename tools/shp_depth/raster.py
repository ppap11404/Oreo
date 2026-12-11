"""Blender background worker. Orthographic BVH depth, independent of colour and lighting."""
import json
import sys
from pathlib import Path

import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree

work=Path(sys.argv[sys.argv.index("--")+1])
params=json.loads((work/"inputs.json").read_text(encoding="utf8"))
mesh=np.load(params["mesh"])
v,f=mesh["v"],mesh["f"]
tree=BVHTree.FromPolygons(v.tolist(),f.tolist(),all_triangles=True)
pose=params["pose"]
a,e=np.radians([pose["yaw_deg"],pose["elevation_deg"]])
ground_front=np.array([np.cos(a),np.sin(a),0.])
right=np.array([-np.sin(a),np.cos(a),0.])
up=np.array([0.,0.,1.])
toward=ground_front*np.cos(e)+up*np.sin(e)
vertical=up*np.cos(e)-ground_front*np.sin(e)
east=(right+ground_front)/np.sqrt(2.)
north=(right-ground_front)/np.sqrt(2.)


def cast(u,h,axis,columns,rows,opposed=False):
    low,high=float((v@axis).min()),float((v@axis).max())
    span=high-low
    direction=Vector(axis.tolist())
    ahead=(high+.25*span+.01)*axis
    behind=(low-.25*span-.01)*axis
    strip=columns[:,None]*u
    near=np.full((len(rows),len(columns)),np.nan,dtype=np.float32)
    far=near.copy()
    for j,z in enumerate(rows):
        line=strip+z*h
        for i,p in enumerate(line):
            loc=tree.ray_cast(Vector(p+ahead),-direction)[0]
            if loc is not None:
                near[j,i]=loc.dot(direction)
            if opposed:
                loc=tree.ray_cast(Vector(p+behind),direction)[0]
                if loc is not None:
                    far[j,i]=loc.dot(direction)
    return near,far,[low,high]


W,H=params["recipe"]["canvas"]
ox,oy=pose["origin_px"]
scale=pose["pixels_per_unit"]
front,_,front_bounds=cast(right,vertical,toward,(np.arange(W)+.5-ox)/scale,(oy-np.arange(H)-.5)/scale)
w,h=params["recipe"].get("side_canvas",[384,384])
if not (12<w<=2048 and 12<h<=2048):
    raise ValueError("side_canvas must be 13..2048 on each axis")
nu,z=v@north,v[:,2]
pitch=float(max(np.ptp(nu)/(w-10),np.ptp(z)/(h-10)))
u_min=float((nu.min()+nu.max())/2-w*pitch/2)
z_max=float((z.min()+z.max())/2+h*pitch/2)
first,last,side_bounds=cast(north,up,east,u_min+(np.arange(w)+.5)*pitch,z_max-(np.arange(h)+.5)*pitch,True)
np.savez_compressed(work/"depths.npz",front=front,east=first,west=last)
description=dict(model_revision=str(mesh["revision"]),vertex_count=len(v),triangle_count=len(f),
    east=east.tolist(),north=north.tolist(),up=up.tolist(),screen_right=right.tolist(),
    screen_up=vertical.tolist(),toward_game_camera=toward.tolist(),ground_z_estimate=float(z.min()),
    side=dict(size=[w,h],x_bounds=side_bounds,u_min=u_min,z_max=z_max,units_per_pixel=pitch),
    front=dict(size=[W,H],bounds=front_bounds,**pose))
(work/"projection.json").write_text(json.dumps(description,indent=2),encoding="utf8")
