// @oreo {"color":true,"water":true,"speed":"speed","parameters":[{"id":"density","en":"Rain density","zh":"下雨密度","range":[0,2],"default":1,"step":0.01},{"id":"speed","en":"Rain speed","zh":"下雨速度","range":[0,3],"default":1,"step":0.01},{"id":"direction","en":"Fall direction","zh":"飘落方向","range":[-180,180],"default":12,"step":1,"unit":"degrees"},{"id":"size","en":"Drop size","zh":"雨滴大小","range":[0.25,2],"default":1,"step":0.01},{"id":"transparency","en":"Rain transparency","zh":"雨滴透明度","range":[0,1],"default":0,"step":0.01},{"id":"fade","en":"Splash fade","zh":"水花淡出时长","range":[0,2],"default":0.5,"step":0.1,"unit":"seconds"}]}

fn rain_hash(value: u32) -> u32 {
    let first = (value ^ (value >> 16u)) * 2146121005u;
    let second = (first ^ (first >> 15u)) * 2221713035u;
    return second ^ (second >> 16u);
}

fn rain_cell_seed(cell: vec2f, salt: u32) -> u32 {
    let bits = bitcast<vec2u>(vec2i(cell));
    return rain_hash(bits.x * 1597334677u ^ bits.y * 3812015801u ^ salt);
}

fn rain_point(seed: u32) -> vec2f {
    return vec2f(f32((seed >> 8u) & 255u), f32((seed >> 16u) & 255u)) / 255.0;
}

fn rain_presence(seed: u32, density: f32) -> f32 {
    let roll = f32(seed & 255u) / 255.0;
    return smoothstep(roll, roll + 0.026, density);
}

fn rain_streak_shape(relative: vec2f, direction: vec2f, half_length: f32, width: f32) -> f32 {
    let along = dot(relative, direction);
    let across = abs(dot(relative, vec2f(direction.y, -direction.x)));
    let line = 1.0 - smoothstep(max(width - 0.42, 0.0), width + 0.42, across);
    let taper = smoothstep(-half_length, -half_length * 0.35, along)
        * (1.0 - smoothstep(half_length * 0.55, half_length, along));
    return line * taper;
}

fn rain_streaks(
    world: vec2f, direction: vec2f, time: f32, density: f32, size: f32,
    cell_size: f32, velocity: f32, opacity: f32,
) -> f32 {
    let grid = (world - direction * (time * velocity)) / cell_size;
    let seed = rain_cell_seed(floor(grid), u32(cell_size));
    let strength = rain_presence(seed, density);
    if strength == 0.0 { return 0.0; }
    let center = mix(vec2f(0.34), vec2f(0.66), rain_point(seed));
    let variation = f32(seed >> 24u) / 255.0;
    let line = rain_streak_shape(
        (fract(grid) - center) * cell_size, direction,
        cell_size * mix(0.085, 0.15, variation) * size, mix(0.35, 0.68, variation) * size,
    );
    return opacity * strength * line;
}

fn rain_ground_splash(delta: vec2f, age: f32, size: f32, random: f32) -> f32 {
    let p = delta / size;
    // Two droplets arc outward while the impact spot briefly flashes.
    let spread = mix(0.8, 3.5 + random, age);
    let height = 4.5 * age * (1.0 - age);
    let left = 1.0 - smoothstep(0.15, 0.88, length(p - vec2f(-spread, -height)));
    let right = 1.0 - smoothstep(0.15, 0.88, length(p - vec2f(spread * 0.85, -height * 0.8)));
    let flash = (1.0 - smoothstep(0.40, 1.2, length(p * vec2f(1.0, 1.55))))
        * (1.0 - smoothstep(0.0, 0.36, age));
    return max(flash, max(left, right)) * (1.0 - smoothstep(0.22, 1.0, age));
}

