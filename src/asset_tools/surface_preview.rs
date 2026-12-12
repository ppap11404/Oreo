//! CPU counterpart of sprite_voxel_shader.wgsl at game zoom 1. The
//! standalone viewer can also run without a graphics adapter.
use super::{Palette, Rgba};
use crate::render::vxl_raster::VxlSprite;
use glam::Vec3;

fn normal(code: u8) -> Vec3 {
    if !(1..=225).contains(&code) {
        return Vec3::ZERO;
    }
    let i = code - 1;
    let x = f32::from(i % 15) / 7.0 - 1.0;
    let y = f32::from(i / 15) / 7.0 - 1.0;
    let z = 1.0 - x.abs() - y.abs();
    if z < 0.0 {
        Vec3::new((1.0 - y.abs()).copysign(x), (1.0 - x.abs()).copysign(y), z)
    } else {
        Vec3::new(x, y, z)
    }
    .normalize()
}

fn smooth(a: f32, b: f32, value: f32) -> f32 {
    let t = ((value - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn resolve(sprite: &VxlSprite, palette: &Palette, tint: [f32; 3], image: &mut Rgba) {
    let (w, h) = (sprite.width as usize, sprite.height as usize);
    let hd = sprite
        .hd
        .as_ref()
        .filter(|p| p.palette_indices.len() == w * h * 4);
    let rgb = |index: u8| {
        let c = palette.color(index);
        Vec3::new(c.r.into(), c.g.into(), c.b.into()) / 255.0
    };
    let ramp = |index| (16..32).contains(&index);
    let normals: [Vec3; 256] = std::array::from_fn(|i| normal(i as u8));
    let at = |i: usize| normals[sprite.surface_normals.get(i).copied().unwrap_or(0) as usize];
    let key = Vec3::new(-0.55, 0.78, 0.48).normalize();
    let half = (key + Vec3::Z).normalize();
    for (i, pixel) in image.data.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % w, i / w);
        let original = sprite.palette_indices[i];
        let mut byte = original;
        let mut alpha = 1.0;
        let mut color = rgb(byte);
        if byte < 240
            && let Some(hd) = hd
        {
            let offset = 4 * y * w + 2 * x;
            let taps = [offset, offset + 1, offset + 2 * w, offset + 2 * w + 1]
                .map(|k| hd.palette_indices[k]);
            if byte == 0 {
                let Some(hit) = taps.into_iter().find(|b| (1..240).contains(b)) else {
                    continue;
                };
                byte = hit;
                color = rgb(hit);
            }
            let mut sum = Vec3::ZERO;
            let mut count = 0;
            let mut hits = 0;
            for b in taps {
                if b == 0 {
                    continue;
                }
                hits += 1;
                if b < 240 && ramp(b) == ramp(byte) {
                    sum += rgb(b);
                    count += 1;
                }
            }
            if count > 0 {
                color = color.lerp(sum / count as f32, 0.86);
            }
            if hits > 0 {
                let coverage = hits as f32 / 4.0;
                alpha = if original == 0 {
                    coverage * 0.74
                } else {
                    0.34 + coverage * 0.66
                };
            }
        }
        if byte == 0 {
            continue;
        }
        let n = at(i);
        if n != Vec3::ZERO && byte < 240 {
            let mut blended = n * 2.0;
            let mut diffuse = color * 4.2;
            let mut weight = 4.2;
            let mut crease = 0.0;
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let (u, v) = (x as i32 + dx, y as i32 + dy);
                if u < 0 || v < 0 || u >= w as i32 || v >= h as i32 {
                    continue;
                }
                let j = v as usize * w + u as usize;
                let b = sprite.palette_indices[j];
                if b == 0 || b >= 240 || ramp(b) != ramp(byte) {
                    continue;
                }
                let a = at(j);
                let t = smooth(0.32, 0.96, a.dot(n));
                blended += a * t;
                diffuse += rgb(b) * t;
                weight += t;
                crease += (n - a).dot(Vec3::new(dx as f32, -dy as f32, 0.0)).max(0.0);
            }
            let n = blended.normalize();
            let base = diffuse / weight;
            let peak = base.max_element();
            let wrap = smooth(-0.44, 0.94, n.dot(key));
            let ao = 1.0 - (0.052 * crease).min(0.17);
            color = ao
                * if ramp(byte) {
                    base * (0.82 + wrap * 0.22)
                } else {
                    let shoulder = 1.0 - 0.22 * smooth(0.49, 1.0, peak);
                    let gloss = 0.085 * n.dot(half).max(0.0).powi(24) * smooth(0.17, 0.68, peak);
                    base * shoulder * (0.69 + 0.33 * wrap) + Vec3::splat(gloss)
                };
        }
        let channels = (color.clamp(Vec3::ZERO, Vec3::ONE) * Vec3::from(tint) * 255.0).round();
        pixel[..3].copy_from_slice(&channels.to_array().map(|c| c as u8));
        pixel[3] = (alpha * 255.0_f32).round() as u8;
    }
}
