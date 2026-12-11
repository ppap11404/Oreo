@group(1) @binding(0) var qgr_aux: texture_2d<f32>;
@group(1) @binding(1) var qgr_repeat: sampler;
@group(1) @binding(2) var qgr_indices: texture_2d<u32>;

@fragment
fn CloudMapMag(input: VeraPixel) -> @location(0) vec4f {
    const direction = vec2f(1.0, 0.57735027);
    const map_size = vec2f(512.0, 256.0);
    const magnification = 5.288999f;
    let world = input.position.xy / frame.camera.z + frame.camera.xy;
    let uv = (world / map_size + direction * (frame.target_time.z * input.params.y / 30.0)) / magnification;
    let cloud = textureSampleLevel(qgr_aux, qgr_repeat, uv, 0.0).rgb;

    // Pull only the bright side of the cloud image along the sunlight axis.
    // The directional taps fold QGR's repeated cloud light passes together.
    const ray = vec2f(0.5, 0.8660254) / (map_size * magnification);
    var shafts = vec3f(0.0);
    for (var i = 1; i <= 8; i += 1) {
        let light = textureSampleLevel(qgr_aux, qgr_repeat, uv + ray * (f32(i) * 7.0), 0.0).rgb;
        shafts += max(light - vec3f(0.5), vec3f(0.0)) * ((9.0 - f32(i)) / 36.0);
    }
    let factor = vec3f(1.0) + (2.0 * cloud - vec3f(1.0) + shafts * 0.55) * (0.361999 * input.params.x);
    let scene = vera_sample_color(input.position.xy);
    return vec4f(scene.rgb * factor, scene.a);
}

@fragment
fn IndexedEmit(input: VeraPixel) -> @location(0) vec4f {
    let half_size = ceil(frame.target_time.xy * 0.5);
    let pixel = input.position.xy * frame.target_time.xy / half_size;
    if any(pixel < frame.viewport.xy) || any(pixel >= frame.viewport.xy + frame.viewport.zw) {
        discard;
    }
    let dimensions = textureDimensions(qgr_indices);
    let uv = input.args.xy + input.local * input.args.zw;
    let texel = min(vec2i(uv * vec2f(dimensions)), vec2i(dimensions) - vec2i(1));
    if textureLoad(qgr_indices, texel, 0).r == 0u {
        discard;
    }

    const filters = array(
        vec3f(1, 1, 1), vec3f(3, 0, 0), vec3f(0, 1, 0), vec3f(0, 0, 1.15),
        vec3f(1, 0, 0), vec3f(0.2, 1, 1), vec3f(1, 0.2, 1),
    );
    let index = u32(input.params.y);
    let color = vera_sample_color(pixel).rgb;
    let luma = dot(color, vec3f(0.2126, 0.7152, 0.0722));
    let emission = saturate(mix(vec3f(luma), color, 3.0)) *
                   filters[select(0u, index, index < 7u)] * (input.params.x / 93.632995);
    return vec4f(emission, 1.0);
}

fn blur(pixel: vec2f, direction: vec2f) -> vec4f {
    let half_size = ceil(frame.target_time.xy * 0.5);
    let uv = pixel / half_size;
    let step_uv = direction / half_size;
    // A broad lobe carries distant glow without repeatedly blurring the core.
    const distances = array(1.5f, 3.5f, 7.5f, 14.0f);
    const weights = array(0.22f, 0.105f, 0.048f, 0.021f);
    var bloom = textureSampleLevel(qgr_aux, vera_linear_clamp, uv, 0.0) * 0.212;
    for (var i = 0; i < 4; i += 1) {
        let offset = step_uv * distances[i];
        bloom += (textureSampleLevel(qgr_aux, vera_linear_clamp, uv + offset, 0.0) +
                  textureSampleLevel(qgr_aux, vera_linear_clamp, uv - offset, 0.0)) * weights[i];
    }
    return bloom;
}

@fragment
fn BloomHorizontal(input: VeraPixel) -> @location(0) vec4f {
    return blur(input.position.xy, vec2f(1, 0));
}

@fragment
fn BloomVertical(input: VeraPixel) -> @location(0) vec4f {
    return blur(input.position.xy, vec2f(0, 1));
}

@fragment
fn IndexedNeoBloom(input: VeraPixel) -> @location(0) vec4f {
    let pixel = input.position.xy;
    let scene = vera_sample_color(pixel);
    let bloom = textureSampleLevel(qgr_aux, vera_linear_clamp, pixel / frame.target_time.xy, 0.0);
    let cycle = 0.5 + 0.5 * cos(frame.target_time.z * (6.2831853 / 1000.0) + 2.0);
    let terrain_light = mix(0.749019, 1.0, cycle);
    let base = scene.rgb * mix(terrain_light, 1.0, saturate(bloom.a * 2.0));
    return vec4f(mix(scene.rgb, base + bloom.rgb * 1.435999, input.params.z), scene.a);
}
