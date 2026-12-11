struct Frame {
    target_time: vec4f,
    viewport: vec4f,
    camera: vec4f,
    extra_arg: f32,
    color_saturation: f32,
    color_hue: f32,
    color_brightness: f32,
};

@group(0) @binding(0) var vera_color: texture_2d<f32>;
@group(0) @binding(1) var<uniform> frame: Frame;
@group(0) @binding(2) var vera_linear_clamp: sampler;

struct VeraPixel {
    @builtin(position) position: vec4f,
    @location(0) local: vec2f,
    @location(1) @interpolate(flat) args: vec4f,
    @location(2) @interpolate(flat) params: vec4f,
};

fn vera_sample_color(pixel: vec2f) -> vec4f {
    let lo = frame.viewport.xy + vec2f(0.5);
    let hi = lo + frame.viewport.zw - vec2f(1.0);
    return textureSampleLevel(vera_color, vera_linear_clamp, clamp(pixel, lo, hi) / frame.target_time.xy, 0.0);
}

fn vera_filter_color(color: vec3f) -> vec3f {
    return vera_adjust_color(color, vec3f(frame.color_saturation, frame.color_hue, frame.color_brightness));
}