fn rain_water_ripple(delta: vec2f, age: f32, size: f32) -> f32 {
    // A ring on the isometric water plane spreads horizontally with a weaker wake.
    let r = length(delta * vec2f(1.0, 2.0));
    let radius = mix(1.0, 5.4, age) * size;
    let main = 1.0 - smoothstep(0.10, 0.55 + 0.18 * size, abs(r - radius));
    let wake = 1.0 - smoothstep(0.06, 0.50 + 0.13 * size, abs(r - radius * 0.62));
    return max(main, 0.40 * wake) * (1.0 - smoothstep(0.12, 1.0, age));
}

fn rain_distant(world: vec2f, input: VeraPixel, direction: vec2f) -> vec2f {
    let cell_size = 30.0;
    let grid = world / cell_size;
    let cell = floor(grid);
    let seed = rain_cell_seed(cell, 139u);
    let period = mix(3.3, 4.0, f32(seed >> 24u) / 255.0);
    let event = input.params.w / period + f32((seed >> 8u) & 65535u) / 65536.0;
    let drop = rain_hash(seed ^ (u32(floor(event)) * 747796405u));
    let age = fract(event) * period;
    let strength = rain_presence(drop, input.args.x * 0.48);
    if strength == 0.0 { return vec2f(0.0); }

    let landing = mix(vec2f(12.8), vec2f(17.2), rain_point(drop));
    let variation = f32(drop >> 24u) / 255.0;
    let touchdown = mix(0.67, 1.08, variation);
    let size = input.args.w;
    if age < touchdown {
        let flight_seconds = min(touchdown, mix(0.26, 0.48, variation) / max(frame.target_time.w, 0.01));
        let progress = (age - touchdown + flight_seconds) / flight_seconds;
        if progress < 0.0 { return vec2f(0.0); }
        let center = landing - direction * (8.0 * (1.0 - progress));
        let streak = rain_streak_shape(fract(grid) * cell_size - center, direction, size * 1.8, size * 0.42);
        return vec2f(streak * smoothstep(0.0, 0.2, progress) * strength * 0.31, 0.0);
    }
    let elapsed = age - touchdown;
    let duration = input.params.y;
    if elapsed >= duration { return vec2f(0.0); }
    let delta = fract(grid) * cell_size - landing;
    if abs(delta.x) > 12.0 || abs(delta.y) > 7.0 { return vec2f(0.0); }
    let progress = elapsed / duration;
    if vera_is_water(cell * cell_size + landing) {
        return vec2f(0.0, 0.49 * strength * rain_water_ripple(delta, progress, size));
    }
    return vec2f(0.37 * strength * rain_ground_splash(delta, progress, size, variation), 0.0);
}

@fragment
fn main(input: VeraPixel) -> @location(0) vec4f {
    let scene = vera_sample_color(input.position.xy);
    let density = input.args.x;
    let opacity = 1.0 - input.params.x;
    let world = vera_world_at(input.position.xy);
    let visibility = vera_visibility(world);
    if density == 0.0 || opacity == 0.0 || visibility == 0.0 { return scene; }
    let angle = radians(input.args.z);
    let direction = vec2f(sin(angle), cos(angle));
    let size = input.args.w;
    let time = input.params.z;
    let middle = rain_streaks(world, direction, time, density * 0.18, size, 24.0, 210.0, 0.30);
    let foreground = rain_streaks(world, direction, time, density * 0.20, size, 41.0, 390.0, 0.49);
    let distant = rain_distant(world, input, direction);
    let streaks = 1.0 - (1.0 - middle) * (1.0 - foreground) * (1.0 - distant.x);
    let rain_color = vera_filter_color(vec3f(0.57, 0.73, 0.90));
    let ripple_color = vera_filter_color(vec3f(0.73, 0.90, 0.99));
    let color = mix(scene.rgb, rain_color, streaks * opacity * visibility);
    return vec4f(mix(color, ripple_color, distant.y * opacity * visibility), scene.a);
}
