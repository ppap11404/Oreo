@group(1) @binding(0) var qgr_aux: texture_2d<f32>;
@group(1) @binding(1) var qgr_repeat: sampler;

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
