//! Bounded readers for the optional desktop graphics report. The engine writes
//! only into the private trial. No request can supply an arbitrary input or
//! output path, ask for a live match, or reach an external image decoder.
use super::*;
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use std::io::Cursor;

mod assets;
mod hud;
#[cfg(test)]
mod tests;
pub(super) use assets::asset;

const PIXELS: u64 = 4_194_304;
const PNG_LIMIT: usize = 20 << 20;
const META_LIMIT: usize = 4 << 20;
const LAYERS: &[(&str, &str)] = &[
    ("depth", "l16"),
    ("objects", "rgb8"),
    ("bodies", "rgb8"),
    ("shadows", "rgb8"),
    ("surface", "rgba8"),
    ("water", "rgba8"),
    ("emission", "rgba16"),
    ("glow", "rgba16"),
    ("spill", "rgba16"),
    ("beam", "rgba16"),
    ("base", "rgba8"),
    ("lit", "rgba8"),
    ("world", "rgba8"),
    ("ground", "rgba8"),
    ("receiver", "rgba8"),
];

pub(super) fn describe() -> Value {
    json!({
        "version":1,
        "capture":"Set visual=true and 1..4 captures in a trial.run scenario. Read captures[i].visual.trial. No live or online collection.",
        "coordinates":"Pixel origin is top-left. point=[x,y] is always in final screenshot pixels. rect=[left,top,width,height] is in native layer pixels. geometry.origin maps composition pixels into final. Bloom buffers may be smaller.",
        "layers":{
            "final":"Presented image including UI",
            "ground":"Before current buildings and dynamic objects",
            "base":"World after object sweep, before post effects",
            "lit":"Post effects before battlefield AA and status",
            "world":"Battlefield before screen-fixed UI",
            "depth":"GPU native stored unsigned Z. Lower is closer. Empty=65535. Not physical height.",
            "objects":"GPU diagnostic replay of retained Display sprites, against the settled world Z. Index into owners. Not a simulation handle or mouse hit.",
            "bodies":"Replay of units, buildings and terrain objects without animation overlays. Settled Z still applies. Compare with objects to inspect coverage.",
            "shadows":"Shadow coverage replay, separate from body ownership",
            "surface":"Visible model normal code and estimated lift. A zero code has no model normal. 255 denotes an unlit material.",
            "receiver":"Building receiver normal and height classification sampled from the lighting atlas",
            "water":"Terrain material and elevation before objects. Hidden, dry, shore and water distinguished.",
            "emission":"Linear raw animation/beam emission, half-resolution",
            "glow":"Blurred tight halo, half-resolution",
            "spill":"Wide spill input, coarse resolution",
            "beam":"GPU line-light response using visible surface, 3D segment and facing. Linear, before material tint, visibility and global bloom.",
            "lightDelta":"Absolute base vs lit colour difference. Includes active filters.",
            "uiDelta":"Absolute world vs presented composition. Includes overlays, cursor and text.",
            "uiBounds":"Projected gameplay paint and hit rectangles over the final image; excludes the stock sidebar's controls."
        },
        "optional":"Absent GPU inputs are reported as unavailable, never taken from a previous frame.",
        "selection":"Use an owner index returned by visual.inspect point, not an external entity reference. entity filters that owner on final or a composition layer.",
        "compare":"Mean, peak and changed pixel count compare the same layer rectangle. Zero tolerance includes any changed native value. A positive tolerance compares preview channels on a shared scale. Raw data changes are reported separately.",
        "assets":assets::describe(),
        "example":{"trial":"Trial-ABCD","frame":25,"point":[500,340],"layer":"depth"}
    })
}

