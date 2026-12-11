struct QgrWaterPreset {
    wave: vec4f, // Magnification, wave speed divisor in ms, sigma, sRGB target.
    land: vec4f, // Shallow color, maximum shallow blend.
    deep: vec4f, // Deep color, diffuse gain.
    spec: vec4f, // Exponent, sky reflection gain, map shoreline flag, shore reflection gain.
};

@group(2) @binding(0) var qgr_wave: texture_2d<f32>;
@group(2) @binding(1) var qgr_sky: texture_2d<f32>;
@group(2) @binding(2) var qgr_repeat: sampler;
@group(2) @binding(3) var<uniform> qgr_preset: QgrWaterPreset;

fn qgr_weight(offset: f32) -> f32 {
    let normalized = offset / qgr_preset.wave.z;
    return exp(-0.5 * normalized * normalized);
}

fn qgr_dry(terrain: f32) -> bool {
    return terrain > 0.125 && terrain < 0.5;
}

fn qgr_blur_dry_horizontal(pixel: vec2i) -> vec3f {
    var color = vec3f(0.0);
    var total = 0.0;
    for (var i = -2; i <= 2; i += 1) {
        let tap = pixel + vec2i(i32(round(f32(i) * 4.0 * frame.camera.z)), 0);
        if qgr_dry(terrain_class(tap)) {
            let weight = select(select(1.0, 4.0, abs(i) == 1), 6.0, i == 0);
            color += weight * textureLoad(vera_color, tap, 0).rgb;
            total += weight;
        }
    }
    return color / max(total, 1e-6);
}

// Water keeps its RGB. Visible dry terrain can store the first axis of the
// reflection blur in RGB. Alpha carries the QGR water coverage.
@fragment
fn QgrWaterHorizontal(input: VeraPixel) -> @location(0) vec4f {
    let pixel = vec2i(input.position.xy);
    var covered = 0.0;
    var total = 0.0;
    for (var offset = -10; offset <= 10; offset += 2) {
        let tap = pixel + vec2i(i32(round(f32(offset) * frame.camera.z)), 0);
        if in_viewport(tap) {
            let weight = qgr_weight(f32(offset));
            covered += weight * select(0.0, 1.0, is_water(tap));
            total += weight;
        }
    }
    var color = textureLoad(vera_color, pixel, 0).rgb;
    if qgr_preset.spec.w > 0.0 && qgr_dry(terrain_class(pixel)) {
        color = qgr_blur_dry_horizontal(pixel);
    }
    return vec4f(color, covered / max(total, 1e-6));
}

fn qgr_normal(uv: vec2f) -> vec3f {
    let texel = textureSampleLevel(qgr_wave, qgr_repeat, uv, 0.0).rgb;
    return vec3f(texel.xy * 2.0 - vec2f(1.0), texel.z);
}

fn qgr_waves(world: vec2f, speed: f32) -> vec3f {
    let uv = world / vec2f(512.0, 256.0);
    let time = frame.target_time.z * speed * 1000.0 / qgr_preset.wave.y;
    let drift = vec2f(1.0, 0.5773502692) * time;
    let scale = qgr_preset.wave.x;
    let normal = qgr_normal((uv + drift) / scale)
        + qgr_normal((uv + drift * vec2f(0.85, -0.44) * 1.63) / (scale * 0.74))
        + qgr_normal((uv + drift * vec2f(-0.72, -0.43) * 0.55) / (scale * 1.43))
        + qgr_normal((uv + drift * vec2f(-0.37, 0.99) * 2.61) / (scale * 2.35));
    let rotated = vec2f(normal.y - normal.x, normal.x + normal.y) * 0.7071067812;
    return normalize(vec3f(rotated, normal.z));
}

fn to_encoded_rgb(linear_color: vec3f) -> vec3f {
    return mix(linear_color * 12.92,
               1.055 * pow(max(linear_color, vec3f(0.0)), vec3f(1.0 / 2.4)) - vec3f(0.055),
               step(vec3f(0.0031308), linear_color));
}

fn to_linear_rgb(encoded: vec3f) -> vec3f {
    return mix(encoded / 12.92, pow((encoded + vec3f(0.055)) / 1.055, vec3f(2.4)),
               step(vec3f(0.04045), encoded));
}

