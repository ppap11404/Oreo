//! Normalize a declared picture's sheet or still-image sequence to the same
//! full-canvas animation the picture reader uses for APNG art.

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use super::dds_picture::DdsPicture;
use super::picture_file::{
    PictureFrames, PictureHeader, check_picture_storage, encode_frames, find_picture,
};

const MAX_FRAMES: usize = 1024;

#[derive(Deserialize)]
#[serde(tag = "layout", rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    Sheet {
        file: String,
        frame_size: [u32; 2],
        frame_count: usize,
    },
    Sequence {
        frames: Vec<String>,
    },
}

pub(super) fn encode<T: std::ops::Deref<Target = [u8]>>(
    manifest: &[u8],
    mut lookup: impl FnMut(&str) -> Option<T>,
) -> Result<Vec<u8>> {
    ensure!(
        manifest.len() <= 64 * 1024,
        "animation manifest exceeds 64 KiB"
    );
    let mut load = |name: &str| -> Result<(T, PictureHeader)> {
        let ext = name.rsplit_once('.').map(|(_, ext)| ext);
        ensure!(
            !name.contains(['/', '\\', ':', '\0'])
                && ext.is_some_and(|ext| ["png", "webp", "dds"]
                    .iter()
                    .any(|format| ext.eq_ignore_ascii_case(format))),
            "{name:?} must be a local PNG, WebP or DDS filename"
        );
        let (_, bytes) = find_picture(name, &mut lookup)
            .with_context(|| format!("frame image {name:?} was not found"))?;
        let header =
            picture_header(&bytes).with_context(|| format!("invalid frame image {name:?}"))?;
        ensure!(header.frames == 1, "{name:?} must be a still image");
        Ok((bytes, header))
    };
    let (size, frames) = match serde_json::from_slice(manifest)? {
        Source::Sheet {
            file,
            frame_size,
            frame_count,
        } => {
            let [w, h] = frame_size;
            let (bytes, header) = load(&file)?;
            ensure!(
                w > 0 && h > 0 && header.width.is_multiple_of(w) && header.height.is_multiple_of(h),
                "sheet size must be a whole grid of the declared frame size"
            );
            let columns = header.width / w;
            let rows = header.height / h;
            ensure!(
                frame_count as u64 <= u64::from(columns) * u64::from(rows),
                "frame count exceeds the sheet grid"
            );
            check_budget(
                frame_size,
                frame_count,
                rgba_bytes([header.width, header.height]),
            )?;
            let sheet = still(&bytes)?;
            let stride = header.width as usize * 4;
            let frame_width = w as usize * 4;
            let columns = columns as usize;
            let frames = (0..frame_count)
                .map(|index| {
                    let row = index / columns * h as usize;
                    let column = index % columns * frame_width;
                    let mut rgba = Vec::with_capacity(frame_width * h as usize);
                    for y in row..row + h as usize {
                        let at = y * stride + column;
                        rgba.extend_from_slice(&sheet[at..at + frame_width]);
                    }
                    rgba
                })
                .collect();
            (frame_size, frames)
        }
        Source::Sequence { frames } => {
            let first = frames
                .first()
                .context("a sequence must contain at least one frame")?;
            let (bytes, header) = load(first)?;
            let size = [header.width, header.height];
            check_budget(size, frames.len(), 0)?;
            let mut decoded = vec![still(&bytes)?];
            for name in &frames[1..] {
                let (bytes, header) = load(name)?;
                ensure!(
                    [header.width, header.height] == size,
                    "sequence frame {name:?} has a different canvas"
                );
                decoded.push(still(&bytes)?);
            }
            (size, decoded)
        }
    };
    Ok(encode_frames(size[0], size[1], &frames)?)
}

fn picture_header(bytes: &[u8]) -> Result<PictureHeader> {
    if bytes.starts_with(b"DDS ") {
        let [width, height] = DdsPicture::new(bytes)?.size();
        return Ok(PictureHeader {
            width,
            height,
            frames: 1,
        });
    }
    Ok(PictureHeader::read(bytes)?)
}

fn still(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.starts_with(b"DDS ") {
        return DdsPicture::new(bytes)?.rgba();
    }
    PictureFrames::decode(bytes)?
        .frames
        .pop()
        .context("a still image has no frame")
}

fn rgba_bytes([width, height]: [u32; 2]) -> u64 {
    (u64::from(width) * u64::from(height)).saturating_mul(4)
}

fn check_budget(size: [u32; 2], count: usize, sheet_bytes: u64) -> Result<()> {
    ensure!(
        (1..=MAX_FRAMES).contains(&count),
        "an animation needs 1 to {MAX_FRAMES} frames"
    );
    // Source sheet, retained frames, encoder output and one working canvas.
    check_picture_storage(
        sheet_bytes.saturating_add(rgba_bytes(size).saturating_mul(count as u64 * 3)),
    )?;
    Ok(())
}

#[cfg(all(test, tests_assets))]
mod tests {
    use super::*;

    #[test]
    fn picture_animation_sheet_and_sequence_produce_the_same_animation() {
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 128];
        let image = |w, h, pixels| encode_frames(w, h, &[pixels]).unwrap();
        let files = [
            ("sheet.png", image(2, 1, [red, blue].concat())),
            ("red.png", image(1, 1, red.to_vec())),
            ("blue.png", image(1, 1, blue.to_vec())),
        ];
        let convert = |manifest: &[u8]| {
            encode(manifest, |name| {
                files
                    .iter()
                    .find(|(file, _)| *file == name)
                    .map(|(_, bytes)| bytes.as_slice())
            })
        };
        let sheet =
            convert(br#"{"layout":"sheet","file":"sheet.png","frame_size":[1,1],"frame_count":2}"#)
                .unwrap();
        let sequence =
            convert(br#"{"layout":"sequence","frames":["red.png","blue.png"]}"#).unwrap();
        assert_eq!(
            PictureFrames::decode(&sheet).unwrap().frames,
            vec![red.to_vec(), blue.to_vec()]
        );
        assert_eq!(sheet, sequence);
        assert!(convert(br#"{"layout":"sequence","frames":["red.png","sheet.png"]}"#).is_err());
        assert!(
            convert(br#"{"layout":"sheet","file":"sheet.png","frame_size":[1,1],"frame_count":3}"#)
                .is_err()
        );
    }
}
