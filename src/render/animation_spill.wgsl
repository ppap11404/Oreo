// Binding 0 of the shared filter layout holds the tight glow in this pass.
@group(1) @binding(1) var spill_field: texture_2d<f32>;
@group(1) @binding(2) var surface_codes: texture_2d<u32>;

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
fn receiver(world: vec2f) -> vec3f {
    let grid = grid_record(0u);
    let tile = floor((world - grid.xy) / 128.);
    if any(tile < vec2f(0.)) || any(tile >= grid.zw) { return vec3f(0.); }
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
    return normal;
}

fn energy(uv: vec2f) -> f32 {
    return dot(textureSampleLevel(spill_field, vera_linear_clamp, uv, 0.).rgb, vec3f(.33));
}

@fragment
fn IndexedNeoBloom(input: VeraPixel) -> @location(0) vec4f {
    let pixel = input.position.xy;
    let scene = vera_sample_color(pixel);
    let uv = pixel / frame.target_time.xy;
    let halo = textureSampleLevel(vera_water_plane, vera_linear_clamp, uv, 0.).rgb;
    let spill = textureSampleLevel(spill_field, vera_linear_clamp, uv, 0.).rgb;
    let power = max(spill.r, max(spill.g, spill.b));
    if power < .00001 && all(halo < vec3f(.00001)) { return scene; }
    let world = vera_world_at(pixel);
    let visibility = vera_visibility(world);
    if visibility <= .001 { return scene; }

    var bounce = vec3f(0.);
    var transmission = 1.;
    if power > .0001 {
        let code = textureLoad(surface_codes, vec2i(pixel), 0).r;
        var n = surface_normal(code);
        if code == 0u { n = receiver(world); }
        if dot(n,n) > .5 {
            // The gradient points toward the combined luminous area, so
            // multiple moving sources light a wall without fixed point lights.
            let d = 15. * frame.camera.z / frame.target_time.xy;
            let x = vec2f(d.x,0.);
            let y = vec2f(0.,d.y);
            let dir = normalize(vec3f(energy(uv+x) - energy(uv-x),
                energy(uv-y) - energy(uv+y), .16 * power + .00001));
            let facing = max(0., dot(n,dir));
            // Let the edge glow wrap around, without washing out a wall
            // facing away from the visible source.
            transmission = mix(.36, 1., smoothstep(0., .65, facing));
            let light = spill * (7.5 / (1. + 5. * power));
            let diffuse = select(.28 + 1.65 * facing, .09 + 2.3 * facing, code != 0u);
            bounce = light * diffuse * (.12 + scene.rgb);
        }
    }
    let add = (halo * 1.12 * mix(.55, 1., transmission) + spill * .52 * transmission + bounce) * (input.params.z * visibility);
    return vec4f(scene.rgb + (1. - scene.rgb) * (1. - exp(-add)), scene.a);
}
