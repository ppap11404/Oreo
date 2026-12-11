@group(1) @binding(0) var water_mask: texture_2d<f32>;

fn in_viewport(pixel: vec2i) -> bool {
    let lo = vec2i(frame.viewport.xy);
    return all(pixel >= lo) && all(pixel < lo + vec2i(frame.viewport.zw));
}

fn terrain_class(pixel: vec2i) -> f32 {
    if !in_viewport(pixel) {
        return 0.0;
    }
    let terrain = textureLoad(water_mask, pixel, 0).r;
    if terrain > 0.8 && terrain < 0.95 {
        return select(0.25, 1.0, frame.camera.w > 0.5);
    }
    return select(terrain, 0.0, terrain > 0.5 && terrain < 0.8);
}

fn is_water(pixel: vec2i) -> bool {
    return terrain_class(pixel) > 0.5;
}
