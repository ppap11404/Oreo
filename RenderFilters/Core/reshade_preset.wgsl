// Replace the legacy DISTORT texture with a displacement field around each
// visible native laser. Effects later in the tactical draw order stay sharp.
@fragment
fn BlitLaser(input: VeraPixel) -> @location(0) vec4f {
    let start = input.args.xy;
    let segment = input.args.zw - start;
    let p = input.position.xy;
    let along = saturate(dot(p - start, segment) / dot(segment, segment));
    let delta = p - start - segment * along;
    let distance = length(delta);
    let radius = input.params.x;
    if distance >= radius {
        discard;
    }

    let falloff = 1.0 - distance / radius;
    let strength = falloff * falloff * input.params.y * radius * 0.55;
    return vera_sample_color(p + delta / max(distance, 0.5) * strength);
}
