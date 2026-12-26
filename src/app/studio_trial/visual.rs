//! Only requested, offline trial frames allocate a Visual. The GPU staging
//! buffers are submitted with the observed frame. Mapping, PNG compression and
//! file writes happen afterwards, outside the simulation and draw sequence.
use anyhow::{Context, Result, ensure};
use image::{ExtendedColorType as Pixel, ImageEncoder};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs::File, io::Write, path::Path};

use crate::render::{frame_readback::PendingTextureReadback as Copy, screenshot::READBACK_TIMEOUT};

struct Layer {
    name: &'static str,
    source: &'static str,
    size: [u32; 2],
    readback: Copy,
}

const OPTIONAL: &[&str] = &[
    "surface", "water", "receiver", "emission", "glow", "spill", "beam",
];

#[derive(Default)]
pub(crate) struct Visual {
    layers: Vec<Layer>,
    error: Option<String>,
    pub geometry: Value,
    pub owners: Vec<Value>,
    pub hud: Value,
    pub sources: Value,
    pub receivers: bool,
}

impl Visual {
    pub(crate) fn fail(&mut self, why: &str) {
        self.error.get_or_insert_with(|| why.to_owned());
    }
    pub(crate) fn valid(&mut self, t: &wgpu::Texture) -> bool {
        if self.error.is_some() {
            return false;
        }
        if u64::from(t.width()) * u64::from(t.height()) > 4_194_304
            || t.width() > 8192
            || t.height() > 8192
        {
            self.fail("visual probe exceeds four megapixels");
            return false;
        }
        true
    }