fn path_name(frame: u32, layer: &str) -> String {
    if layer == "final" {
        format!("frame-{frame:04}.png")
    } else if layer == "meta" {
        format!("frame-{frame:04}-visual.json")
    } else {
        format!("frame-{frame:04}-{layer}.png")
    }
}
fn checked_size(w: u32, h: u32) -> Result<()> {
    ensure!(
        w > 0 && h > 0 && w <= 8192 && h <= 8192 && u64::from(w) * u64::from(h) <= PIXELS,
        "invalid image size {w}x{h}"
    );
    Ok(())
}
fn dimensions(png: &[u8]) -> Result<(u32, u32)> {
    ensure!(
        png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() >= 33 && &png[12..16] == b"IHDR",
        "invalid PNG header"
    );
    let be = |at| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    let (w, h) = (be(16), be(20));
    checked_size(w, h)?;
    Ok((w, h))
}
fn decode_png(png: &[u8]) -> Result<DynamicImage> {
    let size = dimensions(png)?;
    let mut reader = image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(size.0);
    limits.max_image_height = Some(size.1);
    limits.max_alloc = Some(72 << 20);
    reader.limits(limits);
    let img = reader.decode()?;
    ensure!(img.dimensions() == size, "PNG dimensions mismatch");
    Ok(img)
}
fn write_png(dir: &Path, stem: &str, image: &RgbaImage) -> Result<String> {
    // Repeating an identical probe creates no further files. Restrict
    // published previews to a finite, disposable cache per artifact folder.
    ensure!(plain(dir)?.is_dir(), "not a preview directory");
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png)?;
    let bytes = out.into_inner();
    ensure!(bytes.len() <= PNG_LIMIT, "preview exceeds output limit");
    let hash = sha256_hex(&bytes);
    let name = format!("{stem}{hash}.png");
    let path = dir.join(&name);
    if check_path(dir, Path::new(&name), true)? {
        ensure!(
            bytes == read_bounded(&path, PNG_LIMIT)?,
            "existing preview was modified"
        );
    } else {
        let (mut count, mut used) = (0u64, bytes.len() as u64);
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let file = entry.file_name();
            let s = file.to_string_lossy();
            if ["inspect-", "diff-", "asset-"]
                .iter()
                .any(|stem| s.starts_with(stem))
                && s.ends_with(".png")
            {
                count += 1;
                used = used.saturating_add(plain(&entry.path())?.len());
                ensure!(
                    count < 128 && used <= 256 << 20,
                    "preview budget exhausted in {}; clear generated previews first",
                    pretty(dir)
                );
            }
        }
        put_file(dir, Path::new(&name), &bytes)?;
    }
    Ok(pretty(&path))
}

fn folder(root: &Path, name: &str) -> Result<PathBuf> {
    let tag = name
        .strip_prefix("Trial-")
        .context("expected Trial-* folder name")?;
    ensure!(
        !tag.is_empty()
            && tag.len() <= 80
            && tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        "invalid trial id"
    );
    let path = root.join(name);
    ensure!(
        plain(root)?.is_dir() && plain(&path)?.is_dir(),
        "not a trial folder"
    );
    Ok(path)
}
fn read_metadata(dir: &Path, frame: u32) -> Result<(Vec<u8>, Value)> {
    let raw = read_bounded(&dir.join(path_name(frame, "meta")), META_LIMIT)?;
    let meta: Value = serde_json::from_slice(&raw)?;
    ensure!(
        meta["version"] == 1 && meta["frame"] == frame && meta["owners"].is_array(),
        "invalid visual report"
    );
    let owners = meta["owners"].as_array().unwrap();
    ensure!(
        owners.len() <= 10_000
            && owners.iter().enumerate().all(|(i, o)| o["index"] == i + 1
                && o["display"]
                    .as_str()
                    .is_some_and(|s| s.parse::<u64>().is_ok())),
        "invalid owner table"
    );
    let [w, h]: [u32; 2] = serde_json::from_value(meta["geometry"]["size"].clone())?;
    checked_size(w, h)?;
    let [ox, oy]: [u32; 2] = serde_json::from_value(meta["geometry"]["origin"].clone())?;
    ensure!(ox <= 8192 && oy <= 8192, "invalid composition origin");
    let layers = meta["layers"].as_object().context("missing layers")?;
    for (name, layer) in layers {
        let scale = match name.as_str() {
            "glow" | "emission" => 2,
            "spill" => 8,
            _ => 1,
        };
        ensure!(
            layer["width"] == w.div_ceil(scale) && layer["height"] == h.div_ceil(scale),
            "unexpected {name} layer dimensions"
        );
    }
    for k in layers.keys() {
        ensure!(
            LAYERS.iter().any(|(name, _)| *name == k),
            "unknown layer {k}"
        );
    }
    for k in ["depth", "objects", "base", "lit", "world"] {
        ensure!(layers.contains_key(k), "missing required GPU layer {k}");
    }
    Ok((raw, meta))
}

