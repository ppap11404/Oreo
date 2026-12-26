@group(1) @binding(2) var surface_codes: texture_2d<u32>;
@group(1) @binding(3) var beam_grid: texture_2d<f32>;

fn beam_record(i: u32) -> vec4f {
    return textureLoad(beam_grid, vec2i(i32(i % 256u), i32(i / 256u)), 0);
}

fn beam_bin(pixel: vec2f) -> vec2u {
    let tile = floor(pixel / 128.);
    let size = beam_record(0u).zw;
    if any(tile >= size) { return vec2u(0u); }
    return vec2u(beam_record(2u + u32(tile.y * size.x + tile.x)).xy);
}

fn beam_light(bin: vec2u, pixel: vec2f, height: f32, n: vec3f) -> vec3f {
    // Inverse isometric projection, in the same camera basis as surface_normal.
    let p = vec3f(pixel.x, -pixel.y, 2. * height * frame.camera.z + 1.7320508 * pixel.y);
    var result = vec3f(0.);
    for (var i = 0u; i < bin.y; i += 3u) {
        let a = beam_record(bin.x + i);
        let v = beam_record(bin.x + i + 1u).xyz - a.xyz;
        let t = clamp(dot(p - a.xyz, v) / max(dot(v, v), .00001), 0., 1.);
        let delta = a.xyz + t * v - p;
        let d2 = dot(delta, delta);
        if d2 >= a.w * a.w { continue; }
        let light = beam_record(bin.x + i + 2u);
        let facing = max(0., dot(n, delta) * inverseSqrt(max(d2, .00001)));
        let falloff = 1. - smoothstep(0., a.w, sqrt(d2));
        // Overlapping segments at a bend form one luminous line. Summing
        // them would make brightness depend on the configured knot spacing.
        result = max(result, light.rgb * (light.w * falloff * (.06 + 1.8 * facing)));
    }
    return result;
}

// Camera +X points right, +Y up and +Z toward the viewer. 255 is
// explicitly unlit GLB art and must also mask any building behind it.
fn surface_normal(code: u32) -> vec3f {
    if code == 0u || code > 225u { return vec3f(0.); }
    let index = code - 1u;
    let p = vec2f(f32(index % 15u), f32(index / 15u)) / 7. - 1.;
    let z = 1. - abs(p.x) - abs(p.y);
    let fold = (1. - abs(p.yx)) * select(vec2f(-1.), vec2f(1.), p >= vec2f(0.));
    return normalize(vec3f(select(p, fold, z < 0.), z));
}
