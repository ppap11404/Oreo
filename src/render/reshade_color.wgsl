// Adjust the effect palette in HSV before it blends with the battlefield.
fn vera_adjust_color(rgb: vec3f, adjustment: vec3f) -> vec3f {
    if all(adjustment == vec3f(1.0, 0.0, 1.0)) {
        return rgb;
    }
    let peak = max(rgb.r, max(rgb.g, rgb.b));
    let chroma = peak - min(rgb.r, min(rgb.g, rgb.b));
    let saturation = clamp(chroma * adjustment.x / max(peak, 0.000001), 0.0, 1.0);
    var hue = 0.0;
    if chroma > 0.000001 {
        if peak == rgb.r {
            hue = (rgb.g - rgb.b) / chroma;
        } else if peak == rgb.g {
            hue = 2.0 + (rgb.b - rgb.r) / chroma;
        } else {
            hue = 4.0 + (rgb.r - rgb.g) / chroma;
        }
    }
    hue = hue / 6.0 + adjustment.y / 360.0;
    let wheel = abs(fract(hue + vec3f(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0);
    let pure_color = clamp(wheel - 1.0, vec3f(0.0), vec3f(1.0));
    return clamp(mix(vec3f(1.0), pure_color, saturation) * (peak * adjustment.z), vec3f(0.0), vec3f(1.0));
}
