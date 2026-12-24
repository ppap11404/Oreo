//! Pack external ORD textures at runtime. No compiled fallback.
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

pub(super) const DIRECTORY: &str = "RenderAssets/BuildingDepth";

pub(super) fn load(
    settings: Option<&Path>,
    limit: u32,
) -> anyhow::Result<(RgbaImage, HashMap<String, Geometry>)> {
    let packaged = std::env::current_exe().ok().and_then(|exe| {
        crate::util::platform_dir::packaged_resource_dir(exe.parent()?, DIRECTORY)
    });
    load_dirs(settings, packaged.as_deref(), limit)
}

fn load_dirs(
    settings: Option<&Path>,
    packaged: Option<&Path>,
    limit: u32,
) -> anyhow::Result<(RgbaImage, HashMap<String, Geometry>)> {
    // Read settings first. An invalid file must not hide a valid packaged copy.
    let mut paths = Vec::new();
    let mut seen = Vec::new();
    for directory in [settings, packaged].into_iter().flatten() {
        let resolved = directory.canonicalize().unwrap_or_else(|_| directory.to_owned());
        if !seen.contains(&resolved) {
            seen.push(resolved);
            paths.extend(files(directory));
        }
    }
    // Even an empty pack needs a valid binding for the other tactical lights.
    let image = RgbaImage::new(limit.min(4096), 8);
    let (image, ids) = append_patches(image, paths, limit, |path, max_size| {
        decode_patch(BufReader::new(File::open(path)?), max_size)
    })?;
    if ids.is_empty() {
        log::warn!("No valid external ORD textures in {DIRECTORY}, using native building shadows");
    }
    Ok((image, ids))
}

fn files(directory: &Path) -> Vec<PathBuf> {
    let paths = match fs::read_dir(directory) {
        Ok(paths) => paths,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Vec::new();
        }
        Err(err) => {
            log::warn!(
                "Unable to read building geometry from {}: {err}",
                directory.display()
            );
            return Vec::new();
        }
    };
    let mut paths: Vec<_> = paths
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    paths.sort_unstable();
    paths
}

fn append_patches(
    image: RgbaImage,
    paths: impl IntoIterator<Item = PathBuf>,
    limit: u32,
    read_patch: impl Fn(&Path, u32) -> anyhow::Result<RgbaImage>,
) -> anyhow::Result<(RgbaImage, HashMap<String, Geometry>)> {
    let width = image.width();
    let mut patches = Vec::new();
    let mut remaining = u64::from(width) * u64::from(limit - image.height());
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        let Some(id) = building_id(&path) else {
            continue;
        };
        if seen.contains(&id) {
            log::debug!("Shadowed building geometry: {}", path.display());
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
        let signed =
            |row| pair(*patch.get_pixel(0, row)).map(|value| (value as i32 - 32768) as i16);
        let rect = (pair(*patch.get_pixel(0, 6))[1] == 1).then(|| signed(8));
        let [left, top] = signed(9);
        let [right, bottom] = signed(10);
        if left >= right || top >= bottom {
            log::warn!("Invalid building geometry bounds: {}", path.display());
            continue;
        }
        let area = u64::from(patch.width()) * u64::from(patch.height());
        if area > remaining || seen.len() >= width as usize {
            log::warn!("Building geometry atlas full, skipping {}", path.display());
            continue;
        }
        remaining -= area;
        seen.insert(id.clone());
        patches.push((id, rect, [left, top, right, bottom], patch));
    }

    // Height-ordered shelves keep the full external set within a 4096px GPU limit.
    patches.sort_by_key(|item| std::cmp::Reverse(item.3.height()));
    let (mut x, mut y, mut row_height) = (0, image.height(), 0);
    let mut placements = Vec::new();
    let mut geometry = HashMap::new();
    for (id, rect, bounds, patch) in patches {
        let new_row = x + patch.width() > width;
        let (px, py) = if new_row { (0, y + row_height) } else { (x, y) };
        if py + patch.height() > limit {
            log::warn!("Building geometry atlas full, skipping {id}");
            continue;
        }
        let index = placements.len() as u32;
        geometry.insert(id, (index as u16, rect, bounds));
        row_height = if new_row {
            patch.height()
        } else {
            row_height.max(patch.height())
        };
        x = px + patch.width();
        y = py;
        placements.push((index, px, py, patch));
    }

    if placements.is_empty() {
        return Ok((image, geometry));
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
    Ok((image, geometry))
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
        let base = RgbaImage::new(32, 8);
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
        assert_eq!(ids["GAWEAT"], (0, Some([21, 45]), [-8, -7, 6, 5]));
        assert_eq!(pair(*atlas.get_pixel(0, 1)), [0, 19]);
        assert_eq!(pair(*atlas.get_pixel(0, 4)), [1, 20]);
        assert_eq!(pair(*atlas.get_pixel(1, 20)), [4, 42]);
    }

    #[test]
    fn distributed_pack_fits_a_4096_device() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(DIRECTORY);
        let (image, ids) = load_dirs(None, Some(&dir), 4096).unwrap();
        assert_eq!(ids.len(), 361);
        assert!(image.height() <= 4096);
        let roofs = super::super::roof::Roof::decode(&image);
        assert_eq!(roofs.len(), ids.len());
        for yard in ["GAYARD", "NAYARD", "YAYARD"] {
            assert!(roofs[usize::from(ids[yard].0)].front_bounds().is_some());
        }
    }

    #[test]
    fn absent_directories_have_no_geometry_or_roof_entries() {
        let (image, ids) = load_dirs(None, None, 64).unwrap();
        assert!(ids.is_empty());
        assert!(super::super::roof::Roof::decode(&image).is_empty());
    }
}
