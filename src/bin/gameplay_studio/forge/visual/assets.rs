//! File probes use the same decoders as the runtime. Only files declared
//! by a project's data/layout documents are eligible; no virtual mount,
//! game directory, network URL or external converter is consulted here.
use super::*;
use vera20k_core::assets::{
    pal_file::Palette,
    pcx_file::PcxFile,
    picture_file::{self, FrameStream, PictureHeader},
    shp_file::ShpFile,
    tmp_file::TmpFile,
};

mod models;

pub(super) fn describe() -> Value {
    json!({
        "formats":["png","webp","dds","pcx","shp","tmp","pal","vxl","hva","glb"],
        "file":"Declared project asset filename, no directories. palette accepts another declared PAL for indexed formats.",
        "frame":"Zero-based SHP/PNG/WebP frame, TMP cell, first GLB clip frame, or matching HVA frame. GLB defaults to rest pose.",
        "seam":"For raster images, true adds a 2x2 repeat preview and edge vs interior premultiplied RGBA differences.",
        "model":"VXL and GLB previews show four CPU geometry projections. For lighting, material or depth validation use the trial capture.",
        "limits":{"maxInputBytes":67108864,"maxPixels":PIXELS,"maxFramesDecodedPixels":33554432,"maxVoxelsInGrid":8388608}
    })
}

const FRAME_BUDGET: u64 = 32 << 20;

struct ContextFiles<'a> {
    ws: &'a Workspace,
    declared: BTreeSet<PathBuf>,
}
impl ContextFiles<'_> {
    fn read(&self, file: &str, limit: usize) -> Result<Vec<u8>> {
        content::name(file)?;
        ensure!(
            self.declared.contains(Path::new(file)),
            "asset is not declared by the project"
        );
        check_path(&self.ws.root, Path::new(file), false)?;
        read_bounded(&self.ws.root.join(file), limit)
    }
    fn companion(&self, stem: &str, ext: &str) -> Option<&str> {
        let target = format!("{stem}.{ext}");
        self.declared
            .iter()
            .filter_map(|p| p.to_str())
            .find(|name| name.eq_ignore_ascii_case(&target))
    }
}

struct Preview {
    image: RgbaImage,
    data: Value,
}
fn rgba([w, h]: [u32; 2], bytes: Vec<u8>) -> Result<RgbaImage> {
    checked_size(w, h)?;
    RgbaImage::from_raw(w, h, bytes).context("invalid RGBA byte count")
}
fn choose(p: &Value, count: usize) -> Result<usize> {
    ensure!(count > 0, "empty asset");
    Ok(number(p, "frame", 0, count as u64 - 1, 0)? as usize)
}

fn bitmap(bytes: &[u8], p: &Value, ext: &str) -> Result<Preview> {
    let (count, frame, image) = match ext {
        "png" | "webp" => {
            let header = PictureHeader::read(bytes)?;
            checked_size(header.width, header.height)?;
            let size = [header.width, header.height];
            let count = header.frames as usize;
            let frame = choose(p, count)?;
            let pixels = u64::from(size[0]) * u64::from(size[1]);
            ensure!(
                frame < 4096 && (frame as u64 + 1) * pixels <= FRAME_BUDGET,
                "animation frame work limit"
            );
            let mut stream = FrameStream::new(bytes)?;
            ensure!(
                stream.size() == size && stream.frame_count() == count,
                "image stream/header mismatch"
            );
            for _ in 0..frame {
                stream.next_frame().context("missing frame")??;
            }
            let data = stream.next_frame().context("missing frame")??;
            (count, frame, rgba(size, data.to_vec())?)
        }
        "dds" => {
            choose(p, 1)?;
            let (size, data) = picture_file::decode_dds(bytes, PIXELS)?;
            (1, 0, rgba(size, data)?)
        }
        "pcx" => {
            choose(p, 1)?;
            let pcx = PcxFile::from_bytes_bounded(bytes, 16 << 20)?;
            let size = [u32::from(pcx.width), u32::from(pcx.height)];
            checked_size(size[0], size[1])?;
            (1, 0, rgba(size, pcx.to_rgba(None))?)
        }
        _ => unreachable!(),
    };
    Ok(Preview {
        image,
        data: json!({"frames":count,"frame":frame,"basis":"engine decoded RGBA, base level"}),
    })
}