pub(in super::super) fn presented(png: &[u8]) -> Result<Value> {
    let (width, height) = dimensions(png)?;
    Ok(json!({"width":width, "height":height, "sha256":sha256_hex(png)}))
}

pub(in super::super) fn collect(
    tmp: &Path,
    artifacts: &Path,
    frame: u32,
    screen: &Value,
) -> Result<Value> {
    let (_, mut meta) = read_metadata(tmp, frame)?;
    let mut names = vec!["final"];
    let w = serde_json::from_value(screen["width"].clone())?;
    let h = serde_json::from_value(screen["height"].clone())?;
    let [x, y]: [u32; 2] = serde_json::from_value(meta["geometry"]["origin"].clone())?;
    let [cw, ch]: [u32; 2] = serde_json::from_value(meta["geometry"]["size"].clone())?;
    ensure!(
        fits([x, y, cw, ch], (w, h)),
        "composition exceeds presented frame"
    );
    meta["presented"] = screen.clone();
    let mut total = 0usize;
    for &(layer, encoding) in LAYERS {
        let l = &meta["layers"][layer];
        if l.is_null() {
            continue;
        }
        let name = path_name(frame, layer);
        let png = read_bounded(&tmp.join(&name), PNG_LIMIT)?;
        total += png.len();
        ensure!(total <= 112 << 20, "visual frame over 112 MiB");
        let (w, h) = dimensions(&png)?;
        let expected = match encoding {
            "l16" => [16, 0],
            "rgb8" => [8, 2],
            "rgba8" => [8, 6],
            "rgba16" => [16, 6],
            _ => unreachable!(),
        };
        ensure!(
            l["width"] == w
                && l["height"] == h
                && l["encoding"] == encoding
                && png[24..26] == expected,
            "GPU output {layer} does not match its manifest"
        );
        ensure!(
            l["sha256"] == sha256_hex(&png),
            "corrupt GPU readback {layer}"
        );
        put_file(artifacts, Path::new(&name), &png)?;
        names.push(layer);
    }
    let name = path_name(frame, "meta");
    let raw = serde_json::to_vec(&meta)?;
    ensure!(raw.len() <= META_LIMIT, "visual manifest too large");
    put_file(artifacts, Path::new(&name), &raw)?;
    Ok(json!({
        "trial":artifacts.file_name().and_then(|s|s.to_str()),"frame":frame,
        "manifest":pretty(&artifacts.join(name)),"manifestSha256":sha256_hex(&raw),"layers":names,
        "bytes":total+raw.len(),"presented":meta["presented"],
        "owners":meta["owners"].as_array().unwrap().len(),"geometry":meta["geometry"],
        "missing":meta["missing"],"lightSources":meta["lightSources"],"overlaps":meta["overlaps"]
    }))
}

