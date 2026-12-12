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
    // VXL and GLB parts reuse the full-resolution, depth-tested posed
    // surface pass. A zero code is a hole, including occluded model pixels.
    if input.params.z > 1.5 {
        if textureLoad(qgr_indices, vec2i(pixel), 0).r == 0u { discard; }
        return vec4f(0.);
    }
    let dimensions = textureDimensions(qgr_indices);
    let uv = input.args.xy + input.local * input.args.zw;
    let texel = min(vec2i(uv * vec2f(dimensions)), vec2i(dimensions) - vec2i(1));
    if textureLoad(qgr_indices, texel, 0).r == 0u {
        discard;
    }

    // Opaque building coverage erases earlier SHP emission, not its
    // blurred halo. Transparent texels and the later beam pass survive.
    if input.params.z > 0.5 { return vec4f(0.); }

    const filters = array(
        vec3f(1, 1, 1), vec3f(3, 0, 0), vec3f(0, 1, 0), vec3f(0, 0, 1.15),
        vec3f(1, 0, 0), vec3f(0.2, 1, 1), vec3f(1, 0.2, 1),
        vec3f(.33, .69, 1.35), vec3f(1.12, .66, .32),
    );
    let index = u32(input.params.y);
    let color = vera_sample_color(pixel).rgb;
    let luma = dot(color, vec3f(0.2126, 0.7152, 0.0722));
    // Reject the grey smoke tail and dark debris inside a bright animation.
    let peak = max(color.r, max(color.g, color.b));
    let chroma = peak - min(color.r, min(color.g, color.b));
    let hot = max(smoothstep(0.12, 0.58, chroma), smoothstep(0.42, 0.92, luma));
    if hot <= 0.001 { discard; }
    let emission = color * filters[select(0u, index, index < 9u)] * (hot * input.params.x / 94.);
    return vec4f(emission, 1.0);
}

@fragment
fn BeamEmit(input: VeraPixel) -> @location(0) vec4f {
    let pixel = input.position.xy * frame.target_time.xy / ceil(frame.target_time.xy * .5);
    if any(pixel < frame.viewport.xy) || any(pixel >= frame.viewport.xy + frame.viewport.zw) { discard; }
    let v = input.args.zw - input.args.xy;
    let q = pixel - input.args.xy;
    let d = length(q - v * saturate(dot(q,v) / max(dot(v,v),.0001)));
    let falloff = 1. - smoothstep(0., input.params.w, d);
    if falloff <= .001 { discard; }
    return vec4f(input.params.rgb * falloff, 1.);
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

// Low-frequency irradiance from the same visible pixels as the tight halo.
// Separable sampling at 1/8 resolution keeps the radius in battlefield units.
fn spread(pixel: vec2f, axis: vec2f) -> vec4f {
    let uv = pixel / ceil(frame.target_time.xy / 8.);
    let step = axis * (10. * clamp(frame.camera.z, .6, 3.)) / frame.target_time.xy;
    var light = vec3f(0.);
    var total = 0.;
    for (var i = -10; i <= 10; i++) {
        let weight = exp(-.035 * f32(i*i));
        let pos = uv + f32(i) * step;
        if all(pos >= vec2f(0.)) && all(pos < vec2f(1.)) {
            light += textureSampleLevel(qgr_aux, vera_linear_clamp, pos, 0.).rgb * weight;
        }
        total += weight;
    }
    return vec4f(light / total, 1.);
}

@fragment
fn SpillHorizontal(input: VeraPixel) -> @location(0) vec4f {
    return spread(input.position.xy, vec2f(1., 0.));
}

@fragment
fn SpillVertical(input: VeraPixel) -> @location(0) vec4f {
    return spread(input.position.xy, vec2f(0., 1.));
}
