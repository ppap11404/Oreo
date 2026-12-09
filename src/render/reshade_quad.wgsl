@vertex
fn main(
    @builtin(vertex_index) index: u32,
    @location(0) bounds: vec4f,
    @location(1) args: vec4f,
    @location(2) params: vec4f,
) -> VeraPixel {
    let corners = array(
        vec2f(0, 0), vec2f(1, 0), vec2f(0, 1),
        vec2f(0, 1), vec2f(1, 0), vec2f(1, 1),
    );
    let local = corners[index];
    let clip = (bounds.xy + local * bounds.zw) / frame.target_time.xy;
    return VeraPixel(vec4f(clip.x * 2 - 1, 1 - clip.y * 2, 0, 1), local, args, params);
}