struct Capture {
    dir: PathBuf,
    frame: u32,
    meta: Value,
    screen: Value,
}
impl Capture {
    fn open(root: &Path, id: &str, frame: u32) -> Result<Self> {
        let dir = folder(root, id)?;
        let report: Value =
            serde_json::from_slice(&read_bounded(&dir.join("report.json"), 8 << 20)?)?;
        let mut matches = report["captures"]
            .as_array()
            .context("missing captures")?
            .iter()
            .filter(|c| c["frame"] == frame);
        let capture = matches
            .next()
            .with_context(|| format!("this report has no frame {frame}"))?;
        ensure!(
            matches.next().is_none() && capture["captured"] == true,
            "absent or duplicate capture"
        );
        let screen = json!({"width":capture["width"], "height":capture["height"],
            "sha256":field(capture,"sha256").context("unverified capture, rerun the trial")?});
        // Whether this frame includes diagnostic layers is part of the report.
        // Never silently downgrade a damaged capture or adopt a stray manifest.
        let visual = &capture["visual"];
        let exists = check_path(&dir, Path::new(&path_name(frame, "meta")), true)?;
        ensure!(
            exists == !visual.is_null(),
            "visual manifest does not match capture type"
        );
        let meta = if exists {
            let (bytes, meta) = read_metadata(&dir, frame)?;
            ensure!(
                visual["trial"] == id
                    && visual["frame"] == frame
                    && visual["manifestSha256"] == sha256_hex(&bytes)
                    && visual["presented"] == screen
                    && meta["presented"] == screen,
                "modified visual manifest"
            );
            meta
        } else {
            Value::Null
        };
        Ok(Self {
            dir,
            frame,
            meta,
            screen,
        })
    }
    fn native(&self, name: &str) -> Result<DynamicImage> {
        let layer = &self.meta["layers"][name];
        ensure!(
            name == "final" || (LAYERS.iter().any(|(k, _)| *k == name) && !layer.is_null()),
            "layer {name} unavailable for this frame"
        );
        let bytes = read_bounded(&self.dir.join(path_name(self.frame, name)), PNG_LIMIT)?;
        let check = if name == "final" { &self.screen } else { layer };
        let (w, h) = dimensions(&bytes)?;
        ensure!(
            check["sha256"] == sha256_hex(&bytes) && check["width"] == w && check["height"] == h,
            "modified visual layer {name}"
        );
        decode_png(&bytes)
    }
    fn origin(&self) -> Result<[u32; 2]> {
        Ok(serde_json::from_value(
            self.meta["geometry"]["origin"].clone(),
        )?)
    }
    fn layer(&self, name: &str) -> Result<DynamicImage> {
        match name {
            "uiBounds" => self.draw_hud(),
            "lightDelta" | "uiDelta" => {
                let ui = name == "uiDelta";
                let base = self.native(if ui { "world" } else { "base" })?.into_rgba8();
                let after = self.native(if ui { "final" } else { "lit" })?.into_rgba8();
                let [x, y] = if ui { self.origin()? } else { [0, 0] };
                ensure!(
                    fits([x, y, base.width(), base.height()], after.dimensions()),
                    "layer mismatch"
                );
                Ok(DynamicImage::ImageRgba8(RgbaImage::from_fn(
                    base.width(),
                    base.height(),
                    |i, j| {
                        let a = base.get_pixel(i, j).0;
                        let b = after.get_pixel(x + i, y + j).0;
                        Rgba([
                            a[0].abs_diff(b[0]),
                            a[1].abs_diff(b[1]),
                            a[2].abs_diff(b[2]),
                            255,
                        ])
                    },
                )))
            }
            _ => self.native(name),
        }
    }
    fn point(&self, [x, y]: [u32; 2]) -> Result<Value> {
        let final_img = self.native("final")?;
        ensure!(
            x < final_img.width() && y < final_img.height(),
            "point outside final image"
        );
        let mut result = json!({"at":[x,y],"final":final_img.get_pixel(x,y).0});
        if self.meta.is_null() {
            return Ok(result);
        }
        let [ox, oy] = self.origin()?;
        let [w, h]: [u32; 2] = serde_json::from_value(self.meta["geometry"]["size"].clone())?;
        checked_size(w, h)?;
        if x < ox || y < oy || x - ox >= w || y - oy >= h {
            result["outsideComposition"] = json!(true);
            return Ok(result);
        }
        let (px, py) = (x - ox, y - oy);
        result["composition"] = json!([px, py]);
        for &(layer, _) in LAYERS {
            if self.meta["layers"][layer].is_null() {
                continue;
            }
            let img = self.native(layer)?;
            // Sample the nearest texel at the final pixel's centre, including
            // odd-sized targets. Filtering during composition may use neighbours.
            let u = (2 * px + 1) * img.width() / (2 * w);
            let v = (2 * py + 1) * img.height() / (2 * h);
            let data = pixel(&img, layer, u, v)?;
            result[layer] = if matches!(layer, "objects" | "shadows" | "bodies") {
                let i = data.as_u64().context("invalid owner index")? as usize;
                if i == 0 {
                    Value::Null
                } else {
                    self.meta["owners"]
                        .get(i - 1)
                        .context("out-of-range display key")?
                        .clone()
                }
            } else {
                data
            };
        }
        if let (Some(front), Some(body)) = (
            result["objects"]["index"].as_u64(),
            result["bodies"]["index"].as_u64(),
        ) {
            result["overlaid"] = json!(front != body);
        }
        result["widgets"] = self.widgets([px, py], "hits");
        result["paint"] = self.widgets([px, py], "paint");
        let [left, top, width, height]: [u32; 4] =
            serde_json::from_value(self.meta["geometry"]["tactical"].clone())?;
        result["tactical"] =
            json!(px >= left && py >= top && px - left < width && py - top < height);
        for (name, a, b) in [("uiDelta", "world", "final"), ("lightDelta", "base", "lit")] {
            if let (Ok(a), Ok(b)) = (
                serde_json::from_value::<[u8; 4]>(result[a].clone()),
                serde_json::from_value::<[u8; 4]>(result[b].clone()),
            ) {
                result[name] = json!([
                    a[0].abs_diff(b[0]),
                    a[1].abs_diff(b[1]),
                    a[2].abs_diff(b[2])
                ]);
            }
        }
        Ok(result)
    }
    fn widgets(&self, [px, py]: [u32; 2], kind: &str) -> Value {
        let [sx, sy]: [f32; 2] =
            serde_json::from_value(self.meta["geometry"]["uiScale"].clone()).unwrap_or([1., 1.]);
        let (px, py) = (px as f32 / sx, py as f32 / sy);
        let hits = self.meta["hud"][kind]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| {
                let Ok([x, y, a, b]) = serde_json::from_value::<[i32; 4]>(w["rect"].clone()) else {
                    return false;
                };
                px >= x as f32
                    && py >= y as f32
                    && px < (x as f32 + a as f32)
                    && py < (y as f32 + b as f32)
            })
            .collect::<Vec<_>>();
        json!(hits)
    }
}

