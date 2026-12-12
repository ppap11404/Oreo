@group(1) @binding(6) var posed_normals: texture_2d<u32>;

struct SurfacePixel {
    @location(0) code: u32,
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fs_surface_free(v: VertexOutput) -> @location(0) u32 {
    return read_surface(v);
}

fn read_surface(v: VertexOutput) -> u32 {
    let texel = vec2i(normal_uv(v) * vec2f(textureDimensions(posed_normals)));
    let code = textureLoad(posed_normals, texel, 0).r;
    if code == 0u || v.alpha <= 0. { discard; }
    return code;
}

@fragment
fn fs_surface(v: VertexOutput) -> SurfacePixel {
    let code = read_surface(v);
    let z = native_candidate(v);
    if z > 65535 { discard; }
    return SurfacePixel(code, stored_native_depth(max(z, 0)));
}