fn sprite(bytes: &[u8], p: &Value, pal: &Palette) -> Result<Preview> {
    ensure!(
        ShpFile::frame_count_from_bytes(bytes)? <= 8192,
        "excessive sprite frame count"
    );
    let [w, h] = ShpFile::canvas_size_from_bytes(bytes)?.map(u32::from);
    checked_size(w, h)?;
    let shp = ShpFile::from_bytes_bounded(bytes, FRAME_BUDGET as usize)?;
    let slot = choose(p, shp.frames.len())?;
    let f = &shp.frames[slot];
    let (x, y, a, b) = (
        u32::from(f.frame_x),
        u32::from(f.frame_y),
        u32::from(f.frame_width),
        u32::from(f.frame_height),
    );
    let mut image = RgbaImage::new(w, h);
    let mut clipped = 0;
    let mut remap = 0;
    let mut used = [false; 256];
    if a != 0 && b != 0 {
        for (k, &idx) in f.pixels.iter().enumerate() {
            if idx == 0 {
                continue;
            }
            used[idx as usize] = true;
            let (i, j) = (x + k as u32 % a, y + k as u32 / a);
            if i >= w || j >= h {
                clipped += 1;
                continue;
            }
            let c = pal.color(idx);
            if (16..=31).contains(&idx) {
                remap += 1
            }
            image.put_pixel(i, j, Rgba([c.r, c.g, c.b, 255]));
        }
    }
    let mut empty = 0;
    let mut touched = 0;
    for item in &shp.frames {
        if !item.pixels.iter().any(|&v| v != 0) {
            empty += 1
        }
        if u32::from(item.frame_x) + u32::from(item.frame_width) > w
            || u32::from(item.frame_y) + u32::from(item.frame_height) > h
        {
            touched += 1
        }
    }
    Ok(Preview {
        image,
        data: json!({
            "frames":shp.frames.len(),"frame":slot,"frameRect":[x,y,a,b],"clippedPixels":clipped,
            "index16To31Pixels":remap,"usedIndices":used.iter().filter(|&&v|v).count(),
            "emptyFrames":empty,"frameRectsOutsideCanvas":touched,"basis":"decoded indices at stored SHP frame offset, 0 transparent"
        }),
    })
}
fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        *data
            .get(at..)
            .and_then(|s| s.first_chunk::<4>())
            .context("truncated asset table")?,
    ))
}

fn tile(mut bytes: Vec<u8>, p: &Value, pal: &Palette) -> Result<Preview> {
    // The runtime parser decodes all referenced tiles. Keep the selected
    // offset only: repeated offsets in a small file cannot force an
    // unbounded number of large allocations in the authoring service.
    let [w, h, x, y] = [
        u32_at(&bytes, 0)?,
        u32_at(&bytes, 4)?,
        u32_at(&bytes, 8)?,
        u32_at(&bytes, 12)?,
    ];
    ensure!(
        w <= 255 && h <= 255 && x <= 2048 && y <= 2048,
        "invalid terrain template"
    );
    checked_size(x, y)?;
    let count = (w * h) as usize;
    let slot = choose(p, count)?;
    let offsets = bytes
        .get_mut(16..16 + count * 4)
        .context("truncated TMP offsets")?;
    for (idx, v) in offsets.chunks_exact_mut(4).enumerate() {
        if idx != slot {
            v.fill(0)
        }
    }
    let file = TmpFile::from_bytes(&bytes)?;
    let t = file.tiles[slot].as_ref().context("empty template cell")?;
    let size = [t.pixel_width, t.pixel_height];
    checked_size(size[0], size[1])?;
    Ok(Preview {
        image: rgba(size, file.tile_to_rgba(slot, pal)?)?,
        data: json!({
            "frames":count,"frame":slot,"grid":[w,h],"diamond":[x,y],"offset":[t.offset_x,t.offset_y],
            "height":t.height,"terrainType":t.terrain_type,"ramp":t.ramp_type,
            "maxDepth":t.depth.iter().copied().max(),"basis":"decoded TMP cell including extra plane"
        }),
    })
}

fn metrics(image: &RgbaImage) -> Value {
    let (w, h) = image.dimensions();
    let mut b = [w, h, 0, 0];
    let mut covered = 0u32;
    let mut partial = 0;
    let mut invisible_rgb = 0;
    let mut border = 0;
    let mut sum = [0u64; 4];
    for (x, y, &Rgba([r, g, c, a])) in image.enumerate_pixels() {
        if a == 0 {
            if r | g | c != 0 {
                invisible_rgb += 1
            }
            continue;
        }
        b[0] = b[0].min(x);
        b[1] = b[1].min(y);
        b[2] = b[2].max(x + 1);
        b[3] = b[3].max(y + 1);
        if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
            border += 1
        }
        if a < 255 {
            partial += 1
        }
        covered += 1;
        for (k, v) in [r, g, c].into_iter().enumerate() {
            sum[k] += u64::from(v) * u64::from(a)
        }
        sum[3] += u64::from(a);
    }
    json!({"coverage":f64::from(covered)/f64::from(w*h),"coveredPixels":covered,
        "bounds":(covered>0).then(||[b[0],b[1],b[2]-b[0],b[3]-b[1]]),"borderPixels":border,
        "partialAlpha":partial,"hiddenRgb":invisible_rgb,
        "meanVisibleRgb":(covered>0).then(||[sum[0],sum[1],sum[2]].map(|v|v as f64/sum[3]as f64))})
}