fn object_index(v: [u8; 4]) -> u32 {
    u32::from_le_bytes([v[0], v[1], v[2], 0])
}
fn surface_normal(code: u8) -> Option<[f32; 3]> {
    // Octahedral encoding from beam_illumination.wgsl. 0 has no surface and
    // unlit materials use 255 as an intentional occluder.
    if !(1..=225).contains(&code) {
        return None;
    }
    let i = code - 1;
    let (x, y) = (f32::from(i % 15) / 7. - 1., f32::from(i / 15) / 7. - 1.);
    let z = 1. - x.abs() - y.abs();
    let (x, y) = if z < 0. {
        ((1. - y.abs()).copysign(x), (1. - x.abs()).copysign(y))
    } else {
        (x, y)
    };
    let l = (x * x + y * y + z * z).sqrt();
    Some([x / l, y / l, z / l])
}
fn linear(bits: u16) -> f32 {
    // Diagnostic RGBA16 saves the original IEEE-754 binary16 payload.
    let sign = if bits & 0x8000 == 0 { 1. } else { -1. };
    let exponent = i32::from(bits >> 10 & 31);
    let fraction = f32::from(bits & 1023);
    sign * match exponent {
        0 => fraction / 16_777_216.,
        31 => f32::NAN,
        _ => (1. + fraction / 1024.) * 2f32.powi(exponent - 15),
    }
}
fn pixel(img: &DynamicImage, layer: &str, x: u32, y: u32) -> Result<Value> {
    let bytes = img.get_pixel(x, y).0;
    Ok(match layer {
        "depth" => json!(
            img.as_luma16()
                .context("expected native 16-bit Z")?
                .get_pixel(x, y)
                .0[0]
        ),
        "objects" | "shadows" | "bodies" => json!(object_index(bytes)),
        "surface" => {
            let code = bytes[0];
            let lift = i32::from(u16::from_le_bytes([bytes[1], bytes[2]])) - 32768;
            json!({"code":code,"normal":surface_normal(code),"unlit":code==255,"liftEstimate":(code!=0).then_some(lift)})
        }
        "receiver" => {
            if bytes[3] == 0 {
                Value::Null
            } else {
                let n = [bytes[0], bytes[1], bytes[2]].map(|v| f32::from(v) / 127.5 - 1.);
                json!({"normal":n,"heightBand":bytes[3]})
            }
        }
        "water" => {
            // fs_water_mask in zdepth_shader.wgsl.
            let class = match (bytes[0], bytes[3]) {
                (_, 0) => "outside",
                (0, _) => "hiddenLand",
                (1..=127, _) => "land",
                (128..=207, _) => "hiddenWater",
                (208..=239, _) => "shore",
                _ => "water",
            };
            json!({"class":class,"raw":bytes,"elevation":(bytes[3]!=0).then_some(i32::from(bytes[2])-128),"shoreDepthOrRise":f32::from(bytes[1])/255.})
        }
        "emission" | "glow" | "spill" | "beam" => {
            let texel = img
                .as_rgba16()
                .context("expected exact half floats")?
                .get_pixel(x, y)
                .0;
            json!({"texel":[x,y],"linear":texel.map(linear),"bits":texel})
        }
        _ => json!(bytes),
    })
}
fn fits([x, y, w, h]: [u32; 4], (width, height): (u32, u32)) -> bool {
    x < width && y < height && w > 0 && h > 0 && w <= width - x && h <= height - y
}
fn rect(p: &Value, size: (u32, u32)) -> Result<[u32; 4]> {
    let r = if let Some(bounds) = p.get("rect") {
        serde_json::from_value(bounds.clone()).context("rect needs [left,top,width,height]")?
    } else {
        [0, 0, size.0, size.1]
    };
    ensure!(
        fits(r, size),
        "rectangle outside {}x{} image",
        size.0,
        size.1
    );
    Ok(r)
}
fn label(name: &str) -> [u8; 4] {
    let hash = sha256_hex(name.as_bytes());
    let c = |k: usize| u8::from_str_radix(&hash[k..k + 2], 16).unwrap() | 64;
    [c(0), c(2), c(4), 255]
}
fn z_limits(img: &DynamicImage) -> Result<(u16, u16)> {
    let z = img.as_luma16().context("invalid Z image")?;
    Ok(z.iter()
        .filter(|v| **v != 65535)
        .fold((65535u16, 0u16), |(a, b), v| (a.min(*v), b.max(*v))))
}
fn preview(
    cap: &Capture,
    layer: &str,
    img: &DynamicImage,
    common_z: Option<(u16, u16)>,
) -> Result<RgbaImage> {
    let colors = || {
        let mut palette = vec![[0, 0, 0, 255]];
        for owner in cap.meta["owners"].as_array().into_iter().flatten() {
            palette.push(label(owner["display"].as_str().unwrap_or("?")));
        }
        palette
    };
    let dims = img.dimensions();
    let project =
        |f: &dyn Fn(u32, u32) -> [u8; 4]| RgbaImage::from_fn(dims.0, dims.1, |x, y| Rgba(f(x, y)));
    let display = match layer {
        "depth" => {
            let z = img.as_luma16().context("invalid Z image")?;
            let (min, max) = if let Some(limits) = common_z {
                limits
            } else {
                z_limits(img)?
            };
            let range = u32::from(max.saturating_sub(min)).max(1);
            project(&|x, y| {
                let v = z.get_pixel(x, y).0[0];
                let c = if v == 65535 {
                    0
                } else {
                    255 - (u32::from(v - min) * 222 / range) as u8
                };
                [c, c, c, 255]
            })
        }
        "objects" | "shadows" | "bodies" => {
            let c = colors();
            project(&|x, y| {
                c.get(object_index(img.get_pixel(x, y).0) as usize)
                    .copied()
                    .unwrap_or([255, 0, 255, 255])
            })
        }
        "water" => project(&|x, y| {
            let [r, g, _, a] = img.get_pixel(x, y).0;
            match (r, a) {
                (_, 0) => [0, 0, 0, 255],
                (0, _) => [23, 24, 30, 255],
                (1..=127, _) => [82, 91, 69, 255],
                (128..=207, _) => [11, 30, 64, 255],
                (208..=239, _) => [42, 202, 189, 255],
                _ => [16, 165 - g / 2, 236, 255],
            }
        }),
        "surface" => project(&|x, y| {
            let c = img.get_pixel(x, y).0[0];
            match surface_normal(c) {
                Some(n) => {
                    let [r, g, b] = n.map(|x| ((x + 1.) * 127.5).round() as u8);
                    [r, g, b, 255]
                }
                None if c == 255 => [255, 255, 255, 255],
                _ => [0, 0, 0, 255],
            }
        }),
        "emission" | "glow" | "spill" | "beam" => {
            let raw = img.as_rgba16().context("invalid HDR image")?;
            project(&|x, y| {
                let [r, g, b, _] = raw.get_pixel(x, y).0.map(|u| {
                    let v = linear(u);
                    (255. * (1. - (-v.max(0.) * 4.).exp()).sqrt()).round() as u8
                });
                [r, g, b, 255]
            })
        }
        _ => {
            let mut rgba = img.to_rgba8();
            for v in rgba.pixels_mut() {
                v.0[3] = 255;
            }
            rgba
        }
    };
    Ok(display)
}

