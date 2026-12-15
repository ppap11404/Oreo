// @oreo {"elevation":true,"live_lighting":true,"parameters":[{"id":"hour","unit":"hours","en":"Start time","zh":"起始时刻","range":[0,24],"default":8.6,"step":0.016666667},{"id":"cycle","unit":"seconds","en":"Day length (0 = fixed)","zh":"昼夜周期（0 固定）","range":[0,1200],"default":480,"step":1},{"id":"blast","en":"Explosion light","zh":"爆炸照明","range":[0,2],"default":1,"step":0.05}]}
@group(3) @binding(0) var scene: texture_2d<f32>;
@group(3) @binding(1) var atlas: texture_2d<u32>;
// Depth-tested VXL and GLB poses, encoded as in animation_spill.wgsl.
@group(3) @binding(2) var model_surfaces: texture_2d<u32>;
fn surface_normal(code: u32) -> vec3f {
    if code == 0u || code > 225u { return vec3f(0.); }
    let index = code - 1u;
    let p = vec2f(f32(index % 15u), f32(index / 15u)) / 7. - 1.;
    let z = 1. - abs(p.x) - abs(p.y);
    let fold = (1. - abs(p.yx)) * select(vec2f(-1.), vec2f(1.), p >= vec2f(0.));
    return normalize(vec3f(select(p, fold, z < 0.), z));
}

const CE = 0.8660254;
const UP = vec3f(0., CE, .5);
fn record(i: u32) -> vec4f {
    return textureLoad(scene, vec2i(vec2u(i%256u,i/256u)), 0);
}

fn pair(asset:i32,row:i32) -> vec2i {
    let p=textureLoad(atlas,vec2i(asset,row),0);
    return vec2i(vec2u(p.x+(p.y<<8u),p.z+(p.w<<8u)));
}
fn surface_at(asset:i32,local:vec2f) -> u32 {
    let p=vec2i(floor(local))-(pair(asset,0)-32768);
    if any(p<vec2i(0)) || any(p>=pair(asset,2)) {return 0u;}
    let v=textureLoad(atlas,pair(asset,1)+p,0);
    return v.r|(v.g<<8u)|(v.b<<16u)|(v.a<<24u);
}

// Intersect the sun ray with the object's own volume in world space.
fn blocked(asset:i32, origin:vec3f, direction:vec3f, self_surface:bool) -> f32 {
    let pitch=max(2.3,5.*(1.-direction.z));
    let lo=vec2f(pair(asset,3)-32768);
    let size=pair(asset,5);
    let hi=lo+2.*vec2f(size);
    let rect=pair(asset,4);
    let inv = 1./select(vec2f(0.00001),direction.xy,abs(direction.xy)>vec2f(0.00001));
    let a = (lo-origin.xy)*inv;
    let b = (hi-origin.xy)*inv;
    let enter = max(min(a.x,b.x), min(a.y,b.y));
    let stop = min(min(max(a.x,b.x),max(a.y,b.y)),(f32(pair(asset,6).x)+2.-origin.z)/max(direction.z,.01));
    var t = max(enter,select(1.5,8.,self_surface));
    var shade = 0.;
    for(var j=0u; j<150u; j++) {
        if t>min(stop,430.) { break; }
        let p = origin+direction*t;
        let uv=vec2i(floor((p.xy-lo)*.5));
        let raw=textureLoad(atlas,rect+clamp(uv,vec2i(0),size-1),0);
        let interval=vec2u(raw.r+(raw.g<<8u),raw.b+(raw.a<<8u));
        let z=p.z+select(.4,3.,self_surface);
        if interval.y>0u && z>=f32(interval.x)-2. {
            shade=max(shade,smoothstep(-1.5,2.,f32(interval.y)-z));
            if shade>.98 { break; }
        }
        t+=pitch;
    }
    return shade;
}