fn edges(image: &RgbaImage, horizontal: bool) -> Value {
    let (width, height) = image.dimensions();
    let (len, lines) = if horizontal {
        (width, height)
    } else {
        (height, width)
    };
    if len < 2 {
        return Value::Null;
    }
    let mut edge = 0f64;
    let mut interior = 0f64;
    let mut worst = 0;
    let mut worst_row = 0;
    for j in 0..lines {
        let texel = |i| {
            let [r, g, b, a] = if horizontal {
                image.get_pixel(i, j)
            } else {
                image.get_pixel(j, i)
            }
            .0;
            let m = |x| ((u16::from(x) * u16::from(a) + 127) / 255) as u8;
            [m(r), m(g), m(b), a]
        };
        let step = |a: [u8; 4], b: [u8; 4]| {
            a.into_iter()
                .zip(b)
                .map(|(x, y)| u32::from(x.abs_diff(y)))
                .sum::<u32>()
        };
        let mut prev = texel(0);
        let jump = step(prev, texel(len - 1));
        if jump > worst {
            worst = jump;
            worst_row = j
        }
        edge += f64::from(jump);
        for i in 1..len {
            let next = texel(i);
            interior += f64::from(step(prev, next));
            prev = next;
        }
    }
    let average = edge / f64::from(4 * lines);
    let baseline = interior / f64::from(4 * lines * (len - 1));
    json!({"edge":average,"interior":baseline,"excess":average-baseline,
        "peak":f64::from(worst)/4.,"peakCoordinate":worst_row})
}

fn repeat(image: &RgbaImage) -> RgbaImage {
    let (w, h) = image.dimensions();
    let scale = w.max(h).div_ceil(1024).max(1);
    let (dx, dy) = (w.div_ceil(scale), h.div_ceil(scale));
    let tile = if scale > 1 {
        image::imageops::resize(image, dx, dy, image::imageops::FilterType::Triangle)
    } else {
        image.clone()
    };
    RgbaImage::from_fn(2 * dx, 2 * dy, |x, y| *tile.get_pixel(x % dx, y % dy))
}

