//! Coverage of a free explosion at a beam's own impact. Screen overlap
//! alone must never cut a beam travelling to a different world position.
use super::sprite_atlas::{ShpSpriteKey, SpriteAtlas};
use crate::sim::projectile::ProjectileCoord;

pub(crate) struct Impact {
    pub anchor: [i32; 3],
    pub key: ShpSpriteKey,
    pub position: [f32; 2],
    pub alpha: f32,
}

fn distance(anchor: [i32; 3], target: ProjectileCoord) -> Option<u32> {
    // Impact animations can scatter a fraction of a cell. Include altitude
    // so an airborne impact cannot mask a ground beam at the same XY.
    let d = [target.x, target.y, target.z];
    let mut squared = 0;
    for (a, b) in anchor.into_iter().zip(d) {
        let delta = a.abs_diff(b);
        if delta > 128 {
            return None;
        }
        squared += delta * delta;
    }
    (squared <= 128 * 128).then_some(squared)
}

pub(crate) struct ImpactMask {
    anchor: [i32; 3],
    origin: [i32; 2],
    width: usize,
    pixels: Vec<u8>,
    opacity: [u8; 256],
}

pub(crate) fn nearest(masks: &[ImpactMask], to: ProjectileCoord) -> Option<&ImpactMask> {
    masks
        .iter()
        .filter_map(|m| Some((distance(m.anchor, to)?, m)))
        .min_by_key(|(d, _)| *d)
        .map(|(_, m)| m)
}

fn coverage([r, g, b]: [u8; 3], alpha: f32) -> u8 {
    // Hot saturated flames as well as white cores hide the line. Dark
    // debris and cooling smoke only dim it, even on opaque SHP frames.
    let peak = r.max(g).max(b) as f32;
    let luma = 0.21 * r as f32 + 0.72 * g as f32 + 0.07 * b as f32;
    let t = ((0.55 * peak + 0.45 * luma - 50.) / 122.).clamp(0., 1.);
    (255. * alpha * (0.12 + 0.88 * t * t * (3. - 2. * t))).round() as u8
}

impl Impact {
    pub(crate) fn mask(
        &self,
        atlas: &SpriteAtlas,
        camera: [i32; 2],
        targets: impl Iterator<Item = ProjectileCoord>,
    ) -> Option<ImpactMask> {
        let mut targets = targets;
        if !targets.any(|to| distance(self.anchor, to).is_some()) {
            return None;
        }
        let entry = atlas.get(&self.key)?;
        let palette = atlas.frame_palette(entry.source_palette)?;
        let width = entry.pixel_size[0] as usize;
        let pixels = atlas.frame_indices(&self.key)?;
        if width == 0 || pixels.len() != width.checked_mul(entry.pixel_size[1] as usize)? {
            return None;
        }
        let mut opacity = [0u8; 256];
        // Index zero is transparent, irrespective of its palette color.
        for (out, rgba) in opacity.iter_mut().zip(palette.chunks_exact(4)).skip(1) {
            *out = coverage([rgba[0], rgba[1], rgba[2]], self.alpha);
        }
        Some(ImpactMask {
            anchor: self.anchor,
            origin: std::array::from_fn(|i| {
                (self.position[i].round() as i32).saturating_sub(camera[i])
            }),
            width,
            pixels,
            opacity,
        })
    }
}

impl ImpactMask {
    fn sample(&self, x: i32, y: i32) -> u32 {
        if x < 0
            || y < 0
            || x as usize >= self.width
            || y as usize >= self.pixels.len() / self.width
        {
            return 0;
        }
        self.opacity[self.pixels[y as usize * self.width + x as usize] as usize] as u32
    }

    /// Logical, unzoomed surface pixels. A small tent filter softens the
    /// silhouette without turning the frame rectangle into a solid cutout.
    pub(crate) fn at(&self, point: [i32; 2]) -> i32 {
        let x = point[0].saturating_sub(self.origin[0]);
        let y = point[1].saturating_sub(self.origin[1]);
        let center = self.sample(x, y);
        if center == 0
            || center == 255
                && self.sample(x - 1, y) == 255
                && self.sample(x + 1, y) == 255
                && self.sample(x, y - 1) == 255
                && self.sample(x, y + 1) == 255
        {
            return center as i32;
        }
        let row = |y| self.sample(x - 1, y) + 2 * self.sample(x, y) + self.sample(x + 1, y);
        ((row(y - 1) + 2 * row(y) + row(y + 1) + 8) / 16) as i32
    }

    /// Trim only the obscured end of a glow segment before blur. Either
    /// endpoint can face the impact on a subdivided electric strand.
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn trim(&self, args: &mut [f32; 4], zoom: f32) -> f32 {
        let [x, y, u, v] = *args;
        let n = (((u - x).abs().max((v - y).abs()) / zoom).ceil() as usize).max(1);
        let point = |i: usize| {
            let t = i as f32 / n as f32;
            [x + (u - x) * t, y + (v - y) * t]
        };
        let opacity = |i| self.at(point(i).map(|p| (p / zoom).floor() as i32));
        let mut lo = 0;
        let mut hi = n;
        while lo < hi && opacity(lo) >= 160 {
            lo += 1;
        }
        while hi > lo && opacity(hi) >= 160 {
            hi -= 1;
        }
        if lo == hi {
            return 0.;
        }
        if lo > 0 {
            args[..2].copy_from_slice(&point(lo));
        }
        if hi < n {
            args[2..].copy_from_slice(&point(hi));
        }
        1. - opacity((lo + hi) / 2) as f32 / 255.
    }
}

#[cfg(all(test, tests_render_a_r))]
mod tests {
    use super::*;
    #[test]
    fn impact_mask_matches_scatter_but_not_crossing_or_airborne_beams() {
        let to = ProjectileCoord {
            x: 16768,
            y: 18048,
            z: 0,
        };
        assert!(distance([16799, 18055, 0], to).is_some());
        assert!(distance([16768, 18048, 256], to).is_none());
        assert!(distance([17024, 18304, 0], to).is_none());
        assert!(distance([i32::MIN, 0, 0], to).is_none());
    }
    #[test]
    fn impact_mask_respects_holes_edges_and_translucency() {
        let mut m = ImpactMask {
            anchor: [0; 3],
            origin: [8, 9],
            width: 5,
            pixels: vec![1; 25],
            opacity: [0; 256],
        };
        m.opacity[1] = coverage([255, 224, 60], 1.);
        assert_eq!(m.at([10, 11]), 255);
        assert!((1..255).contains(&m.at([8, 9])));
        assert_eq!(m.at([7, 10]), 0);
        assert_eq!(m.at([13, 10]), 0);
        m.pixels[12] = 0;
        assert_eq!(m.at([10, 11]), 0);
        assert_eq!(coverage([255; 3], 0.5), 128);
        assert!(coverage([70; 3], 1.) < 64);
    }
}
