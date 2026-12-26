@group(3) @binding(0) var light_grid: texture_2d<f32>;
@group(3) @binding(1) var building_shapes: texture_2d<u32>;

fn grid_record(i: u32) -> vec4f {
    return textureLoad(light_grid, vec2i(i32(i % 256u), i32(i / 256u)), 0);
}

fn atlas_pair(asset: i32, row: i32) -> vec2i {
    let p = textureLoad(building_shapes, vec2i(asset, row), 0);
    return vec2i(vec2u(p.r + (p.g << 8u), p.b + (p.a << 8u)));
}

// The live building atlas stores three 6-bit normal channels and 10-bit height.
fn receiver(world: vec2f) -> vec4f {
    let grid = grid_record(0u);
    let tile = floor((world - grid.xy) / 128.);
    if any(tile < vec2f(0.)) || any(tile >= grid.zw) { return vec4f(0.); }
    let bin = vec2u(grid_record(2u + u32(tile.y * grid.z + tile.x)).xy);
    var best = -1e10;
    var normal = vec3f(0.);
    for (var i = 0u; i < bin.y; i++) {
        let b = grid_record(bin.x + i);
        if b.w >= 0. { continue; }
        let id = i32(-1. - b.w);
        let local = vec2i(floor(world - b.xy)) - (atlas_pair(id, 0) - 32768);
        if any(local < vec2i(0)) || any(local >= atlas_pair(id, 2)) { continue; }
        let p = textureLoad(building_shapes, atlas_pair(id, 1) + local, 0);
        let word = p.r | (p.g << 8u) | (p.b << 16u) | (p.a << 24u);
        let height = f32((word >> 18u) & 1023u) + b.z / .8660254;
        if word == 0u || height < best { continue; }
        best = height;
        normal = normalize(vec3f(vec3u(word, word >> 6u, word >> 12u) & vec3u(63u)) / 31.5 - 1.);
    }
    return vec4f(normal, best);
}