pub(in super::super) fn asset(ws: &Workspace, p: &Value) -> Result<Value> {
    let file = field(p, "file")?;
    content::name(file)?;
    let (stem, format) = file
        .rsplit_once('.')
        .context("expected an asset extension")?;
    let ext = format.to_ascii_lowercase();
    let seam = match p.get("seam") {
        Some(v) => v.as_bool().context("seam must be boolean")?,
        None => false,
    };
    let model = matches!(ext.as_str(), "glb" | "vxl" | "hva");
    ensure!(!seam || !model, "seam checks require raster data");
    let pal_mode = matches!(ext.as_str(), "shp" | "tmp" | "vxl" | "hva");
    ensure!(
        pal_mode || p.get("palette").is_none(),
        "palette only applies to indexed sprites, voxels and tiles"
    );
    ensure!(
        model || pal_mode || matches!(ext.as_str(), "png" | "webp" | "pcx" | "dds" | "pal"),
        "unsupported visual asset"
    );
    ensure!(plain(&ws.root)?.is_dir(), "invalid project");
    let doc = Document::read(&ws.root)?;
    let files = ContextFiles {
        ws,
        declared: ws.extra(&doc, true)?,
    };
    let limit = if model { 64 << 20 } else { 32 << 20 };
    let bytes = files.read(file, limit)?;
    let mut info = json!({"version":1,"file":file,"format":ext,"bytes":bytes.len(),"sha256":sha256_hex(&bytes)});
    let pal = if let Some(value) = p.get("palette") {
        let name = value
            .as_str()
            .context("palette requires a declared .pal file")?;
        ensure!(
            name.to_ascii_lowercase().ends_with(".pal"),
            "expected .pal file"
        );
        let raw = files.read(name, 768)?;
        info["palette"] = json!({"file":name,"sha256":sha256_hex(&raw)});
        Some(Palette::from_bytes(&raw)?)
    } else {
        None
    };
    let gray = Palette::from_rgb(|i| [i; 3]);
    let selected = pal.as_ref().unwrap_or(&gray);
    if pal.is_none() && matches!(ext.as_str(), "shp" | "tmp") {
        info["palette"] = json!("grayscale index ramp")
    }
    let result = match ext.as_str() {
        "shp" => sprite(&bytes, p, selected)?,
        "tmp" => tile(bytes, p, selected)?,
        "vxl" | "hva" => models::voxel(&files, stem, ext.as_str(), &bytes, p, pal.as_ref())?,
        "glb" => models::glb(&bytes, p)?,
        "pal" => {
            choose(p, 1)?;
            let palette = Palette::from_bytes(&bytes)?;
            let image = RgbaImage::from_fn(256, 256, |x, y| {
                let c = palette.color((x / 16 + (y / 16) * 16) as u8);
                Rgba([c.r, c.g, c.b, 255])
            });
            Preview {
                image,
                data: json!({"basis":"16x16 swatches, row-major indices 0..255","over6Bits":bytes.iter().filter(|&&c|c>63).count()}),
            }
        }
        _ => bitmap(&bytes, p, &ext)?,
    };
    let dir = ws.output()?.join("Visual");
    if !dir.try_exists()? {
        fs::create_dir(&dir)?
    }
    ensure!(plain(&dir)?.is_dir(), "invalid visual output");
    info["size"] = json!(result.image.dimensions());
    info["details"] = result.data;
    info["metrics"] = metrics(&result.image);
    info["preview"] = json!(write_png(&dir, "asset-", &result.image)?);
    if seam {
        info["seam"] = json!({
            "units":"Mean absolute 8-bit premultiplied RGBA differences; compare opposite-edge jumps to typical adjacent texels",
            "x":edges(&result.image,true),"y":edges(&result.image,false),
            "repeat":write_png(&dir,"asset-",&repeat(&result.image))?
        });
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_premultiplied_seam_and_canvas() -> Result<()> {
        let empty = RgbaImage::from_fn(4, 2, |i, _| Rgba([i as u8, 0, 239, 0]));
        assert_eq!(edges(&empty, true)["edge"], 0.);
        assert_eq!(metrics(&empty)["hiddenRgb"], 8);
        let ramp = RgbaImage::from_fn(4, 2, |i, _| Rgba([i as u8 * 20, 0, 0, 255]));
        assert_eq!(edges(&ramp, true)["edge"], 15.);
        assert_eq!(edges(&ramp, true)["interior"], 5.);
        assert_eq!(repeat(&ramp).dimensions(), (8, 4));
        let mut shp = vec![0u8; 36];
        for (i, v) in [0u16, 5, 4, 1, 1, 1, 2, 2].into_iter().enumerate() {
            shp[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
        }
        shp[28] = 32;
        shp[32..].copy_from_slice(&[16, 0, 18, 32]);
        let palette = Palette::from_rgb(|i| [i, 0, 0]);
        let preview = sprite(&shp, &json!({}), &palette)?;
        assert_eq!(preview.image.dimensions(), (5, 4));
        assert_eq!(preview.image.get_pixel(1, 1).0, [16, 0, 0, 255]);
        assert_eq!(metrics(&preview.image)["coveredPixels"], 3);
        assert_eq!(preview.data["index16To31Pixels"], 2);
        assert!(sprite(&shp, &json!({"frame":1}), &palette).is_err());
        Ok(())
    }

    #[test]
    fn visual_bitmap_and_dds_limits() -> Result<()> {
        let pcx = vera20k_core::assets::pcx_file::encode_direct_rgb(1, 1, &[1, 2, 3])?;
        assert_eq!(
            bitmap(&pcx, &json!({}), "pcx")?.image.get_pixel(0, 0).0,
            [1, 2, 3, 255]
        );
        let mut dds = vec![0u8; 132];
        dds[..4].copy_from_slice(b"DDS ");
        for (at, v) in [
            (4, 124u32),
            (8, 0x100f),
            (12, 1),
            (16, 1),
            (20, 4),
            (76, 32),
            (80, 0x41),
            (88, 32),
            (92, 0xff),
            (96, 0xff00),
            (100, 0xff0000),
            (104, 0xff000000),
            (108, 0x1000),
        ] {
            dds[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        dds[128..].copy_from_slice(&[1, 5, 8, 255]);
        assert!(picture_file::decode_dds(&dds, 0).is_err());
        let (size, data) = picture_file::decode_dds(&dds, 1)?;
        assert_eq!(size, [1, 1]);
        assert_eq!(data, [1, 5, 8, 255]);
        Ok(())
    }
}
