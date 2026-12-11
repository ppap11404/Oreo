// @oreo {"color":true,"elevation":true,"speed":"speed","parameters":[{"id":"density","en":"Fog density","zh":"雾密度","range":[0,2],"default":0.75,"step":0.01},{"id":"ceiling","en":"Fog ceiling","zh":"雾层顶高度","range":[-8,32],"default":3,"step":0.5,"unit":"levels"},{"id":"falloff","en":"Height fade","zh":"高处过渡宽度","range":[0.5,12],"default":2,"step":0.5,"unit":"levels"},{"id":"scale","en":"Patch size","zh":"雾团大小","range":[0.4,3],"default":1,"step":0.05},{"id":"variation","en":"Fog patch contrast","zh":"雾团对比度","range":[0,1],"default":0.45,"step":0.01},{"id":"speed","en":"Drift speed","zh":"雾漂移速度","range":[0,3],"default":0.65,"step":0.01},{"id":"smoothing_range","en":"Terrain smoothing","zh":"地形平滑范围","range":[0,80],"default":32,"step":2,"unit":"pixels"}]}

fn fog_hash(cell: vec2i) -> f32 {
    let bits = bitcast<vec2u>(cell);
    var seed = bits.x * 1597334677u ^ bits.y * 3812015801u;
    seed = (seed ^ (seed >> 16u)) * 2146121005u;
    seed = (seed ^ (seed >> 15u)) * 2221713035u;
    return f32((seed ^ (seed >> 16u)) >> 8u) / 16777215.0;
}

fn fog_noise(point: vec2f) -> f32 {
    let cell = vec2i(floor(point));
    let weight = smoothstep(vec2f(0.0), vec2f(1.0), fract(point));
    let top = mix(fog_hash(cell), fog_hash(cell + vec2i(1, 0)), weight.x);
    let bottom = mix(fog_hash(cell + vec2i(0, 1)), fog_hash(cell + vec2i(1, 1)), weight.x);
    return mix(top, bottom, weight.y);
}

fn fog_spline_weights(t: f32) -> vec4f {
    let t2 = t * t;
    let t3 = t2 * t;
    let u = 1.0 - t;
    return vec4f(u * u * u, 4.0 - 6.0 * t2 + 3.0 * t3, 1.0 + 3.0 * t + 3.0 * t2 - 3.0 * t3, t3) / 6.0;
}

fn fog_surface_level(pixel: vec2f, world: vec2f, center_level: f32) -> f32 {
    let range = frame.extra_arg;
    if range <= 0.0 { return center_level; }
    // Sample on a fixed world grid so the transition follows the cliff at
    // every camera position and zoom. The spline reaches twice the spacing.
    let spacing = vec2f(0.5, 0.25) * range;
    let grid = (world - vec2f(0.5)) / spacing;
    let origin = (floor(grid) - vec2f(1.0)) * spacing + vec2f(0.5);
    let weights_x = fog_spline_weights(fract(grid.x));
    let weights_y = fog_spline_weights(fract(grid.y));
    var adjustment = 0.0;
    for (var y = 0u; y < 4u; y += 1u) {
        for (var x = 0u; x < 4u; x += 1u) {
            let sample_world = origin + vec2f(f32(x), f32(y)) * spacing;
            let sample_pixel = pixel + (sample_world - world) * frame.camera.z;
            let terrain = vera_terrain_at(sample_pixel);
            if terrain.covered && terrain.level != center_level {
                let visible = vera_visibility(sample_world);
                adjustment += (terrain.level - center_level) * weights_x[x] * weights_y[y] * visible;
            }
        }
    }
    return center_level + adjustment;
}

@fragment
fn main(input: VeraPixel) -> @location(0) vec4f {
    let pixel = input.position.xy;
    let scene = vera_sample_color(pixel);
    let density = input.args.x;
    if density == 0.0 { return scene; }

    let surface = vera_terrain_at(pixel);
    let ceiling = input.args.y;
    let falloff = input.args.z;
    if !surface.covered { return scene; }

    let world = vera_world_at(pixel);
    let visibility = vera_visibility(world);
    if visibility == 0.0 { return scene; }
    let surface_level = fog_surface_level(pixel, world, surface.level);
    if surface_level >= ceiling + falloff { return scene; }

    // March from the visible surface toward the isometric camera. One
    // elevation level moves a sample 15 world rows along this projection.
    let wind = vec2f(11.0, -5.0) * input.params.z;
    let noise_scale = 130.0 * input.args.w;
    let contrast = input.params.x;
    let step_height = (ceiling + falloff - surface_level) / 6.0;
    var optical_depth = 0.0;
    for (var slice = 0u; slice < 6u; slice += 1u) {
        let level = surface_level + (f32(slice) + 0.5) * step_height;
        let vertical = 1.0 - smoothstep(ceiling, ceiling + falloff, level);
        var local_density = 1.0;
        if contrast > 0.0 {
            let plane = world + vec2f(0.0, level * 15.0);
            let position = (plane * vec2f(1.0, 2.0) + vec2f(19.0, 7.0) * level - wind) / noise_scale;
            local_density = max(0.0, 1.0 + (fog_noise(position) - 0.5) * (2.8 * contrast));
        }
        optical_depth += vertical * local_density * step_height;
    }

    // Beer–Lambert transmittance gives long paths through low ground more fog.
    let amount = (1.0 - exp(-0.22 * density * optical_depth)) * visibility;
    let fog_color = vera_filter_color(vec3f(0.42, 0.50, 0.56));
    return vec4f(mix(scene.rgb, fog_color, amount), scene.a);
}
