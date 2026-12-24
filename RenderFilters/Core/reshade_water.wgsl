fn water_tap(pixel: vec2i, fallback: vec4f) -> vec4f {
    if is_water(pixel) {
        return textureLoad(vera_color, pixel, 0);
    }
    return fallback;
}

// Interpolate along one axis. A tap outside the original water mask keeps
// the destination color, including at the tactical viewport boundary.
fn refract_axis(pixel: vec2i, axis: vec2i, offset: f32) -> vec4f {
    let base = textureLoad(vera_color, pixel, 0);
    let source = pixel + axis * i32(floor(offset));
    return mix(water_tap(source, base), water_tap(source + axis, base), fract(offset));
}

fn water_waves(position: vec2f, speed: f32) -> vec2f {
    let world = position / frame.camera.z + frame.camera.xy;
    let time = frame.target_time.z * speed;
    return sin(vec2f(dot(world, vec2f(0.092, 0.21)) + time * 2.4,
                     dot(world, vec2f(-0.14, 0.073)) - time * 1.7));
}

@fragment
fn WaterRippleHorizontal(input: VeraPixel) -> @location(0) vec4f {
    let pixel = vec2i(input.position.xy);
    if !is_water(pixel) {
        discard;
    }
    let wave = water_waves(input.position.xy, input.params.y).x;
    return refract_axis(pixel, vec2i(1, 0), wave * frame.camera.z * 1.5 * input.params.x);
}

@fragment
fn WaterRippleVertical(input: VeraPixel) -> @location(0) vec4f {
    let pixel = vec2i(input.position.xy);
    if !is_water(pixel) {
        discard;
    }
    let waves = water_waves(input.position.xy, input.params.y);
    let refracted = refract_axis(pixel, vec2i(0, 1), waves.y * frame.camera.z * 1.5 * input.params.x);

    // Soften the gain near the shore using the same terrain mask.
    let reach = max(1, i32(round(6.0 * frame.camera.z)));
    let dx = vec2i(reach, 0);
    let dy = vec2i(0, reach);
    let depth = 0.25 * (select(0.0, 1.0, is_water(pixel - dx)) +
                        select(0.0, 1.0, is_water(pixel + dx)) +
                        select(0.0, 1.0, is_water(pixel - dy)) +
                        select(0.0, 1.0, is_water(pixel + dy)));
    let tint = mix(vec3f(0.055, 0.15, 0.19), vec3f(0.025, 0.057, 0.16), depth);
    let highlight = pow(saturate(0.5 + 0.25 * (waves.x + waves.y)), 6.0) * 0.095 * depth;
    return vec4f(mix(refracted.rgb, tint, saturate(0.24 * depth * input.params.x))
                 + highlight * input.params.x * vec3f(0.6, 0.85, 1.0), refracted.a);
}
