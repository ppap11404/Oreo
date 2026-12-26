//! CPU geometry checks, separate from the game's renderer and the visual
//! regression path. One fixed scale across all views makes axis or pivot
//! mistakes visible. None of this art is fed back into the running game.
use super::*;
use vera20k_core::assets::{
    hva_file::HvaFile,
    model_file::{AlphaMode, Model, ModelPrimitive, transform_point},
    vxl_file::{VxlFile, VxlLimb},
};

const SIDE: usize = 256;
const MAX_SPANS: usize = 8 << 20;
const MAX_DRAWS: usize = 64 << 20;
const ANGLES: [f32; 4] = [45., 135., 225., 315.];

#[derive(Clone, Copy)]
struct Bounds {
    min: [f32; 3],
    max: [f32; 3],
}
impl Bounds {
    fn new() -> Self {
        Self {
            min: [f32::INFINITY; 3],
            max: [f32::NEG_INFINITY; 3],
        }
    }
    fn add(&mut self, p: [f32; 3]) -> Result<()> {
        for (i, v) in p.into_iter().enumerate() {
            ensure!(
                v.is_finite() && v.abs() <= 1.0e10,
                "invalid or excessive transformed coordinate"
            );
            self.min[i] = self.min[i].min(v);
            self.max[i] = self.max[i].max(v);
        }
        Ok(())
    }
}

struct View {
    origin: [f32; 3],
    scale: f32,
    sin: f32,
    cos: f32,
    image: RgbaImage,
    z: Vec<f32>,
    remaining: usize,
}
impl View {
    fn new(b: Bounds, angle: f32) -> Result<Self> {
        let diag = (0..3)
            .map(|k| (b.max[k] - b.min[k]).powi(2))
            .sum::<f32>()
            .sqrt();
        ensure!(
            diag.is_finite() && diag >= 1e-6,
            "model has no measurable extent"
        );
        let scale = (SIDE as f32 - 16.) / diag;
        let origin = std::array::from_fn(|k| (b.min[k] + b.max[k]) * 0.5);
        let (sin, cos) = angle.to_radians().sin_cos();
        Ok(Self {
            origin,
            scale,
            sin,
            cos,
            image: RgbaImage::new(SIDE as u32, SIDE as u32),
            z: vec![f32::NEG_INFINITY; SIDE * SIDE],
            remaining: MAX_DRAWS / 4,
        })
    }
    fn project(&self, point: [f32; 3]) -> [f32; 3] {
        let [x, y, z] = std::array::from_fn(|k| (point[k] - self.origin[k]) * self.scale);
        let depth = x * self.sin + y * self.cos;
        let c = SIDE as f32 * 0.5;
        [
            c + x * self.cos - y * self.sin,
            c + depth * 0.5 - z * 0.8660254,
            depth * 0.8660254 + z * 0.5,
        ]
    }
    fn bounds(&mut self, verts: &[[f32; 3]], padding: f32) -> Result<[usize; 4]> {
        let mut lo = [SIDE; 2];
        let mut hi = [0; 2];
        for p in verts {
            for i in 0..2 {
                lo[i] = lo[i].min(((p[i] - padding).floor() as usize).min(SIDE));
                hi[i] = hi[i].max(((p[i] + padding).ceil() as usize).min(SIDE));
            }
        }
        self.remaining = self
            .remaining
            .checked_sub((hi[0] - lo[0]) * (hi[1] - lo[1]))
            .context("model exceeds preview raster budget")?;
        Ok([lo[0], lo[1], hi[0], hi[1]])
    }
    fn plot(&mut self, x: usize, y: usize, z: f32, c: [u8; 4]) {
        if c[3] > 0 && z > self.z[y * SIDE + x] {
            self.z[y * SIDE + x] = z;
            self.image.put_pixel(x as u32, y as u32, Rgba(c));
        }
    }
    fn point(&mut self, p: [f32; 3], size: f32, color: [u8; 4]) -> Result<()> {
        let screen = self.project(p);
        let radius = (size * self.scale * 0.6).clamp(0.6, 12.);
        let [left, top, right, bottom] = self.bounds(&[screen], radius)?;
        for y in top..bottom {
            for x in left..right {
                if (x as f32 + 0.5 - screen[0]).abs() <= radius
                    && (y as f32 + 0.5 - screen[1]).abs() <= radius
                {
                    self.plot(x, y, screen[2], color);
                }
            }
        }
        Ok(())
    }
    fn triangle(
        &mut self,
        model: &Model,
        part: &ModelPrimitive,
        ids: [usize; 3],
        positions: [[f32; 3]; 3],
    ) -> Result<()> {
        let [a, b, c] = positions.map(|p| self.project(p));
        let edge = |a: [f32; 3], b: [f32; 3], x: f32, y: f32| {
            (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
        };
        let area = edge(a, b, c[0], c[1]);
        if area.abs() <= 1.0e-5 {
            return Ok(());
        }
        let dx = (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]);
        let dy = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
        let light = 0.4
            + 0.6
                * ((-0.4 * dx - 0.5 * dy + 0.76 * area).abs()
                    / (dx * dx + dy * dy + area * area).sqrt())
                .min(1.);
        let [left, top, right, bottom] = self.bounds(&[a, b, c], 0.)?;
        let mat = part.material.and_then(|i| model.materials.get(i));
        let texture = mat
            .and_then(|m| m.base_color_texture)
            .and_then(|t| model.images.get(t.image));
        let tint = mat.map_or([1.; 4], |m| m.base_color_factor);
        let mode = mat.map_or(AlphaMode::Opaque, |m| m.alpha_mode);
        for y in top..bottom {
            for x in left..right {
                let (u, v) = (x as f32 + 0.5, y as f32 + 0.5);
                let w = [
                    edge(b, c, u, v) / area,
                    edge(c, a, u, v) / area,
                    edge(a, b, u, v) / area,
                ];
                if w.iter().any(|&t| t < 0.) {
                    continue;
                }
                let z = w[0] * a[2] + w[1] * b[2] + w[2] * c[2];
                if z <= self.z[y * SIDE + x] {
                    continue;
                }
                let interp = |f: &dyn Fn(usize) -> f32| {
                    w[0] * f(ids[0]) + w[1] * f(ids[1]) + w[2] * f(ids[2])
                };
                let mut color = tint;
                if let Some(colors) = &part.colors {
                    for (k, c) in color.iter_mut().enumerate() {
                        *c *= interp(&|i| colors[i][k]);
                    }
                }
                if let (Some(t), Some(uv)) = (texture, &part.uvs) {
                    let coord = |axis: usize, n: u32| {
                        ((interp(&|i| uv[i][axis]).rem_euclid(1.) * n as f32) as u32).min(n - 1)
                    };
                    let start = 4 * (coord(1, t.height) * t.width + coord(0, t.width)) as usize;
                    for (k, c) in color.iter_mut().enumerate() {
                        *c *= f32::from(t.rgba[start + k]) / 255.;
                    }
                }
                if mode == AlphaMode::Mask && color[3] < mat.unwrap().alpha_cutoff {
                    continue;
                }
                if mode != AlphaMode::Blend {
                    color[3] = 1.;
                }
                for c in &mut color[..3] {
                    *c *= light;
                }
                self.plot(x, y, z, color.map(|c| (c * 255.).round() as u8));
            }
        }
        Ok(())
    }
}

