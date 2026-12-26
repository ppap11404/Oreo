// Binding 0 of the shared filter layout holds the tight glow in this pass.
@group(1) @binding(1) var spill_field: texture_2d<f32>;

fn energy(uv: vec2f) -> f32 {
    return dot(textureSampleLevel(spill_field, vera_linear_clamp, uv, 0.).rgb, vec3f(.33));
}

@fragment
fn IndexedNeoBloom(input: VeraPixel) -> @location(0) vec4f {
    let pixel = input.position.xy;
    let scene = vera_sample_color(pixel);
    let uv = pixel / frame.target_time.xy;
    let halo = textureSampleLevel(vera_water_plane, vera_linear_clamp, uv, 0.).rgb;
    let spill = textureSampleLevel(spill_field, vera_linear_clamp, uv, 0.).rgb;
    let power = max(spill.r, max(spill.g, spill.b));
    let bin = beam_bin(pixel);
    if bin.y == 0u && power < .00001 && all(halo < vec3f(.00001)) { return scene; }
    let world = vera_world_at(pixel);
    let visibility = vera_visibility(world);
    if visibility <= .001 { return scene; }

    var bounce = vec3f(0.);
    var transmission = 1.;
    if power > .0001 || bin.y > 0u {
        let surface = textureLoad(surface_codes, vec2i(pixel), 0);
        let code = surface.r;
        var n = surface_normal(code);
        var height = (f32(surface.g | (surface.b << 8u)) - 32768.) / .8660254;
        if code == 0u {
            let building = receiver(world);
            n = building.xyz;
            height = building.w;
        }
        let valid = dot(n,n) > .5;
        if valid && bin.y > 0u {
            bounce = beam_light(bin, pixel, height, n) * (.14 + scene.rgb);
        }
        if valid && power > .0001 {
            // The gradient points toward the combined luminous area, so
            // multiple moving sources light a wall without fixed point lights.
            let d = 15. * frame.camera.z / frame.target_time.xy;
            let x = vec2f(d.x,0.);
            let y = vec2f(0.,d.y);
            let dir = normalize(vec3f(energy(uv+x) - energy(uv-x),
                energy(uv-y) - energy(uv+y), .16 * power + .00001));
            let facing = max(0., dot(n,dir));
            // Let the edge glow wrap around, without washing out a wall
            // facing away from the visible source.
            transmission = mix(.36, 1., smoothstep(0., .65, facing));
            let light = spill * (7.5 / (1. + 5. * power));
            let diffuse = select(.28 + 1.65 * facing, .09 + 2.3 * facing, code != 0u);
            bounce += light * diffuse * (.12 + scene.rgb);
        }
    }
    let add = (halo * 1.12 * mix(.55, 1., transmission) + spill * .52 * transmission + bounce) * (input.params.z * visibility);
    return vec4f(scene.rgb + (1. - scene.rgb) * (1. - exp(-add)), scene.a);
}