fn layer_name(p: &Value) -> Result<&str> {
    if p.get("layer").is_none() {
        Ok("final")
    } else {
        field(p, "layer")
    }
}

pub(super) fn inspect(root: &Path, p: &Value) -> Result<Value> {
    let trial = field(p, "trial")?;
    let frame = number(p, "frame", 1, 3600, 0)? as u32;
    let cap = Capture::open(root, trial, frame)?;
    let name = layer_name(p)?;
    let img = cap.layer(name)?;
    let mut result = json!({"trial":trial,"frame":frame,"layer":name,"size":img.dimensions(),"native":cap.meta["layers"][name],
        "geometry":cap.meta["geometry"],"missing":cap.meta["missing"],"hud":cap.meta["hud"],
        "lightSources":cap.meta["lightSources"],"overlaps":cap.meta["overlaps"],
        "owners":cap.meta["owners"].as_array().map(|v|v.iter().take(256).collect::<Vec<_>>()),
        "ownerCount":cap.meta["owners"].as_array().map(Vec::len),
        "manifest":(!cap.meta.is_null()).then(||pretty(&cap.dir.join(path_name(frame,"meta"))))});
    if let Some(point) = p.get("point") {
        result["pixel"] =
            cap.point(serde_json::from_value(point.clone()).context("point must be [x,y]")?)?;
    }
    let mut image = preview(&cap, name, &img, None)?;
    let [mut x, mut y, mut w, mut h] = rect(p, img.dimensions())?;
    if p.get("entity").is_some() {
        let k = number(p, "entity", 1, 65535, 0)? as u32;
        let owner = &cap.meta["owners"][k as usize - 1];
        ensure!(owner.is_object(), "unrecognized owner index {k}");
        let mask = cap.native(match name {
            "shadows" | "bodies" => name,
            _ => "objects",
        })?;
        let [dx, dy] = if matches!(name, "final" | "uiBounds") {
            cap.origin()?
        } else {
            [0, 0]
        };
        ensure!(
            matches!(name, "final" | "uiBounds") || mask.dimensions() == image.dimensions(),
            "choose a full-size layer to isolate an owner"
        );
        let mut count = 0;
        let mut bounds = [img.width(), img.height(), 0u32, 0u32];
        for j in y..y + h {
            for i in x..x + w {
                let match_covered = i >= dx
                    && j >= dy
                    && i - dx < mask.width()
                    && j - dy < mask.height()
                    && object_index(mask.get_pixel(i - dx, j - dy).0) == k;
                if match_covered {
                    count += 1;
                    bounds[0] = bounds[0].min(i);
                    bounds[1] = bounds[1].min(j);
                    bounds[2] = bounds[2].max(i + 1);
                    bounds[3] = bounds[3].max(j + 1);
                } else {
                    image.put_pixel(i, j, Rgba([0; 4]));
                }
            }
        }
        ensure!(count > 0, "no visible pixels for this owner within region");
        if p.get("rect").is_none() {
            [x, y, w, h] = [
                bounds[0],
                bounds[1],
                bounds[2] - bounds[0],
                bounds[3] - bounds[1],
            ];
        }
        result["entity"] = owner.clone();
        result["visiblePixels"] = json!(count);
    }
    result["rect"] = json!([x, y, w, h]);
    let path = if name == "final" && p.get("rect").is_none() && p.get("entity").is_none() {
        pretty(&cap.dir.join(path_name(frame, "final")))
    } else {
        let cropped = image::imageops::crop_imm(&image, x, y, w, h).to_image();
        write_png(&cap.dir, "inspect-", &cropped)?
    };
    result["preview"] = json!(path);
    Ok(result)
}

