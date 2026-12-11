//! Load optional per-building geometry and append it to the built-in GPU atlas.
use std::{
    collections::HashMap,
    fs::{self, File},
    io::BufReader,
    path::Path,
};

use image::{GenericImage, ImageFormat, ImageReader, Rgba, RgbaImage};

pub(super) type Geometry = (u16, Option<[i16; 2]>, [i16; 4]);

const HEADER_ROWS: u32 = 11;
const SIGNATURE: Rgba<u8> = Rgba(*b"ORD\x01");

fn pair(pixel: Rgba<u8>) -> [u32; 2] {
    let [a, b, c, d] = pixel.0;
    [
        u16::from_le_bytes([a, b]).into(),
        u16::from_le_bytes([c, d]).into(),
    ]
}

fn encode_pair(x: u32, y: u32) -> Rgba<u8> {
    let [a, b] = (x as u16).to_le_bytes();
    let [c, d] = (y as u16).to_le_bytes();
    Rgba([a, b, c, d])
}

fn building_id(path: &Path) -> Option<String> {
    if !path.extension()?.to_str()?.eq_ignore_ascii_case("png") {
        return None;
    }
    let id = path.file_stem()?.to_str()?;
    (!id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)))
    .then(|| id.to_ascii_uppercase())
}

fn read_patch(path: &Path, limit: u32) -> anyhow::Result<RgbaImage> {
    let mut reader = ImageReader::with_format(BufReader::new(File::open(path)?), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(limit);
    limits.max_image_height = Some(limit);
    reader.limits(limits);
    let pixels = reader.decode()?.into_rgba8();
    anyhow::ensure!(
        pixels.height() > HEADER_ROWS && *pixels.get_pixel(0, 7) == SIGNATURE,
        "invalid Oreo building geometry header"
    );
    for row in [1, 4] {
        let [x, y] = pair(*pixels.get_pixel(0, row));
        let [width, height] = pair(*pixels.get_pixel(0, row + 1));
        anyhow::ensure!(
            width > 0
                && height > 0
                && y >= HEADER_ROWS
                && x + width <= pixels.width()
                && y + height <= pixels.height(),
            "invalid geometry rectangle"
        );
    }
    Ok(pixels)
}

pub(super) fn append(
    image: RgbaImage,
    directory: &Path,
    limit: u32,
) -> anyhow::Result<(RgbaImage, HashMap<String, Geometry>)> {
    let paths = match fs::read_dir(directory) {
        Ok(paths) => paths,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok((image, HashMap::new()));
        }
        Err(err) => {
            log::warn!(
                "Unable to read building geometry from {}: {err}",
                directory.display()
            );
            return Ok((image, HashMap::new()));
        }
    };
    let mut paths: Vec<_> = paths
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    paths.sort_unstable();

    let width = image.width();
    let mut index = (0..width)
        .find(|&index| pair(*image.get_pixel(index, 2)) == [0, 0])
        .unwrap_or(width);
    let (mut x, mut y, mut row_height) = (0, image.height(), 0);
    let mut placements = Vec::new();
    let mut overrides = HashMap::new();
    for path in paths {
        let Some(id) = building_id(&path) else {
            continue;
        };
        if overrides.contains_key(&id) {
            log::warn!("Duplicate building geometry: {}", path.display());
            continue;
        }
        let patch = match read_patch(&path, limit.min(width)) {
            Ok(patch) => patch,
            Err(err) => {
                log::warn!(
                    "Unable to load building geometry {}: {err:#}",
                    path.display()
                );
                continue;
            }
        };
        let new_row = x + patch.width() > width;
        let (px, py) = if new_row { (0, y + row_height) } else { (x, y) };
        if index == width || py + patch.height() > limit {
            log::warn!("Building geometry atlas full, skipping {}", path.display());
            continue;
        }
        let signed =
            |row| pair(*patch.get_pixel(0, row)).map(|value| (value as i32 - 32768) as i16);
        let rect = (pair(*patch.get_pixel(0, 6))[1] == 1).then(|| signed(8));
        let [left, top] = signed(9);
        let [right, bottom] = signed(10);
        if left >= right || top >= bottom {
            log::warn!("Invalid building geometry bounds: {}", path.display());
            continue;
        }
        log::info!("Loaded external building geometry {id}: {}", path.display());
        overrides.insert(id, (index as u16, rect, [left, top, right, bottom]));
        row_height = if new_row {
            patch.height()
        } else {
            row_height.max(patch.height())
        };
        x = px + patch.width();
        y = py;
        placements.push((index, px, py, patch));
        index += 1;
    }

    if placements.is_empty() {
        return Ok((image, overrides));
    }
    let height = y + row_height;
    let mut bytes = image.into_raw();
    bytes.resize((width * height * 4) as usize, 0);
    let mut image = RgbaImage::from_raw(width, height, bytes).expect("atlas byte length");
    for (index, x, y, patch) in placements {
        image.copy_from(&patch, x, y)?;
        for row in 0..7 {
            let pixel = *patch.get_pixel(0, row);
            let pixel = if matches!(row, 1 | 4) {
                let [local_x, local_y] = pair(pixel);
                encode_pair(x + local_x, y + local_y)
            } else {
                pixel
            };
            image.put_pixel(index, row, pixel);
        }
    }
    Ok((image, overrides))
}
