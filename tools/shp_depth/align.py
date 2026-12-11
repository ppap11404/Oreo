"""Align an upright inferred surface with the original, untrimmed SHP canvas."""
import math
import numpy as np
from PIL import Image, ImageFilter


def basis(yaw,elevation):
    a,e = np.radians([yaw,elevation])
    ground_front = np.array([math.cos(a),math.sin(a),0.])
    right = np.array([-math.sin(a),math.cos(a),0.])
    up = np.array([0.,0.,1.])
    return right,up*math.cos(e)-ground_front*math.sin(e),ground_front*math.cos(e)+up*math.sin(e)


def fit(sprite,mesh_path,recipe):
    mesh = np.load(mesh_path)
    v,f = mesh["v"],mesh["f"]
    target = np.asarray(sprite.getchannel("A"))>0
    x0,y0,x1,y1 = sprite.getbbox()
    rng = np.random.default_rng(2026)
    tri = v[f]
    area = np.linalg.norm(np.cross(tri[:,1]-tri[:,0],tri[:,2]-tri[:,0]),axis=1)
    tri = tri[rng.choice(len(f),size=70000,p=area/area.sum())]
    uv = rng.random((2,len(tri)),dtype=np.float32)
    flip = uv.sum(0)>1
    uv[:,flip] = 1-uv[:,flip]
    points = np.vstack([tri[:,0]+uv[0,:,None]*(tri[:,1]-tri[:,0])+uv[1,:,None]*(tri[:,2]-tri[:,0]),v[::3]])
    e = recipe.get("camera_elevation_deg",30)
    def project(yaw):
        right,vertical,_ = basis(yaw,e)
        u,h = points @ right,points @ vertical
        ul,ur = np.percentile(u,[.03,99.97])
        hb,ht = np.percentile(h,[.03,99.97])
        s = min((x1-x0)/(ur-ul),(y1-y0)/(ht-hb))
        return u,h,s,(ur+ul)/2,(ht+hb)/2
    def evaluate(yaw,projection,zoom=1.,dx=0.,dy=0.):
        u,h,s,uc,hc = projection
        s *= zoom
        # origin refers to pixel edges; pixel (x,y) is sampled at (x+.5,y+.5).
        ox=(x0+x1)/2-uc*s+dx
        oy=(y0+y1)/2+hc*s+dy
        x=np.floor(ox+s*u).astype(int)
        y=np.floor(oy-s*h).astype(int)
        hit=(x>=0)&(y>=0)&(x<sprite.width)&(y<sprite.height)
        mask=np.zeros(target.shape,np.uint8)
        mask[y[hit],x[hit]]=255
        filled=np.asarray(Image.fromarray(mask).filter(ImageFilter.MedianFilter(3)))>0
        iou=(target&filled).sum()/max(1,(target|filled).sum())
        return float(iou),float(yaw%360),float(s),float(ox),float(oy)
    if "yaw_deg" in recipe:
        best=evaluate(recipe["yaw_deg"],project(recipe["yaw_deg"]))
    else:
        coarse=max(evaluate(a,project(a)) for a in range(0,360,8))
        best=max(evaluate(a,project(a)) for a in np.arange(coarse[1]-8,coarse[1]+8.1,1))
    p=project(best[1])
    best=max(evaluate(best[1],p,zoom,dx,dy) for zoom in (.98,1,1.02)
             for dx in (-1,0,1) for dy in (-1,0,1))
    iou,yaw,s,ox,oy = best
    return dict(yaw_deg=yaw,elevation_deg=e,pixels_per_unit=s,origin_px=[ox,oy],fit_silhouette_iou=iou)
