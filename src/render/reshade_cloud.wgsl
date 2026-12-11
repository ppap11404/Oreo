// A procedural preview for development builds without a QGR cloud image.
fn cloud_hash(cell: vec2f) -> f32 {
    let p = fract(vec3f(cell.xyx) * 0.1031);
    let q = p + dot(p, p.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn cloud_noise(uv: vec2f) -> f32 {
    let cell = floor(uv);
    let f = fract(uv);
    let t = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(cloud_hash(cell), cloud_hash(cell + vec2f(1, 0)), t.x),
        mix(cloud_hash(cell + vec2f(0, 1)), cloud_hash(cell + vec2f(1, 1)), t.x),
        t.y,
    );
}

@fragment
fn PreviewCloud(input: VeraPixel) -> @location(0) vec4f {
    let world = input.position.xy / frame.camera.z + frame.camera.xy;
    let drift = vec2f(19.0, 11.0) * (frame.target_time.z * input.params.y);
    let uv = (world + drift) / 550.0;
    let density = cloud_noise(uv) * 0.65
        + cloud_noise(uv * 2.07 + 12.0) * 0.23
        + cloud_noise(uv * 4.13 - 7.0) * 0.12;
    let shadow = smoothstep(0.36, 0.73, density);
    let scene = vera_sample_color(input.position.xy);
    let factor = 1.0 - shadow * (input.params.x * 0.35);
    return vec4f(scene.rgb * factor, scene.a);
}
