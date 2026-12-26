@group(3) @binding(0) var<uniform> probe_key: vec4u;
struct OwnerPixel {
    @location(0) key: u32,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn owner_free(v: VertexOutput) -> @location(0) u32 {
    if !probe_covered(v) { discard; }
    return probe_key.x;
}

@fragment
fn owner_at_z(v: VertexOutput) -> OwnerPixel {
    if !probe_covered(v) { discard; }
    let z=native_candidate(v);
    if z>65535 { discard; }
    return OwnerPixel(probe_key.x, stored_native_depth(max(z,0)));
}
