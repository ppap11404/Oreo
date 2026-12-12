@group(1) @binding(6) var posed_normals: texture_2d<u32>;

struct SurfacePixel {
    @location(0) code: vec4u,
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fs_surface_free(v: VertexOutput) -> @location(0) vec4u {
    return read_surface(v);
}

fn read_surface(v: VertexOutput) -> vec4u {
    let texel = vec2i(normal_uv(v) * vec2f(textureDimensions(posed_normals)));
    let code = textureLoad(posed_normals, texel, 0).r;
    if code == 0u || v.alpha <= 0. { discard; }
    // Posed normal pages have no per-texel world altitude. Estimate lift
    // above the sprite anchor, keeping native sort depth out of the light test.
    let rect = surface_rect(v);
    let lift = -v.z_adjust + max(0., rect.x + rect.y * .5 - v.world_pos.y);
    let packed = u32(clamp(round(lift) + 32768., 0., 65535.));
    return vec4u(code, packed & 255u, packed >> 8u, 0u);
}

@fragment
fn fs_surface(v: VertexOutput) -> SurfacePixel {
    let code = read_surface(v);
    let z = native_candidate(v);
    if z > 65535 { discard; }
    return SurfacePixel(code, stored_native_depth(max(z, 0)));
}
