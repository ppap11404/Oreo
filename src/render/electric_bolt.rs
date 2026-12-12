//! EBolt subdivision4C1F20 and the manager4C2830 projection/clip gate.
//!
//! Geometry consumes the retained process Main capability once per actual tactical
//! visit. Lifetime, registry order and scene cleanup belong to app presentation;
//! this producer returns immutable DSurface4BFD30 lines to the shared compositor.
//! Native comparisons: tools/procedural_drawing_oracle/electric_bolt.json.

use super::native_surface_format::RGB565;
use super::surface_line::{SurfaceLine, SurfaceLineBlend, SurfaceLineViewport, clip_line};
use crate::sim::projectile::ProjectileCoord;
use crate::sim::rng::MainRngDraws;
use crate::util::native_x87::{NativeF64Bits, X87Chop53 as X, adjust_for_z_standard};

/// Native Convert+174 words for PALETTE.PAL indices10,5,15. The caller
/// resolves the current converter once; packed colors never round-trip via RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ElectricBoltPalette {
    pub ordinary: u16,
    pub alternate: u16,
    pub center: u16,
}

impl ElectricBoltPalette {
    /// FileSystem52BE61..52BFCE installs PALETTE.PAL's plain N53 converter.
    /// Bolt4C24BE/4C26C7 reads its middle row directly, like action lines.
    pub(crate) fn from_palette(palette: &crate::assets::pal_file::Palette) -> Self {
        let color = |index: u8| {
            let color = palette.color(index);
            super::palette_light::PaletteLight::plain(53, 1000).rgb565(
                [color.r, color.g, color.b],
                index,
                127,
            )
        };
        Self {
            ordinary: color(10),
            alternate: color(5),
            center: color(15),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ElectricBoltDraw {
    pub from: ProjectileCoord,
    pub to: ProjectileCoord,
    pub z_adjust: i32,
    pub phase: i32,
    pub alternate_color: bool,
    pub draw_as_laser: bool,
    pub random_range: u16,
    pub segment_length: u16,
    /// Ares `Bolt.Color1..3` (EBolt_Draw_Colors, Ares.dll 100561F0, hook
    /// 0x4C1F33), packed by PackBoltColor 100560D0 with the surface's shifts
    /// and returned by the colour 1/2/3 hooks (10056190 at 0x4C24BE, 100561B0
    /// at 0x4C25CB, 100561D0 at 0x4C26CF) in place of the palette words.
    pub colors: [Option<[u8; 3]>; 3],
}

/// Pending second half of a split. Each triplet stores center, side1, side2;
/// subdivision uses one stack of at most8 entries, independent of bolt length.
#[derive(Clone, Copy, Default)]
struct Piece {
    from: [[i32; 3]; 3],
    to: [[i32; 3]; 3],
    length: i32,
    displacement: i32,
    z_adjust: [i32; 2],
}

/// A shared join for adjacent rendered segments. Coordinates are logical
/// screen pixels before camera zoom, with the original depth for each strand.
#[derive(Clone, Copy)]
struct Knot {
    lift: i32,
    point: [i32; 2],
    z: i32,
}

type Join = [Knot; 3];

fn distance(a: Knot, b: Knot) -> f64 {
    let dx = f64::from(b.point[0]) - f64::from(a.point[0]);
    let dy = f64::from(b.point[1]) - f64::from(a.point[1]);
    dx.hypot(dy)
}

fn interpolate(a: Join, b: Join, t: f64) -> Join {
    let mix = |x, y| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round() as i32;
    std::array::from_fn(|i| Knot {
        point: std::array::from_fn(|j| mix(a[i].point[j], b[i].point[j])),
        lift: mix(a[i].lift, b[i].lift),
        z: mix(a[i].z, b[i].z),
    })
}

/// Keep the sampled bolt's overall course. Respace joins by arc length on
/// the center strand and use the same interpolation on the two side strands.
fn spaced_joins(path: &[Join], spacing: u16) -> Vec<Join> {
    let length: f64 = path.windows(2).map(|p| distance(p[0][0], p[1][0])).sum();
    // Match the native subdivision stack's maximum of 256 pieces.
    let count = (length / f64::from(spacing)).round().clamp(1., 256.) as usize;
    let mut result = Vec::with_capacity(count + 1);
    result.push(path[0]);
    let mut start = 0.;
    for pair in path.windows(2) {
        let span = distance(pair[0][0], pair[1][0]);
        if span == 0. {
            continue;
        }
        while result.len() < count {
            let target = length * result.len() as f64 / count as f64;
            if target > start + span {
                break;
            }
            result.push(interpolate(pair[0], pair[1], (target - start) / span));
        }
        start += span;
    }
    result.push(*path.last().unwrap());
    result
}

/// Derive variation from the already sampled geometry. Relative positions
/// keep the pattern independent of camera position and of the shared Main RNG.
fn turn_seed(path: &[Join]) -> u32 {
    let origin = path[0][0].point;
    let mut seed = 0x811c9dc5u32;
    for join in path {
        for (p, base) in join[0].point.into_iter().zip(origin) {
            seed = (seed ^ p.wrapping_sub(base) as u32).wrapping_mul(0x01000193);
        }
    }
    seed.max(1)
}

/// Keep the original head, tail, height and depth. Move each interior join
/// perpendicular to its original neighbors, never to a previously moved join.
fn local_turn(
    prev: Knot,
    mut here: Knot,
    next: Knot,
    percent: u16,
    noise: u32,
    side: &mut f64,
) -> Knot {
    let [ax, ay] = prev.point.map(f64::from);
    let [bx, by] = next.point.map(f64::from);
    let [x, y] = here.point.map(f64::from);
    let chord = (bx - ax).hypot(by - ay);
    if chord == 0. || percent == 100 {
        return here;
    }
    let (nx, ny) = ((ay - by) / chord, (bx - ax) / chord);
    let bend = (x - ax) * nx + (y - ay) * ny;
    let gain = (f64::from(percent) - 100.) / 100.;
    let offset = if percent < 100 {
        bend * gain
    } else {
        // Keep the direction of distinct corners. On straight runs favor
        // changing sides, with occasional same-side steps to avoid a sawtooth.
        let span = distance(prev, here)
            .min(distance(here, next))
            .min(chord * 0.5)
            .min(32.);
        if span == 0. {
            return here;
        }
        *side = if bend.abs() > 0.16 * span {
            bend.signum()
        } else if *side == 0. {
            if noise & 1 == 0 { -1. } else { 1. }
        } else if noise & 255 < 184 {
            -*side
        } else {
            *side
        };
        let weight = 0.10 + 0.23 * f64::from(noise >> 16) / 65535.;
        let amplitude = bend.abs().min(0.26 * span).max(weight * span);
        *side * (gain * amplitude).min(0.42 * span)
    };
    here.point = [
        (x + offset * nx).round() as i32,
        (y + offset * ny).round() as i32,
    ];
    here
}

fn emit_turns(path: &[Join], percent: u16, mut emit: impl FnMut(Join, Join)) {
    let mut last = path[0];
    let mut seed = turn_seed(path);
    let mut sides = [0.; 3];
    for triple in path.windows(3) {
        let join = std::array::from_fn(|i| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            local_turn(
                triple[0][i],
                triple[1][i],
                triple[2][i],
                percent,
                seed,
                &mut sides[i],
            )
        });
        emit(last, join);
        last = join;
    }
    emit(last, *path.last().unwrap());
}

fn project([x, y, z]: [i32; 3], camera: [i32; 2]) -> [i32; 2] {
    let (x, y) = crate::util::lepton::absolute_leptons_to_screen(x, y, z);
    [
        (x as i32).wrapping_sub(camera[0]),
        (y as i32).wrapping_sub(camera[1]),
    ]
}

// Native subdivision takes exactly nine ranged samples per split in this
// order. Both the initial geometry and cached visits use the same ranges.
fn split_offsets(main: &MainRngDraws, length: i32, displacement: i32) -> [[i32; 3]; 3] {
    std::array::from_fn(|strand| {
        std::array::from_fn(|_| {
            if strand == 0 && length <= 128 {
                main.ranged(-1, 1)
                    .wrapping_mul(displacement)
                    .wrapping_mul(2)
            } else {
                main.ranged(displacement.wrapping_neg(), displacement)
            }
        })
    })
}

impl ElectricBoltDraw {
    fn visible_length(self, viewport: SurfaceLineViewport) -> Option<i32> {
        let from = [self.from.x, self.from.y, self.from.z];
        let to = [self.to.x, self.to.y, self.to.z];
        let mut clipped_from = project(from, viewport.camera);
        let mut clipped_to = project(to, viewport.camera);
        if viewport.clip[2] <= 0
            || viewport.clip[3] <= 0
            || !clip_line(&mut clipped_from, &mut clipped_to, viewport.clip)
        {
            return None;
        }

        // 4C1FAD..4C1FDE sums x²+z²+y² and uses Sqrt_Approx4CAC40.
        // The existing numeric/table owner preserves that order and conversion.
        let delta: [i32; 3] = std::array::from_fn(|i| from[i].wrapping_sub(to[i]));
        Some(crate::util::native_x87::sqrt_approx_length([
            delta[0], delta[2], delta[1],
        ]))
    }

    /// Cached paths skip geometry, but the shared Main stream still has to
    /// visit the same depth-first split tree, including rejection sampling.
    /// Use the live source and clip gate even if the trail is now stationary.
    pub(crate) fn advance_cached(self, viewport: SurfaceLineViewport, main: &MainRngDraws) {
        fn visit(main: &MainRngDraws, length: i32, displacement: i32, depth: u8) {
            if length <= 64 || depth == 8 {
                return;
            }
            let _ = split_offsets(main, length, displacement);
            for _ in 0..2 {
                visit(main, length >> 1, displacement >> 1, depth + 1);
            }
        }
        if let Some(length) = self.visible_length(viewport) {
            visit(main, length, length.wrapping_mul(23) >> 8, 0);
        }
    }

    /// Reports only manager clip admission. Rejection and zero-length draws
    /// still age in the registry; clipped screen endpoints never replace raw
    /// coordinates passed to the subdivision body.
    #[cfg(test)]
    pub(crate) fn lines(
        self,
        viewport: SurfaceLineViewport,
        palette: ElectricBoltPalette,
        main: &mut MainRngDraws,
        mut emit: impl FnMut(SurfaceLine),
    ) -> bool {
        self.lines_with_heights(viewport, palette, main, |line, _| emit(line))
    }

    pub(crate) fn lines_with_heights(
        self,
        viewport: SurfaceLineViewport,
        palette: ElectricBoltPalette,
        main: &mut MainRngDraws,
        mut emit: impl FnMut(SurfaceLine, Option<[i32; 2]>),
    ) -> bool {
        let Some(length) = self.visible_length(viewport) else {
            return false;
        };
        let from = [self.from.x, self.from.y, self.from.z];
        let to = [self.to.x, self.to.y, self.to.z];
        if length == 0 {
            return true;
        }
        let side_threshold = length.wrapping_mul(102) >> 8;
        let mut current = Piece {
            from: [from; 3],
            to: [to; 3],
            length,
            displacement: length.wrapping_mul(23) >> 8,
            z_adjust: [self.z_adjust, 0],
        };
        let mut pending = [Piece::default(); 8];
        let mut depth = 0;
        let mut first_split = true;
        let outer_color = if self.alternate_color {
            palette.alternate
        } else {
            palette.ordinary
        };
        // Strands 1, 2 and 0 draw colours 1, 2 and 3.
        let overrides = [self.colors[2], self.colors[0], self.colors[1]];
        let palette_words = [palette.center, outer_color, outer_color];
        let strand_blends: [SurfaceLineBlend; 3] = std::array::from_fn(|strand| {
            let custom = overrides[strand];
            let word = palette_words[strand];
            if self.draw_as_laser {
                let rgb = custom.unwrap_or_else(|| RGB565.unpack_rgb8(word));
                SurfaceLineBlend::AddAtPixel(rgb)
            } else {
                SurfaceLineBlend::Replace(custom.map_or(word, |rgb| RGB565.pack_rgb8(rgb)))
            }
        });
        let halo = match strand_blends[0] {
            SurfaceLineBlend::AddAtPixel(rgb) => Some(rgb.map(|channel| channel / 4)),
            _ => None,
        };
        // Always consume exactly the original subdivision requests, even if
        // the renderer later changes the number of segments. The untuned
        // path still streams directly, without allocating a vertex buffer.
        let tuned = self.random_range != 100 || self.segment_length != 0;
        let mut path = Vec::new();
        let join = |points: [[i32; 3]; 3], z: i32| {
            points.map(|p| Knot {
                lift: adjust_for_z_standard(p[2]),
                point: project(p, viewport.camera),
                z: z.wrapping_sub(adjust_for_z_standard(p[2])).wrapping_sub(2),
            })
        };
        let mut draw_segment = |a: Join, b: Join| {
            // 4C2512,4C2627,4C270D: both outer strands precede the center.
            for strand in [1, 2, 0] {
                let line = SurfaceLine {
                    from: a[strand].point,
                    to: b[strand].point,
                    z_adjust: [a[strand].z, b[strand].z],
                    blend: strand_blends[strand],
                };
                // Add a dim row on either side of the center strand. All rows
                // share the bolt lifetime and the ordered laser pixel compositor.
                if let (0, Some(rgb)) = (strand, halo)
                    && line.from != line.to
                {
                    let dx = line.from[0].abs_diff(line.to[0]);
                    let dy = line.from[1].abs_diff(line.to[1]);
                    let axis = usize::from(dx >= dy);
                    for step in [-1, 1] {
                        let mut flank = line;
                        flank.from[axis] = flank.from[axis].wrapping_add(step);
                        flank.to[axis] = flank.to[axis].wrapping_add(step);
                        flank.blend = SurfaceLineBlend::AddAtPixel(rgb);
                        emit(flank, None);
                    }
                }
                emit(line, Some([a[strand].lift, b[strand].lift]));
            }
        };
        loop {
            while current.length > 64 && depth < pending.len() {
                // The original uses ADD/SAR, including negative odd sums and
                // signed32 overflow, for all three midpoint coordinates.
                let mut middle: [[i32; 3]; 3] = std::array::from_fn(|strand| {
                    std::array::from_fn(|axis| {
                        current.from[strand][axis].wrapping_add(current.to[strand][axis]) >> 1
                    })
                });
                if first_split {
                    first_split = false;
                    let trig = crate::util::retail_trig::TrigTable::embedded();
                    // PI at7E44D0. Native4C2151 multiplies the returned table
                    // sine by initial displacement before Math__ftol; the
                    // decompile omits that x87 value's dependency.
                    let pi = X::load_f64(NativeF64Bits::from_bits(0x4009_21fb_5444_2d18))
                        .expect("finite original pi");
                    let wave: [i32; 6] = std::array::from_fn(|i| {
                        let angle = X::div(
                            X::mul(X::load_i32(self.phase), pi),
                            X::load_i32(i as i32 + 7),
                        )
                        .expect("positive bolt wave divisor");
                        X::ftol_i32_low_masked(X::mul(
                            trig.sin_from_table(angle),
                            X::load_i32(current.displacement),
                        ))
                    });
                    let shift = [
                        wave[3].wrapping_add(wave[0]),
                        wave[5].wrapping_add(wave[1]),
                        wave[4]
                            .wrapping_add(current.displacement.wrapping_mul(2))
                            .wrapping_add(wave[2])
                            >> 1,
                    ];
                    for point in &mut middle {
                        for axis in 0..3 {
                            point[axis] = point[axis].wrapping_add(shift[axis]);
                        }
                    }
                }
                let [center_shift, side1, side2] =
                    split_offsets(main, current.length, current.displacement);
                for (coord, shift) in middle[0].iter_mut().zip(center_shift) {
                    *coord = coord.wrapping_add(shift);
                }
                let center = middle[0];
                for (point, offsets) in middle[1..3].iter_mut().zip([side1, side2]) {
                    for ((coord, center_coord), shift) in point.iter_mut().zip(center).zip(offsets)
                    {
                        *coord = if current.length > side_threshold {
                            center_coord.wrapping_add(shift >> 1)
                        } else {
                            coord.wrapping_add(shift)
                        };
                    }
                }
                let middle_z = current.z_adjust[0].wrapping_add(current.z_adjust[1]) >> 1;
                current.length >>= 1;
                current.displacement >>= 1;
                pending[depth] = Piece {
                    from: middle,
                    z_adjust: [middle_z, current.z_adjust[1]],
                    ..current
                };
                depth += 1;
                current.to = middle;
                current.z_adjust[1] = middle_z;
            }
            let a = join(current.from, current.z_adjust[0]);
            let b = join(current.to, current.z_adjust[1]);
            if tuned {
                if path.is_empty() {
                    path.push(a);
                }
                path.push(b);
            } else {
                draw_segment(a, b);
            }
            if depth == 0 {
                break;
            }
            depth -= 1;
            current = pending[depth];
        }
        if tuned {
            if self.segment_length != 0 {
                path = spaced_joins(&path, self.segment_length);
            }
            emit_turns(&path, self.random_range, draw_segment);
        }
        true
    }
}

#[cfg(all(test, any(tests_render_a_r, tests_render_s_z)))]
mod tests {
    use super::*;

    #[test]
    fn local_turn_only_moves_transversely_and_preserves_depth() {
        let knot = |x, y| Knot {
            point: [x, y],
            lift: 23,
            z: 42,
        };
        let turn = |percent| local_turn(knot(2, 3), knot(7, 7), knot(14, 3), percent, 0, &mut 0.);
        assert_eq!(turn(100).point, [7, 7]);
        assert_eq!(turn(150).point, [7, 8]);
        assert_eq!(turn(0).point, [7, 3]);
        assert_eq!(turn(150).z, 42);
        assert_eq!(
            local_turn(knot(0, 0), knot(4, 6), knot(0, 0), 300, 1, &mut 0.).point,
            [4, 6]
        );
    }

    #[test]
    fn straight_runs_gain_irregular_bends_without_camera_drift_or_extra_segments() {
        let render = |camera: i32, percent| {
            let path: Vec<_> = (0..=32)
                .map(|i| {
                    [Knot {
                        point: [i * 16 - camera, 60 - camera],
                        z: -i,
                        lift: 64 - i * 2,
                    }; 3]
                })
                .collect();
            let mut knots = vec![path[0]];
            emit_turns(&path, percent, |a, b| {
                for strand in 0..3 {
                    assert_eq!(knots.last().unwrap()[strand].point, a[strand].point);
                }
                knots.push(b);
            });
            assert_eq!(knots.len(), path.len());
            let mut offsets = Vec::new();
            for (i, join) in knots.iter().enumerate() {
                for knot in join {
                    assert_eq!(knot.point[0], path[i][0].point[0]);
                    assert_eq!(knot.lift, path[i][0].lift);
                    assert_eq!(knot.z, path[i][0].z);
                }
                offsets.push(join.map(|k| k.point[1] - path[i][0].point[1]));
            }
            assert_eq!(offsets[0], [0; 3]);
            assert_eq!(offsets[32], [0; 3]);
            offsets
        };
        assert_eq!(render(0, 100), vec![[0; 3]; 33]);
        let bends = render(0, 230);
        assert_eq!(bends, render(257, 230));
        assert!(
            bends[1..32]
                .iter()
                .flatten()
                .all(|y| (1..=7).contains(&y.abs()))
        );
        assert!(bends.iter().any(|k| k[0] != k[1] && k[0] != k[2]));
        let flips = bends.windows(2).filter(|w| w[0][0] * w[1][0] < 0).count();
        assert!((16..30).contains(&flips));
        let mild = render(0, 165);
        assert!(
            mild.iter()
                .flatten()
                .zip(bends.iter().flatten())
                .all(|(m, b)| m.abs() <= b.abs())
        );
    }

    #[test]
    fn spacing_follows_path_length_and_preserves_branch_joins() {
        let path = [[0, 0], [0, 0], [30, 0], [30, 30]].map(|[x, y]| {
            std::array::from_fn(|i| Knot {
                point: [x + i as i32, y],
                lift: 60 - x - y,
                z: x + y,
            })
        });
        let spaced = spaced_joins(&path, 10);
        assert_eq!(spaced.len(), 7);
        assert_eq!(spaced[3][0].point, [30, 0]);
        for (k, join) in spaced.iter().enumerate() {
            assert_eq!(join[2].point[0], join[0].point[0] + 2);
            assert_eq!(join[2].lift, 60 - k as i32 * 10);
            assert_eq!(join[2].z, k as i32 * 10);
        }
        let mut joins = Vec::new();
        emit_turns(&spaced, 130, |a, b| joins.push((a[0].point, b[0].point)));
        assert_eq!(joins.len(), 6);
        assert!(joins.windows(2).all(|v| v[0].1 == v[1].0));
    }
}
