// FXAA quality search, based on Timothy Lottes' description of edge direction,
// endpoint search and subpixel offset in the NVIDIA FXAA white paper.
struct VertexOutput {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vertexMain(@builtin(vertex_index) index: u32) -> VertexOutput {
    let uv = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return VertexOutput(vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), uv);
}

@group(0) @binding(0) var linear_sampler: sampler;
@group(0) @binding(1) var source: texture_2d<f32>;

fn luma(color: vec3f) -> f32 {
    return sqrt(max(dot(color, vec3f(0.2126, 0.7152, 0.0722)), 0.0));
}

fn sample_color(uv: vec2f) -> vec4f {
    return textureSampleLevel(source, linear_sampler, uv, 0.0);
}

fn sample_luma(uv: vec2f) -> f32 {
    return luma(sample_color(uv).rgb);
}

@fragment
fn fragmentMain(input: VertexOutput) -> @location(0) vec4f {
    let uv = input.uv;
    let texel = 1.0 / vec2f(textureDimensions(source));
    let dx = vec2f(texel.x, 0.0);
    let dy = vec2f(0.0, texel.y);
    let center = sample_color(uv);
    let m = luma(center.rgb);
    let n = sample_luma(uv - dy);
    let s = sample_luma(uv + dy);
    let w = sample_luma(uv - dx);
    let e = sample_luma(uv + dx);
    let top = max(m, max(max(n, s), max(w, e)));
    let bottom = min(m, min(min(n, s), min(w, e)));
    let contrast = top - bottom;
    if contrast < max(1.0 / 16.0, top * (1.0 / 8.0)) {
        return center;
    }

    let nw = sample_luma(uv - dy - dx);
    let ne = sample_luma(uv - dy + dx);
    let sw = sample_luma(uv + dy - dx);
    let se = sample_luma(uv + dy + dx);
    let horizontal = abs(nw + sw - 2.0 * w) + 2.0 * abs(n + s - 2.0 * m)
        + abs(ne + se - 2.0 * e);
    let vertical = abs(nw + ne - 2.0 * n) + 2.0 * abs(w + e - 2.0 * m)
        + abs(sw + se - 2.0 * s);
    let is_horizontal = horizontal >= vertical;
    let first = select(w, n, is_horizontal);
    let second = select(e, s, is_horizontal);
    let first_steeper = abs(first - m) >= abs(second - m);
    let neighbor = select(second, first, first_steeper);
    let normal = select(dx, dy, is_horizontal) * select(1.0, -1.0, first_steeper);
    let tangent = select(dy, dx, is_horizontal);
    let line_center = uv + 0.5 * normal;
    let line_luma = 0.5 * (m + neighbor);
    let gradient = 0.25 * abs(neighbor - m);

    var neg_dist = 0.0;
    var pos_dist = 0.0;
    var neg_delta = 0.0;
    var pos_delta = 0.0;
    let steps = array<f32, 6>(1.0, 1.5, 2.0, 2.0, 4.0, 8.0);
    for (var i = 0u; i < 6u; i += 1u) {
        if abs(neg_delta) < gradient {
            neg_dist += steps[i];
            neg_delta = sample_luma(line_center - tangent * neg_dist) - line_luma;
        }
        if abs(pos_delta) < gradient {
            pos_dist += steps[i];
            pos_delta = sample_luma(line_center + tangent * pos_dist) - line_luma;
        }
        if abs(neg_delta) >= gradient && abs(pos_delta) >= gradient {
            break;
        }
    }
    let closest_delta = select(pos_delta, neg_delta, neg_dist < pos_dist);
    let end_usable = abs(closest_delta) >= gradient && (closest_delta < 0.0) != (m < line_luma);
    let edge_offset = select(0.0, 0.5 - min(neg_dist, pos_dist) / max(neg_dist + pos_dist, 1.0), end_usable);
    let average = (2.0 * (n + s + w + e) + nw + ne + sw + se) / 12.0;
    let subpixel = smoothstep(0.0, 1.0, abs(average - m) / contrast);
    return sample_color(uv + normal * max(edge_offset, 0.5 * subpixel * subpixel));
}