// Walk upward through visible water to the first bank. Refine the coarse
// hit in screen pixels so the mirrored surface starts on the actual shore.
fn qgr_upper_bank(pixel: vec2i) -> i32 {
    var near_y = pixel.y;
    for (var distance = 6; distance <= 42; distance += 6) {
        var far_y = pixel.y - i32(round(f32(distance) * frame.camera.z));
        let terrain = terrain_class(vec2i(pixel.x, far_y));
        if terrain <= 0.125 {
            return -1;
        }
        if qgr_dry(terrain) {
            while near_y - far_y > 1 {
                let mid_y = (near_y + far_y) / 2;
                let mid_class = terrain_class(vec2i(pixel.x, mid_y));
                if mid_class <= 0.125 {
                    return -1;
                }
                if qgr_dry(mid_class) {
                    far_y = mid_y;
                } else {
                    near_y = mid_y;
                }
            }
            // Skip isolated dry texels in a mixed water tile.
            let inland = max(1, i32(round(5.0 * frame.camera.z)));
            return select(-1, far_y, qgr_dry(terrain_class(vec2i(pixel.x, far_y - inland))));
        }
        near_y = far_y;
    }
    return -1;
}

fn qgr_shore_reflection(pixel: vec2i, normal: vec3f) -> vec4f {
    let bank_y = qgr_upper_bank(pixel);
    if bank_y < 0 {
        return vec4f(0.0);
    }
    let depth = pixel.y - bank_y;
    let distance_world = f32(depth) / frame.camera.z;
    let fade = smoothstep(1.0, 8.0, distance_world) *
               (1.0 - smoothstep(15.0, 42.0, distance_world));
    let reflected_x = pixel.x + i32(round(normal.x * 7.0 * frame.camera.z));
    let reflected_y = bank_y - depth;
    var color = vec3f(0.0);
    var total = 0.0;
    for (var i = -1; i <= 1; i += 1) {
        let tap = vec2i(reflected_x, reflected_y + i32(round(f32(i) * 4.0 * frame.camera.z)));
        if qgr_dry(terrain_class(tap)) {
            let weight = select(1.0, 2.0, i == 0);
            color += weight * textureLoad(vera_color, tap, 0).rgb;
            total += weight;
        }
    }
    return vec4f(color / max(total, 1e-6), fade * total * 0.25);
}

@fragment
fn QgrWaterVertical(input: VeraPixel) -> @location(0) vec4f {
    let pixel = vec2i(input.position.xy);
    if !is_water(pixel) {
        discard;
    }
    var covered = 0.0;
    var total = 0.0;
    for (var offset = -10; offset <= 10; offset += 2) {
        let tap = pixel + vec2i(0, i32(round(f32(offset) * frame.camera.z)));
        if in_viewport(tap) {
            let weight = qgr_weight(f32(offset));
            covered += weight * textureLoad(vera_color, tap, 0).a;
            total += weight;
        }
    }
    let coverage = saturate(covered / max(total, 1e-6));
    // Shore distance travels with the terrain mask. Coverage still softens
    // the reflection at the pixel boundary.
    var shallow = 1.0 - coverage;
    if qgr_preset.spec.z != 0.0 {
        shallow = 1.0 - smoothstep(0.0, 1.0, textureLoad(water_mask, pixel, 0).g);
    }
    let world = input.position.xy / frame.camera.z + frame.camera.xy;
    let normal = qgr_waves(world, input.params.y);
    let view = normalize(vec3f(1.0, 1.0, 0.8164965809));
    let reflected = reflect(vec3f(0.0, 0.0, -1.0), normal);
    let specular = pow(max(dot(reflected, view), 0.0), qgr_preset.spec.x);
    let field_uv = (input.position.xy - frame.viewport.xy) / frame.viewport.zw;
    let sky = textureSampleLevel(qgr_sky, qgr_repeat, field_uv * vec2f(0.5, 1.0), 0.0).rgb;

    let base = textureLoad(vera_color, pixel, 0).rgb;
    var color = base;
    let srgb = qgr_preset.wave.w != 0.0;
    if srgb {
        color = to_encoded_rgb(color);
    }
    color = mix(color, qgr_preset.land.rgb, shallow * qgr_preset.land.a);
    color *= mix(qgr_preset.deep.rgb, vec3f(1.0), shallow);
    color *= qgr_preset.deep.a * max(normal.z, 0.0);
    if qgr_preset.spec.w > 0.0 {
        let shore = qgr_shore_reflection(pixel, normal);
        let shore_color = select(shore.rgb, to_encoded_rgb(shore.rgb), srgb);
        color = mix(color, shore_color * vec3f(0.55, 0.70, 0.88), qgr_preset.spec.w * shore.a);
    }
    color += qgr_preset.spec.y * sky * specular * coverage;
    color = saturate(color);
    if srgb {
        color = to_linear_rgb(color);
    }
    return vec4f(mix(base, color, input.params.x), 1.0);
}
