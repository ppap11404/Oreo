//! The file a movie plays from: `<NAME>.webm` when the game has one, else
//! `<NAME>.bik` (docs/en/webm-movies.md).
//!
//! Both are found by the same lookup (loose in the game or mod folder, or in
//! any mounted MIX), the replacement first, as an `.opus` file replaces a
//! sound. A replacement that does not parse or whose first picture does not
//! decode is skipped with a warning and the Bink movie plays. A wasm build
//! has no AV1 decoder and never opens a replacement.

use std::sync::Arc;

use crate::assets::asset_manager::AssetManager;
use crate::assets::av1_decode::Av1Decoder;
use crate::assets::bink_file::BinkFile;
use crate::assets::error::AssetError;
use crate::assets::webm_file::{WebmMovie, replacement_name};

/// A parsed movie, Bink or WebM.
pub enum MovieMedia {
    Bink(BinkFile),
    Webm(WebmMovie),
}

impl MovieMedia {
    pub fn width(&self) -> u32 {
        match self {
            Self::Bink(file) => file.header.width,
            Self::Webm(movie) => movie.width,
        }
    }

    pub fn height(&self) -> u32 {
        match self {
            Self::Bink(file) => file.header.height,
            Self::Webm(movie) => movie.height,
        }
    }

    pub fn fps_num(&self) -> u32 {
        match self {
            Self::Bink(file) => file.header.fps_num,
            Self::Webm(movie) => movie.fps_num,
        }
    }

    pub fn fps_den(&self) -> u32 {
        match self {
            Self::Bink(file) => file.header.fps_den,
            Self::Webm(movie) => movie.fps_den,
        }
    }

    pub fn frame_count(&self) -> usize {
        match self {
            Self::Bink(file) => file.frame_index.len(),
            Self::Webm(movie) => movie.frame_count(),
        }
    }

    pub fn video_packet(&self, index: usize) -> Result<&[u8], AssetError> {
        match self {
            Self::Bink(file) => file.video_packet(index),
            Self::Webm(movie) => movie.video_packet(index),
        }
    }
}

/// Whether the movie `file_name` (`NAME.BIK`) can play: its replacement or
/// the Bink file is installed. Catalog presence only. A wasm build plays no
/// replacement, so only the Bink file counts there.
pub fn movie_installed(assets: &AssetManager, file_name: &str) -> bool {
    (PLAYS_REPLACEMENTS && assets.contains(&replacement_name(file_name)))
        || assets.contains(file_name)
}

/// Whether this build can decode a `.webm` replacement (no AV1 decoder on
/// wasm, `assets::av1_decode`).
const PLAYS_REPLACEMENTS: bool = cfg!(not(target_arch = "wasm32"));

/// Open the movie `file_name` (`NAME.BIK`): the parsed media and the archive
/// it came from. The replacement plays when it parses and its first picture
/// decodes; otherwise the Bink file does. `None` when neither file is
/// installed; an error when the installed file cannot play.
pub fn open_movie(
    assets: &AssetManager,
    file_name: &str,
) -> Option<Result<(MovieMedia, String), AssetError>> {
    let replacement = if PLAYS_REPLACEMENTS {
        open_replacement(assets, file_name)
    } else {
        None
    };
    let replacement_err = match replacement {
        Some(Ok(found)) => return Some(Ok(found)),
        Some(Err(err)) => Some(err),
        None => None,
    };
    let Some((bytes, source)) = assets.get_with_source_ref(file_name) else {
        return replacement_err.map(Err);
    };
    Some(BinkFile::parse(Arc::from(bytes)).map(|file| (MovieMedia::Bink(file), source.to_string())))
}

/// The `.webm` replacement of `file_name`, admitted only when its first
/// picture decodes (a picture that is not 8-bit 4:2:0 fails there). `None`
/// when it is not installed; an error, logged, when it cannot play.
fn open_replacement(
    assets: &AssetManager,
    file_name: &str,
) -> Option<Result<(MovieMedia, String), AssetError>> {
    let replacement = replacement_name(file_name);
    let (bytes, source) = assets.get_with_source_ref(&replacement)?;
    let opened = WebmMovie::parse(Arc::from(bytes)).and_then(|movie| {
        let mut decoder = Av1Decoder::new(movie.width, movie.height)?;
        decoder.decode_frame(movie.video_packet(0)?)?;
        Ok(movie)
    });
    Some(match opened {
        Ok(movie) => {
            log::info!(
                "Movie {file_name} plays from {replacement} ({source}): AV1 {}x{} at {}/{} fps, {} frames, {}",
                movie.width,
                movie.height,
                movie.fps_num,
                movie.fps_den,
                movie.frame_count(),
                if movie.audio.is_some() {
                    "Opus audio"
                } else {
                    "no audio"
                }
            );
            Ok((MovieMedia::Webm(movie), source.to_string()))
        }
        Err(err) => {
            log::warn!("Skipping movie {replacement} from {source}: {err}");
            Err(err)
        }
    })
}
