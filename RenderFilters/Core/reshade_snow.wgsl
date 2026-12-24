// The first fields of the standard Batch camera binding.
struct SnowCamera { screen_size: vec2f, camera_pos: vec2f, zoom: f32 };
@group(0) @binding(0) var<uniform> camera: SnowCamera;
@group(1) @binding(0) var terrain_water_mask: texture_2d<f32>;

struct SnowPixel {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) params: vec4f,
    @location(1) @interpolate(flat) style: vec4f,
    @location(2) @interpolate(flat) landing_time: vec4f,
    @location(3) @interpolate(flat) color: vec3f,
};

@vertex
fn snow_triangle(
    @builtin(vertex_index) index: u32,
    @location(0) params: vec4f,
    @location(1) style: vec4f,
    @location(2) landing_time: vec4f,
    @location(3) color: vec4f,
) -> SnowPixel {
    let vertices = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return SnowPixel(vec4f(vertices[index], 0.0, 1.0), params, style, landing_time, color.xyz);
}

fn snow_hash(value: u32) -> u32 {
    let first = (value ^ (value >> 16u)) * 2146121005u;
    let second = (first ^ (first >> 15u)) * 2221713035u;
    return second ^ (second >> 16u);
}

fn snow_disc(distance: f32, radius: f32) -> f32 {
    return 1.0 - smoothstep(max(radius - 0.55, 0.0), radius + 0.55, distance);
}

// The wrapped cell coordinates keep the flakes continuous as travel loops.
fn snow_layer(world: vec2f, params: vec4f, size_scale: f32, cell_size: f32, period: f32,
              coverage: f32, radius: vec2f, opacity: f32) -> f32 {
    let sway = sin(6.2831853 * params.w + cell_size) * 0.18;
    let grid = world / cell_size - period * params.yz - vec2f(sway, 0.0);
    let cell = floor(grid);
    let wrapped = vec2u(cell - period * floor(cell / period));
    let seed = snow_hash(wrapped.x * 1597334677u ^ wrapped.y * 3812015801u ^ u32(cell_size));

    let chance = f32(seed & 255u) / 256.0;
    let center = vec2f(0.2) + vec2f(f32((seed >> 8u) & 255u), f32((seed >> 16u) & 255u)) * (0.6 / 255.0);
    let variation = f32(seed >> 24u) / 255.0;
    let distance = length((fract(grid) - center) * cell_size);
    let flake = snow_disc(distance, mix(radius.x, radius.y, variation) * size_scale);
    // Fade flakes in across a narrow density band while dragging the slider.
    let presence = smoothstep(chance, chance + 0.024, params.x * coverage);
    return opacity * presence * flake;
}

fn lands_in_water(world: vec2f) -> bool {
    // Invert block_world to sample the terrain pixel at the landing point.
    let offset = select(ZOOM_BLOCK_SHIFT, 0.0, camera.zoom == 1.0);
    let pixel = vec2i(floor((world - camera.camera_pos) * camera.zoom + vec2f(offset)));
    if any(pixel < vec2i(0)) || any(pixel >= vec2i(textureDimensions(terrain_water_mask))) {
        return false;
    }
    return textureLoad(terrain_water_mask, pixel, 0).r > 0.5;
}

fn distant_snow(world: vec2f, params: vec4f, style: vec4f, landing_time: vec4f) -> f32 {
    let tile_size = 26.0;
    let tile = world / tile_size;
    let tile_origin = floor(tile);
    let cell = bitcast<vec2u>(vec2i(tile_origin));
    let seed = snow_hash(cell.x * 1597334677u ^ cell.y * 3812015801u);

    // Nonuniform phase and event count keep neighboring flakes from landing in sync.
    // Wrapping the event index preserves the full snowfall cycle.
    let event_count = 8u + seed % 3u;
    let phase_offset = f32((seed >> 8u) & 65535u) / 65536.0;
    let event_time = landing_time.x * f32(event_count) + phase_offset;
    let event_seconds = landing_time.w / f32(event_count);
    let event_index = u32(floor(event_time)) % event_count;
    let event_seed = snow_hash(seed ^ (event_index * 747796405u));
    let age = fract(event_time) * event_seconds;

    let chance = f32(event_seed & 255u) / 256.0;
    let presence = smoothstep(chance, chance + 0.024, params.x * 0.52);
    if presence == 0.0 { return 0.0; }

    let landing = vec2f(11.5)
        + vec2f(f32((event_seed >> 8u) & 255u), f32((event_seed >> 16u) & 255u)) * (3.0 / 255.0);
    let variation = f32(event_seed >> 24u) / 255.0;
    // Even the latest touchdown leaves at least two seconds before respawn.
    let touchdown = event_seconds * (0.32 + 0.10 * f32((event_seed >> 2u) & 31u) / 31.0);
    let airborne_seconds = min(touchdown, mix(0.42, 0.78, variation) / landing_time.z);
    let flight_age = age - (touchdown - airborne_seconds);
    let rest_age = age - touchdown;
    let fade_seconds = landing_time.y;
    if flight_age < 0.0 || rest_age >= fade_seconds { return 0.0; }
    let fall = min(flight_age / airborne_seconds, 1.0);
    let remaining = 1.0 - fall * (0.65 + 0.35 * fall);
    let center = landing - style.zw * ((6.5 + 1.5 * variation) * remaining);
    let settle = smoothstep(0.0, 0.14, rest_age);
    let distance = length((fract(tile) * tile_size - center) * vec2f(1.0, 1.0 + 0.45 * settle));
    let flake = snow_disc(distance, mix(0.55, 0.95, variation) * style.x);
    if flake == 0.0 { return 0.0; }
    var fade = smoothstep(0.0, 0.24, fall);
    if rest_age >= 0.0 {
        if lands_in_water(tile_origin * tile_size + landing) { return 0.0; }
        fade = 1.0 - smoothstep(0.0, fade_seconds, rest_age);
    }
    return 0.40 * presence * fade * flake;
}

@fragment
fn ProceduralSnow(input: SnowPixel) -> @location(0) vec4f {
    let pixel = input.position.xy;
    // Stock full shroud writes A=2. Read the plane before the optional fog lift.
    let visibility = smoothstep(2.0, 64.0, f32(tactical_a_raw_at(pixel)));
    if visibility == 0.0 { discard; }
    let world = block_world(pixel) + camera.camera_pos;
    let distant = distant_snow(world, input.params, input.style, input.landing_time);
    let middle = snow_layer(world, input.params, input.style.x, 29.0, 87.0, 0.11, vec2f(0.90, 1.75), 0.59);
    let foreground = snow_layer(world, input.params, input.style.x, 47.0, 112.0, 0.14, vec2f(1.25, 2.60), 0.73);
    let opacity = 1.0 - (1.0 - distant) * (1.0 - middle) * (1.0 - foreground);
    let color = vera_adjust_color(vec3f(0.78, 0.88, 1.0), input.color);
    return vec4f(color, opacity * visibility * input.style.y);
}