    fn queue(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        name: &'static str,
        source: &'static str,
        t: &wgpu::Texture,
        color: bool,
    ) {
        if !self.valid(t) {
            return;
        }
        let size = [t.width(), t.height()];
        let copy = if color {
            Copy::encode(device, encoder, t, t.format(), size[0], size[1])
        } else {
            Copy::encode_visual(device, encoder, t)
        };
        match copy {
            Ok(readback) => self.layers.push(Layer {
                name,
                source,
                size,
                readback,
            }),
            Err(err) => self.fail(&format!("layer {name}: {err}")),
        }
    }
    pub(crate) fn words(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        name: &'static str,
        source: &'static str,
        t: &wgpu::Texture,
    ) {
        self.queue(device, encoder, name, source, t, false)
    }
    pub(crate) fn scene(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        name: &'static str,
        t: &wgpu::Texture,
    ) {
        self.queue(device, encoder, name, "composition", t, true)
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn sample(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        name: &'static str,
        view: &wgpu::TextureView,
    ) {
        if self.valid(view.texture()) {
            let copy = crate::render::visual_probe::sample(device, encoder, view);
            self.words(device, encoder, name, "textureLoad", &copy)
        }
    }

    pub(super) fn finish(
        mut self,
        dir: &Path,
        tick: u32,
        device: &wgpu::Device,
        submission: wgpu::SubmissionIndex,
        visual_remaining: &mut usize,
    ) -> Result<()> {
        if let Some(err) = self.error {
            anyhow::bail!("visual capture: {err}")
        }
        let mut total = 0usize;
        let mut output = BTreeMap::new();
        let mut visible = None;
        let mut overlaps = Value::Null;
        for layer in self.layers {
            let [width, height] = layer.size;
            let name = layer.name;
            let mut data = layer
                .readback
                .finish(device, submission.clone(), READBACK_TIMEOUT)?;
            let (format, encoding) = match name {
                "depth" => {
                    let mut z = 0;
                    for i in (0..data.len()).step_by(4) {
                        let depth = f32::from_le_bytes(data[i..i + 4].try_into().unwrap());
                        ensure!((0.0..=1.0).contains(&depth), "invalid Depth32Float sample");
                        // Exact inverse of stored_native_depth. Every native
                        // 16-bit value survives the float attachment.
                        data[z..z + 2]
                            .copy_from_slice(&((depth * 65535.).round() as u16).to_ne_bytes());
                        z += 2;
                    }
                    data.truncate(z);
                    (Pixel::L16, "l16")
                }
                "objects" | "shadows" | "bodies" => {
                    encode_mask(&mut data, width, &mut self.owners, name)?;
                    if name == "objects" {
                        visible = Some(data.clone());
                    }
                    if name == "bodies"
                        && let Some(top) = visible.take()
                    {
                        overlaps = overlap_pairs(width, &top, &data)?;
                    }
                    (Pixel::Rgb8, "rgb8")
                }
                "surface" | "water" | "receiver" => (Pixel::Rgba8, "rgba8"),
                "glow" | "spill" | "emission" | "beam" => {
                    if cfg!(target_endian = "big") {
                        for word in data.chunks_exact_mut(2) {
                            word.swap(0, 1);
                        }
                    }
                    (Pixel::Rgba16, "rgba16")
                }
                _ => {
                    for px in data.chunks_exact_mut(4) {
                        px.swap(0, 2);
                        px[3] = 255;
                    }
                    (Pixel::Rgba8, "rgba8")
                }
            };
            let mut png = Vec::new();
            image::codecs::png::PngEncoder::new(&mut png)
                .write_image(&data, width, height, format)?;
            total += png.len();
            ensure!(
                png.len() <= 20 << 20 && total <= 112 << 20,
                "visual frame too large"
            );
            *visual_remaining = visual_remaining
                .checked_sub(png.len())
                .context("visual trial exceeded 128 MiB")?;
            let path = dir.join(format!("frame-{tick:04}-{name}.png"));
            File::create_new(path)?.write_all(&png)?;
            output.insert(
                name,
                json!({"width":width,"height":height,"encoding":encoding,"source":layer.source,
                "sha256":crate::util::sha256::sha256_hex(&png)}),
            );
        }
        let missing = OPTIONAL
            .iter()
            .filter(|name| !output.contains_key(**name))
            .collect::<Vec<_>>();
        let report = json!({
            "version":1,"frame":tick,"geometry":self.geometry,"owners":self.owners,"hud":self.hud,
            "layers":output,"missing":missing,"lightSources":self.sources,"overlaps":overlaps,
            "basis":"GPU Display replay in draw order against settled tactical Z. Excludes line effects, UI and terrain edits.",
        });
        let bytes = serde_json::to_vec(&report)?;
        ensure!(bytes.len() <= 4 << 20, "visual manifest over 4 MiB");
        *visual_remaining = visual_remaining
            .checked_sub(bytes.len())
            .context("visual trial exceeded 128 MiB")?;
        let path = dir.join(format!("frame-{tick:04}-visual.json"));
        File::create_new(path)?.write_all(&bytes)?;
        Ok(())
    }
}

/// One 24-bit index references the frame's full display key. Report exact
/// visible bounds and coverage, including owners spanning multiple pieces.
fn encode_mask(data: &mut Vec<u8>, width: u32, owners: &mut [Value], layer: &str) -> Result<()> {
    let mut bounds = vec![[u32::MAX, u32::MAX, 0, 0, 0]; owners.len()];
    let mut bytes = 0;
    for i in (0..data.len()).step_by(4) {
        let index = u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
        if index != 0 {
            let b = bounds
                .get_mut(index as usize - 1)
                .context("unknown owner index")?;
            let k = (i / 4) as u32;
            let (x, y) = (k % width, k / width);
            b[0] = b[0].min(x);
            b[1] = b[1].min(y);
            b[2] = b[2].max(x + 1);
            b[3] = b[3].max(y + 1);
            b[4] += 1;
        }
        data[bytes..bytes + 3].copy_from_slice(&index.to_le_bytes()[..3]);
        bytes += 3;
    }
    data.truncate(bytes);
    for (owner, [x, y, x2, y2, count]) in owners.iter_mut().zip(bounds) {
        if count > 0 {
            owner[match layer {
                "shadows" => "shadow",
                "bodies" => "bodyCoverage",
                _ => "coverage",
            }] = json!({"pixels":count,"rect":[x,y,x2-x,y2-y]});
        }
    }
    Ok(())
}

/// Report an actual intersecting pixel, not the centre of a bounding
/// rectangle (it might be transparent). The index pair is local to one frame.
fn overlap_pairs(width: u32, front: &[u8], bodies: &[u8]) -> Result<Value> {
    ensure!(
        front.len() == bodies.len() && width > 0,
        "overlay extent mismatch"
    );
    let id = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], 0]);
    let mut pairs = BTreeMap::new();
    let mut skipped = false;
    for (i, (a, b)) in front
        .chunks_exact(3)
        .zip(bodies.chunks_exact(3))
        .enumerate()
    {
        let key = (id(a), id(b));
        if key.0 == 0 || key.1 == 0 || key.0 == key.1 {
            continue;
        }
        if pairs.len() >= 1024 && !pairs.contains_key(&key) {
            skipped = true;
            continue;
        }
        let pixel = [i as u32 % width, i as u32 / width];
        let report = pairs.entry(key).or_insert((0u32, pixel));
        report.0 += 1;
    }
    let mut pairs = pairs.into_iter().collect::<Vec<_>>();
    pairs.sort_by_key(|(_, (count, _))| std::cmp::Reverse(*count));
    let rows=pairs.iter().take(128).map(|((front,body),(pixels,at))|
        json!({"front":front,"body":body,"pixels":pixels,"composition":at})
    ).collect::<Vec<_>>();
    Ok(json!({"pairs":rows,"truncated":skipped||pairs.len()>128}))
}

#[cfg(all(test, tests_app))]
mod tests {
    use super::*;
    #[test]
    fn trial_mask_preserves_ids_and_exact_visible_bounds() -> Result<()> {
        let mut owners = vec![json!({}); 257];
        let mut data = [1u32, 0, 257, 1, 257, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        encode_mask(&mut data, 3, &mut owners, "objects")?;
        assert_eq!(owners[0]["coverage"]["rect"], json!([0, 0, 1, 2]));
        assert_eq!(owners[256]["coverage"]["rect"], json!([1, 0, 2, 2]));
        assert_eq!(owners[256]["coverage"]["pixels"], 2);
        assert_eq!(&data[6..9], &[1, 1, 0]);
        let mut bodies = data.clone();
        bodies[6..9].copy_from_slice(&[1, 0, 0]);
        let pairs = overlap_pairs(3, &data, &bodies)?;
        assert_eq!(
            pairs["pairs"][0],
            json!({"front":257,"body":1,"pixels":1,"composition":[2,0]})
        );
        assert!(encode_mask(&mut vec![1, 0, 0, 0], 1, &mut [], "objects").is_err());
        Ok(())
    }
}