fn sheet(bounds: Bounds, mut paint: impl FnMut(&mut View) -> Result<()>) -> Result<RgbaImage> {
    let mut out = RgbaImage::new(SIDE as u32 * 2, SIDE as u32 * 2);
    for (i, yaw) in ANGLES.into_iter().enumerate() {
        let mut view = View::new(bounds, yaw)?;
        paint(&mut view)?;
        image::imageops::replace(
            &mut out,
            &view.image,
            ((i % 2) * SIDE) as i64,
            ((i / 2) * SIDE) as i64,
        );
    }
    Ok(out)
}

pub(super) fn glb(bytes: &[u8], p: &Value) -> Result<Preview> {
    let model = Model::from_glb(bytes)?;
    let animation = model.animations.first();
    let frame = choose(p, animation.map_or(1, |a| a.frame_count() as usize))?;
    let seconds = animation
        .filter(|_| p.get("frame").is_some())
        .map(|a| a.frame_time(frame as u32));
    let pose = seconds.map_or_else(
        || {
            (0..model.nodes.len())
                .map(|i| model.rest_world_matrix(i))
                .collect::<Vec<_>>()
        },
        |s| model.animated_world_matrices(0, s),
    );
    let mut bounds = Bounds::new();
    let mut parts = Vec::new();
    let (mut vertices, mut triangles, mut no_normals, mut no_uv) = (0usize, 0usize, 0, 0);
    for (node, transform) in model.nodes.iter().zip(&pose) {
        let Some(mesh) = node.mesh.and_then(|i| model.meshes.get(i)) else {
            continue;
        };
        for part in &mesh.primitives {
            vertices += part.positions.len();
            triangles += part.indices.len() / 3;
            ensure!(
                vertices <= 1 << 20 && triangles <= 1 << 20 && parts.len() < 8192,
                "GLB scene instancing exceeds preview limit"
            );
            let mut positions = Vec::with_capacity(part.positions.len());
            for &pos in &part.positions {
                let [x, y, z] = transform_point(transform, pos);
                let point = [x, -z, y];
                bounds.add(point)?;
                positions.push(point);
            }
            no_normals += usize::from(part.normals.is_none());
            no_uv += usize::from(part.uvs.is_none());
            parts.push((part, positions));
        }
    }
    let image = sheet(bounds, |view| {
        for (part, positions) in &parts {
            for triangle in part.indices.as_chunks::<3>().0 {
                let ids = triangle.map(|v| v as usize);
                view.triangle(&model, part, ids, ids.map(|i| positions[i]))?;
            }
        }
        Ok(())
    })?;
    let clips = model
        .animations
        .iter()
        .take(32)
        .map(|a| {
            json!({"name":a.name.as_deref().map(|s|s.chars().take(64).collect::<String>()),
        "frames":a.frame_count(),"seconds":a.duration})
        })
        .collect::<Vec<_>>();
    Ok(Preview {
        image,
        data: json!({
            "nodes":model.nodes.len(),"meshes":model.meshes.len(),"parts":parts.len(),"vertices":vertices,
            "triangles":triangles,"noUv":no_uv,"noNormals":no_normals,"textures":model.images.len(),
            "materials":model.materials.len(),"animations":model.animations.len(),"clips":clips,
            "clip":seconds.map(|_|0),"time":seconds,"frame":seconds.map(|_|frame),
            "boundsZUp":[bounds.min,bounds.max],"yaw":ANGLES,
            "basis":"CPU check of all mesh nodes, four orthographic views. Nearest base textures and vertex tint with flat lighting; blended surfaces show nearest fragment."
        }),
    })
}

