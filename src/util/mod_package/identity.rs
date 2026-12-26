//! Shared case folding, local-only content filtering and ordered checksum.
//! Unlisted project files and compiled HUD streams are handled by each
//! caller before hashing. Only the root-level metadata names are special.

pub const LAYOUT: &str = "VERAUI.INI";
pub const LIST: &str = "mod-files.txt";

/// Files in a mod's folder itself that players need not share, by
/// [`name_key`]: `mod.ini`, the mod's account of itself; `veraui.ini`, which
/// lays out the sidebar and only changes what a player sees
/// (docs/en/interface-layout.md); and the list, which only says what the others
/// are.
const UNCOMPARED: [&str; 3] = ["MOD.INI", LAYOUT, "MOD-FILES.TXT"];
/// `name`, a file in a mod's folder itself, is one that players need not
/// share ([`UNCOMPARED`]), or one of the mod's text files,
/// `strings.ini` and `strings.<tag>.ini`, which only change what one player
/// reads (`i18n::is_mod_strings_file`).
pub fn uncompared(name: &str) -> bool {
    UNCOMPARED.contains(&name_key(name).as_str()) || super::is_mod_strings_file(name)
}

/// Kinds of file, by the ending of their [`name_key`], that players of one
/// mod need not share (`FileList::digest`): what they hold only shows,
/// plays or tells one player something. They are text tables, fonts, movies,
/// the pictures only screens draw and documents. The simulation side (`sim`,
/// `rules`, `map`, `net`) reads no file of these kinds. A Rules, Art, AI or
/// mode INI or a map that includes one is compared as it was read, the
/// included file with it (`retail_sources::select_ini`). Where one of them
/// switches what else is read, another digest tells: in a folder of INI
/// additions it makes the folder a mod that adds none (`mod_additions`,
/// whose own notes are a shorter list), and beside a mod's parts it stops
/// their assembly, which changes every path (`util::mod_package`). A mod's
/// list still names them ([`FileList::scan`]).
///
/// RESIDUAL: a sound, EVA or theme INI that includes a file of these kinds
/// is no longer compared with it. Trigger: an Ares game whose such INI
/// names one in `[#include]`, and players whose copies of it differ. Effect:
/// as for the original game without a mod, whose sound, EVA and theme INIs
/// no room compares: a map trigger that takes such a list's number as a
/// value is refused at the start by the world it certifies. Rare.
///
/// Sounds, music and palettes are not among them. The sound, EVA and theme
/// lists number what a map's triggers name, a theme counts only while its
/// WAV is there (`rules::theme_ini`), and whether a palette loads decides a
/// building's death animation (`rules::effect_asset_catalog`). An archive
/// can hold any file, so every archive counts whatever it is named for.
const SHOWN_KINDS: [&str; 21] = [
    "CSF", "FNT", "BIK", "WEBM", "VQA", "PCX", "PNG", "WEBP", "JPG", "JPEG", "BMP", "GIF", "ICO",
    "TXT", "MD", "PDF", "RTF", "HTM", "HTML", "URL", "LOG",
];
/// The mouse pointer's shapes, which only the screen draws: the one file
/// among [`SHOWN_KINDS`] known by its whole name.
const SHOWN_NAMES: [&str; 1] = ["MOUSE.SHA"];
/// Whether the file under `key` only shows, plays or tells something
/// ([`SHOWN_KINDS`]). A name outside ASCII has no ending to tell by
/// ([`name_key`]) and counts as any other file.
pub fn only_shown(key: &str) -> bool {
    let name = key.rsplit('/').next().unwrap_or(key);
    SHOWN_NAMES.contains(&name)
        || name
            .rsplit_once('.')
            .is_some_and(|(_, kind)| SHOWN_KINDS.contains(&kind))
}

/// How a file's or folder's name counts in the digest: without ASCII case,
/// as the game finds files. A name with a letter outside ASCII counts as one
/// fixed mark, so only its place and what the file holds are compared:
/// systems spell such names differently (macOS can keep `é` as `e` and an
/// accent), and the same mod must give the same digest on each.
pub fn name_key(name: &str) -> String {
    if name.is_ascii() {
        name.to_ascii_uppercase()
    } else {
        "\u{fffd}".to_owned()
    }
}

/// Callers sort by (key, file digest) before invoking this helper.
pub fn digest_ordered<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a [u8; 32])>,
) -> ([u8; 32], bool) {
    let mut all = crate::util::sha256::Sha256::new();
    all.update(b"VERA20k mod files v1\0");
    let mut any = false;
    for (key, sha) in entries {
        if only_shown(key) {
            continue;
        }
        any = true;
        all.update(&(key.len() as u64).to_le_bytes());
        all.update(key.as_bytes());
        all.update(sha);
    }
    (all.finalize(), any)
}
