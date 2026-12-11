// @oreo {"color":true}

@fragment
fn main(input: VeraPixel) -> @location(0) vec4f {
    let color = vera_sample_color(input.position.xy);
    let luma = dot(color.rgb, vec3f(0.2126, 0.7152, 0.0722));
    return vec4f(vera_filter_color(mix(color.rgb, vec3f(luma), 0.6)), color.a);
}
