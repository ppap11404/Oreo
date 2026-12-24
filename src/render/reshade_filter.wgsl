// Bindings available to standalone filters alongside the ReShade frame.
@group(1) @binding(0) var vera_water_plane: texture_2d<f32>;
struct VeraShroudSource { origin: vec2f, enabled: u32, fog_strength: u32 };
struct VeraTerrain { level: f32, covered: bool };
@group(2) @binding(1) var vera_shroud_plane: texture_2d<f32>;
@group(2) @binding(2) var<uniform> vera_shroud_source: VeraShroudSource;

fn vera_world_at(pixel: vec2f) -> vec2f {
    let offset = select(0.015625, 0.0, frame.camera.z == 1.0);
    return frame.camera.xy + (pixel - vec2f(offset)) / frame.camera.z;
}

fn vera_is_water(world: vec2f) -> bool {
    let offset = select(0.015625, 0.0, frame.camera.z == 1.0);
    let pixel = vec2i(floor((world - frame.camera.xy) * frame.camera.z + vec2f(offset)));
    if any(pixel < vec2i(0)) || any(pixel >= vec2i(textureDimensions(vera_water_plane))) {
        return false;
    }
    return textureLoad(vera_water_plane, pixel, 0).r > 0.5;
}

// Filters declaring "elevation":true receive coverage across the tactical viewport.
fn vera_terrain_at(pixel: vec2f) -> VeraTerrain {
    let texel = vec2i(floor(pixel));
    if any(texel < vec2i(0)) || any(texel >= vec2i(textureDimensions(vera_water_plane))) {
        return VeraTerrain(0.0, false);
    }
    let terrain = textureLoad(vera_water_plane, texel, 0);
    return VeraTerrain(round(terrain.b * 255.0) - 128.0, terrain.a > 0.5);
}

fn vera_visibility(world: vec2f) -> f32 {
    let pixel = vec2i(floor(world - vera_shroud_source.origin));
    if vera_shroud_source.enabled == 0u
        || any(pixel < vec2i(0)) || any(pixel >= vec2i(textureDimensions(vera_shroud_plane))) {
        return 1.0;
    }
    let native_a = textureLoad(vera_shroud_plane, pixel, 0).r * 255.0;
    return smoothstep(2.0, 64.0, native_a);
}
// Engine-owned pose encoding and directional response. Day/night filters
// supply the ambient colour and the shadowed incident sunlight.
fn oreo_pose_normal(code: u32) -> vec3f {
    if code == 0u || code > 225u { return vec3f(0.); }
    let index = code - 1u;
    let p = vec2f(f32(index % 15u), f32(index / 15u)) / 7. - 1.;
    let z = 1. - abs(p.x) - abs(p.y);
    let fold = (1. - abs(p.yx)) * select(vec2f(-1.), vec2f(1.), p >= vec2f(0.));
    return normalize(vec3f(select(p, fold, z < 0.), z));
}

fn oreo_model_sunlight(base: vec3f, ambient: vec3f, incident: vec3f, n: vec3f, sun: vec3f) -> vec3f {
    let h = normalize(sun + vec3f(.00001,.00001,1.));
    let spec = .025 * pow(max(0.,dot(n,h)),20.) * smoothstep(0.,.22,dot(n,sun));
    return base*(ambient+incident*(.09+.78*max(0.,dot(n,sun))))+incident*spec;
}