fn specular(n: vec3f, light: vec3f, mat:u32) -> f32 {
    let h=normalize(light+vec3f(.00001,.00001,1.));
    return select(.025,select(.29,.77,mat==3u),mat>=2u)*
        pow(max(0.,dot(n,h)),select(20.,29.,mat==3u))*smoothstep(0.,.22,dot(n,light));
}
fn terrain_lift(pixel: vec2i) -> f32 {
    let dims=vec2i(textureDimensions(vera_water_plane));
    let mask=textureLoad(vera_water_plane,clamp(pixel,vec2i(0),dims-1),0);
    return (round(mask.b*255.)-128.+select(0.,mask.g,mask.r<.5))*15.;
}
@fragment
fn main(input:VeraPixel)->@location(0) vec4f {
    let src=vera_sample_color(input.position.xy);
    let p=vera_world_at(input.position.xy);
    let header=record(0u);
    let tile=vec2i(floor((p-header.xy)/128.));
    if any(tile<vec2i(0)) || any(tile>=vec2i(header.zw)) || !vera_terrain_at(input.position.xy).covered {return src;}
    let visibility=vera_visibility(p);
    if visibility<=.001 {return src;}
    let bin=vec2u(record(2u+u32(tile.y)*u32(header.z)+u32(tile.x)).xy);
    var hour=input.args.x;
    if input.args.y>0. {hour+=24.*record(1u).x/(15.*input.args.y);}
    let arc=(hour-6.)*.261799388;
    let xc=cos(arc);
    let zs=sin(arc);
    let sun=normalize(vec3f(.949*xc,CE*zs-.1575*abs(xc),.5*zs+.272798*abs(xc)));
    let ray=normalize(vec3f(.949*xc,.315*abs(xc),max(.01,zs)));
    let altitude=degrees(asin(clamp(zs,-1.,1.)));
    let day=smoothstep(-7.,13.,altitude);
    let beam=smoothstep(0.,12.,altitude);
    let ambient=mix(vec3f(.15,.19,.27),vec3f(.64,.67,.73),day);
    let sunshine=mix(vec3f(1.,.99,.96),vec3f(1.06,.87,.69),1.-smoothstep(15.,52.,altitude));
    let pixel=vec2i(input.position.xy);
    let posed=textureLoad(model_surfaces,pixel,0);
    // Explicitly unlit GLB materials retain their authored color.
    if posed.r==255u {return src;}
    let model=posed.r>0u && posed.r<=225u;
    let ground=terrain_lift(pixel)/CE;
    let dzx=(terrain_lift(pixel+vec2i(1,0))-terrain_lift(pixel-vec2i(1,0)))*frame.camera.z*.5;
    let dzy=(terrain_lift(pixel+vec2i(0,1))-terrain_lift(pixel-vec2i(0,1)))*frame.camera.z*.5;
    var n=normalize(UP+vec3f(-clamp(dzx,-.7,.7),.5*clamp(dzy,-.7,.7),-CE*clamp(dzy,-.7,.7)));
    var z=ground;
    var mat=0u;
    var depth=-1e10;
    var owner=0xffffffffu;
    if model {
        n=surface_normal(posed.r);
        z=(f32(posed.g|(posed.b<<8u))-32768.)/CE;
    }
    for(var i=0u;!model && i<bin.y;i++) {
        let b=record(bin.x+i);
        if b.w>0. {continue;}
        let local=p-b.xy;
        let sample=surface_at(i32(-1.-b.w),local);
        if sample==0u {continue;}
        let h=f32((sample>>18u)&1023u)+b.z/CE;
        if h<depth {continue;}
        owner=i;depth=h;z=h;mat=sample>>28u;
        n=normalize(vec3f(f32(sample&63u),f32((sample>>6u)&63u),f32((sample>>12u)&63u))/31.5-1.);
    }
    var shade=0.;
    if beam>.001 {
        for(var i=0u;i<bin.y;i++) {
            let b=record(bin.x+i);
            if b.w>0. {continue;}
            let rel=z-b.z/CE;
            let org=vec3f(p.x-b.x,(p.y-b.y+CE*rel)*2.,rel);
            shade=max(shade,blocked(i32(-1.-b.w),org,ray,owner==i));
        }
    }
    var base=src.rgb;
    if mat>=2u {
        let luma=dot(base,vec3f(.2126,.7152,.0722));
        let cap=select(.24+.58*max(0.,luma-.24),.065+.14*max(0.,luma-.06),mat==3u);
        base*=min(1.,cap/max(luma,.0001));
    }
    let direct=beam*(1.-.90*shade);
    var rgb=base*(ambient+sunshine*direct*select(.32+.19*max(0.,dot(n,sun)),.10+max(0.,dot(n,sun)),mat!=0u));
    if model {
        // Keep the pose's baked material shading and add directional sunlight once.
        rgb=base*(ambient+sunshine*direct*(.09+.78*max(0.,dot(n,sun))));
        rgb+=sunshine*direct*specular(n,sun,1u);
    }
    if mat!=0u {rgb+=sunshine*direct*specular(n,sun,mat);}
    if mat==3u {rgb+=mix(vec3f(.009,.016,.029),vec3f(.019,.026,.041),day)*smoothstep(-.2,.94,dot(reflect(vec3f(0,0,-1),n),UP));}
    for(var i=0u;i<bin.y;i++) {
        let f=record(bin.x+i);
        if f.w<=0. {continue;}
        let d=f.xy-p;
        let delta=vec3f(d.x,-d.y,(f.z/CE-z+CE*d.y)*2.);
        let dist=max(length(delta),.001);
        let l=delta/dist;
        let energy=input.args.z*f.w;
        let intensity=energy*(1.-smoothstep(150.,245.,dist))/(1.+dist*dist/6400.);
        rgb+=intensity*vec3f(1.,.46,.14)*((.22+2.6*max(0.,dot(n,l)))*(.05+base)+select(0.,specular(n,l,mat),mat!=0u));
        rgb+=energy*vec3f(1.,.57,.18)*(.30*exp(-dot(d,d)/1050.)+.60*exp(-dot(d,d)/220.));
        let core=saturate(input.args.z)*smoothstep(.08,.58,src.r-src.b)*(1.-smoothstep(28.,52.,length(d)));
        rgb=mix(rgb,max(rgb,src.rgb),core);
    }
    return vec4f(mix(src.rgb,clamp(rgb,vec3f(0),vec3f(1)),visibility),src.a);
}