pub(super) fn compare(root: &Path, p: &Value) -> Result<Value> {
    let n = number(p, "frame", 1, 3600, 0)?;
    let m = number(p, "otherFrame", 1, 3600, n)?;
    let a = Capture::open(root, field(p, "trial")?, n as u32)?;
    let b = Capture::open(root, field(p, "other")?, m as u32)?;
    let name = layer_name(p)?;
    let tolerance = number(p, "tolerance", 0, 255, 0)? as u8;
    let src = a.layer(name)?;
    let dst = b.layer(name)?;
    ensure!(
        src.dimensions() == dst.dimensions() && src.color() == dst.color(),
        "layer format or dimensions differ"
    );
    let [x, y, w, h] = rect(p, src.dimensions())?;
    // A global shift in depth must not disappear through independent local
    // normalization. Other data planes use fixed, documented display curves.
    let common_z = if name == "depth" {
        let (l1, h1) = z_limits(&src)?;
        let (l2, h2) = z_limits(&dst)?;
        Some((l1.min(l2), h1.max(h2)))
    } else {
        None
    };
    let before = preview(&a, name, &src, common_z)?;
    let after = preview(&b, name, &dst, common_z)?;
    let mut delta = RgbaImage::new(w, h);
    let (mut sum, mut peak, mut changed, mut raw) = (0u64, 0u8, 0u64, 0u64);
    let bpp = usize::from(src.color().bytes_per_pixel());
    let mut bounds = [x + w, y + h, 0, 0];
    for j in y..y + h {
        for i in x..x + w {
            let k = ((j * src.width() + i) as usize) * bpp;
            let changed_bits = src.as_bytes()[k..k + bpp] != dst.as_bytes()[k..k + bpp];
            raw += u64::from(changed_bits);
            let aa = before.get_pixel(i, j).0;
            let bb = after.get_pixel(i, j).0;
            let bytes = std::array::from_fn::<u8, 4, _>(|c| aa[c].abs_diff(bb[c]));
            let high = *bytes.iter().max().unwrap();
            sum += bytes.iter().map(|c| u64::from(*c)).sum::<u64>();
            peak = peak.max(high);
            let differs = high > tolerance || (tolerance == 0 && changed_bits);
            if differs {
                changed += 1;
                bounds[0] = bounds[0].min(i);
                bounds[1] = bounds[1].min(j);
                bounds[2] = bounds[2].max(i + 1);
                bounds[3] = bounds[3].max(j + 1);
            }
            let ink = if differs && high == 0 {
                [120, 48, 190, 255]
            } else {
                [high.saturating_mul(4), high, 0, 255]
            };
            delta.put_pixel(i - x, j - y, Rgba(ink));
        }
    }
    let pixels = u64::from(w) * u64::from(h);
    Ok(
        json!({"layer":name,"rect":[x,y,w,h],"pixels":pixels,"tolerance":tolerance,
        "changed":changed,"rawChanged":raw,"identical":raw==0&&peak==0,"withinTolerance":changed==0,
        "meanAbsRgba":sum as f64/(4*pixels) as f64,"peak":peak,
        "bounds":(changed>0).then(||[bounds[0],bounds[1],bounds[2]-bounds[0],bounds[3]-bounds[1]]),
        "preview":write_png(&a.dir,"diff-",&delta)?}),
    )
}