// The generic runtime reader reconstructs each referenced span, including
// shared columns. Cap expanded work before handing it a user-selected file.
// This also bounds malformed runs that never advance Z.
fn limit_voxels(bytes: &[u8]) -> Result<()> {
    let d = |at| u32_at(bytes, at).map(|n| n as usize);
    let (pages, limbs, tails, body) = (d(16)?, d(20)?, d(24)?, d(28)?);
    ensure!(
        pages <= 64
            && (1..=128).contains(&limbs)
            && (1..=128).contains(&tails)
            && body <= bytes.len(),
        "invalid VXL layout"
    );
    let start = 32 + 770 * pages;
    let base = start + 28 * limbs;
    let tail = base + body;
    ensure!(tail + 92 * tails <= bytes.len(), "truncated VXL sections");
    let mut grid = 0;
    let mut work = 0;
    for i in 0..limbs {
        let at = d(start + 28 * i + 16)?;
        ensure!(at < tails, "missing VXL tail");
        let t = tail + 92 * at;
        let (x, y, z) = (
            bytes[t + 88] as usize,
            bytes[t + 89] as usize,
            bytes[t + 90] as usize,
        );
        grid += x * y * z;
        ensure!(
            x * y * z != 0 && grid <= MAX_SPANS,
            "invalid or excessive voxel grid"
        );
        let offsets = d(t)?;
        let values = d(t + 8)?;
        ensure!(
            offsets <= body && values <= body && offsets + 4 * x * y <= body,
            "invalid column table"
        );
        for j in 0..x * y {
            let offset = d(base + offsets + 4 * j)?;
            if offset > i32::MAX as usize {
                continue;
            }
            let mut cursor = base + values + offset;
            let mut level = 0;
            while level < z {
                ensure!(cursor + 3 <= tail, "truncated VXL run");
                let skip = usize::from(bytes[cursor]);
                let count = usize::from(bytes[cursor + 1]);
                level += skip + count;
                cursor += 3 + 2 * count;
                work += 1;
                ensure!(
                    cursor <= tail && work <= MAX_SPANS,
                    "excessive or incomplete VXL spans"
                );
            }
        }
    }
    Ok(())
}

struct Section<'a> {
    limb: &'a VxlLimb,
    transform: Option<&'a [f32; 12]>,
    size: [f32; 3],
    scale: f32,
}
impl Section<'_> {
    fn at(&self, index: [f32; 3]) -> [f32; 3] {
        let p: [f32; 3] = std::array::from_fn(|i| self.limb.bounds[i] + self.size[i] * index[i]);
        if let Some(m) = self.transform {
            std::array::from_fn(|i| {
                m[4 * i] * p[0]
                    + m[4 * i + 1] * p[1]
                    + m[4 * i + 2] * p[2]
                    + m[4 * i + 3] * self.scale
            })
        } else {
            p
        }
    }
}

