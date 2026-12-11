//! Load optional per-building geometry and append it to the built-in GPU atlas.
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Seek},
    path::{Path, PathBuf},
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

fn decode_patch(input: impl BufRead + Seek, limit: u32) -> anyhow::Result<RgbaImage> {
    let mut reader = ImageReader::with_format(input, ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(limit);
    limits.max_image_height = Some(limit);
    reader.limits(limits);
    let decoded = reader.decode()?;
    anyhow::ensure!(decoded.color() == image::ColorType::Rgba8, "expected RGBA8 geometry");
    let pixels = decoded.into_rgba8();
    anyhow::ensure!(
        pixels.height() > HEADER_ROWS && *pixels.get_pixel(0, 7) == SIGNATURE,
        "invalid Oreo building geometry header"
    );
    anyhow::ensure!(
        pair(*pixels.get_pixel(0, 6))[1] <= 1,
        "invalid geometry anchor mode"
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
    append_patches(image, paths, limit, |path, max_size| {
        decode_patch(BufReader::new(File::open(path)?), max_size)
    })
}

fn append_patches(
    image: RgbaImage,
    paths: impl IntoIterator<Item = PathBuf>,
    limit: u32,
    read_patch: impl Fn(&Path, u32) -> anyhow::Result<RgbaImage>,
) -> anyhow::Result<(RgbaImage, HashMap<String, Geometry>)> {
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

#[cfg(all(test, tests_render_a_r))]
mod tests {
    use super::*;

    #[test]
    fn imports_geometry_with_both_offsets_and_ignores_bad_files() {
        use std::io::Cursor;
        let mut patch = RgbaImage::new(2, 13);
        patch.put_pixel(0, 7, SIGNATURE);
        patch.put_pixel(0, 1, encode_pair(0, 11));
        patch.put_pixel(0, 2, encode_pair(2, 1));
        patch.put_pixel(0, 4, encode_pair(1, 12));
        patch.put_pixel(0, 5, encode_pair(1, 1));
        patch.put_pixel(0, 6, encode_pair(42, 1));
        patch.put_pixel(0, 8, encode_pair(32789, 32813));
        patch.put_pixel(0, 9, encode_pair(32760, 32761));
        patch.put_pixel(0, 10, encode_pair(32774, 32773));
        patch.put_pixel(1, 12, encode_pair(4, 42));
        let mut base = RgbaImage::new(32, 8);
        base.put_pixel(0, 2, encode_pair(2, 1));
        let paths = ["bad-anchor.png", "broken.png", "gaweat.png"].map(PathBuf::from);
        let (atlas, ids) = append_patches(base, paths, 32, |path, limit| {
            let mut pixels = patch.clone();
            if path == Path::new("broken.png") {
                pixels.put_pixel(0, 4, encode_pair(1, 13));
            } else if path == Path::new("bad-anchor.png") {
                pixels.put_pixel(0, 6, encode_pair(42, 2));
            }
            let mut png = Cursor::new(Vec::new());
            pixels.write_to(&mut png, ImageFormat::Png)?;
            png.set_position(0);
            decode_patch(png, limit)
        })
        .unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids["GAWEAT"], (1, Some([21, 45]), [-8, -7, 6, 5]));
        assert_eq!(pair(*atlas.get_pixel(1, 1)), [0, 19]);
        assert_eq!(pair(*atlas.get_pixel(1, 4)), [1, 20]);
        assert_eq!(pair(*atlas.get_pixel(1, 20)), [4, 42]);
    }
}