pub(super) fn voxel(
    files: &ContextFiles<'_>,
    stem: &str,
    ext: &str,
    bytes: &[u8],
    p: &Value,
    pal: Option<&Palette>,
) -> Result<Preview> {
    let companion = files.companion(stem, if ext == "vxl" { "hva" } else { "vxl" });
    let buffer = companion
        .map(|s| files.read(s, if ext == "vxl" { 8 << 20 } else { 64 << 20 }))
        .transpose()?;
    let (raw, hva) = if ext == "vxl" {
        (bytes, buffer.as_deref())
    } else {
        (
            buffer
                .as_deref()
                .context("declare a VXL with the same stem as this HVA")?,
            Some(bytes),
        )
    };
    limit_voxels(raw)?;
    let vxl = VxlFile::from_bytes(raw)?;
    let hva = if let Some(data) = hva {
        ensure!(
            data.len() <= 8 << 20 && u32_at(data, 20)? == vxl.limb_count,
            "HVA/VXL section count mismatch or HVA too large"
        );
        let parsed = HvaFile::from_bytes(data)?;
        ensure!(
            parsed.transforms.iter().flatten().all(|v| v.is_finite()),
            "non-finite HVA transform"
        );
        Some(parsed)
    } else {
        None
    };
    let frames = hva.as_ref().map_or(1, |h| h.frame_count as usize);
    let frame = choose(p, frames)?;
    let mut bounds = Bounds::new();
    let mut sections = Vec::new();
    let mut details = Vec::new();
    let mut total = 0usize;
    let mut mode_errors = 0;
    for (i, limb) in vxl.limbs.iter().enumerate() {
        let grid = [limb.size_x, limb.size_y, limb.size_z].map(f32::from);
        let size = std::array::from_fn(|k| (limb.bounds[k + 3] - limb.bounds[k]) / grid[k]);
        let transform = hva
            .as_ref()
            .and_then(|h| h.get_transform(frame as u32, i as u32));
        let section = Section {
            limb,
            transform,
            size,
            scale: vxl.limbs[0].scale,
        };
        for k in 0..8 {
            bounds.add(section.at(std::array::from_fn(|j| {
                if k & (1 << j) != 0 { grid[j] } else { 0. }
            })))?;
        }
        total += limb.voxels.len();
        ensure!(total <= 2 << 20, "over two million occupied voxels");
        let max_index = match limb.normals_mode {
            2 => 36,
            4 => 245,
            _ => 0,
        };
        let bad = limb
            .voxels
            .iter()
            .filter(|v| v.normal_index >= max_index)
            .count();
        mode_errors += bad;
        details.push(json!({"name":limb.name,"grid":grid,"voxels":limb.voxels.len(),
            "mode":limb.normals_mode,"invalidNormals":bad,"bounds":limb.bounds,
            "hvaNameMatches":hva.as_ref().map(|h|h.section_names[i].eq_ignore_ascii_case(&limb.name))}));
        sections.push(section);
    }
    let embedded =
        VxlFile::embedded_palette(raw).filter(|page| page.iter().flatten().any(|v| *v != 0));
    let source = if pal.is_some() {
        "declared PAL"
    } else if embedded.is_some() {
        "embedded VXL preview palette"
    } else {
        "grayscale index ramp"
    };
    let image = sheet(bounds, |view| {
        for section in &sections {
            let size = section.size.into_iter().map(f32::abs).fold(0., f32::max);
            for v in &section.limb.voxels {
                let point = section.at([v.x, v.y, v.z].map(|i| f32::from(i) + 0.5));
                let index = v.color_index;
                let [r, g, b] = if let Some(palette) = pal {
                    let c = palette.color(index);
                    [c.r, c.g, c.b]
                } else if let Some(table) = embedded {
                    table[index as usize]
                } else {
                    [index; 3]
                };
                view.point(point, size, [r, g, b, 255])?;
            }
        }
        Ok(())
    })?;
    Ok(Preview {
        image,
        data: json!({"basis":"CPU projection of occupied voxel centres, using limb bounds and paired HVA when present. No VPL or theater shading.",
        "companion":companion,"companionSha256":buffer.as_ref().map(|b|sha256_hex(b)),"sections":details,"voxels":total,
        "boundsZUp":[bounds.min,bounds.max],"frame":frame,"frames":frames,"invalidNormals":mode_errors,
        "yaw":ANGLES,"palette":source}),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visual_voxel_expansion_and_raster_budget() -> Result<()> {
        let mut data = vec![0u8; 32 + 28 + 13 + 92];
        for (at, v) in [(20, 1u32), (24, 1), (28, 13), (77, 4), (81, 8)] {
            data[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        data[68..73].copy_from_slice(&[0, 1, 10, 12, 1]);
        data[161..].copy_from_slice(&[1, 1, 1, 4]);
        limit_voxels(&data)?;
        data[161..].copy_from_slice(&[255, 255, 255, 4]);
        assert!(limit_voxels(&data).is_err());
        assert!(limit_voxels(&[]).is_err());
        let mut bounds = Bounds::new();
        assert!(bounds.add([0., f32::NAN, 1.]).is_err());
        bounds.add([0.; 3])?;
        bounds.add([1.; 3])?;
        let mut view = View::new(bounds, 45.)?;
        view.remaining = 1;
        assert!(view.point([0.5; 3], 1., [255; 4]).is_err());
        Ok(())
    }
}
