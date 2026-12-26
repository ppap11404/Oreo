//! Two compiled desktop records. The game receives the exact tagged rules
//! bytes produced by Project::bundle. Each HUD is a separate local VM.
//! Never accept VM bytecode, paths, dynamic libraries or a mixed source tree.
use super::{API, FRAMEWORK, MAX_PLUGINS, Project, key, plain, presentation::Hud};
use crate::map::ext_module_pack::lua::MAX_MOD_BYTES;
use crate::util::sha256::{Sha256, digest_hex};
use std::{collections::BTreeSet, fs, io::Read, path::Path};
use vera20k_wasm_ext::{GAMEPLAY_HEADER, NATIVE_LUA_TAG};

pub const GAME: &str = "Gameplay.ogc";
pub const HUD: &str = "Interface.ogc";
const GAME_TAG: &[u8; 8] = b"OGCsim\0\x01";
const HUD_TAG: &[u8; 8] = b"OGChud\0\x01";
const LIMIT: usize = 4 << 20;
const HEADER: usize = 8 + 32 + 32;
type Order = Vec<(String, String)>;

pub struct Game {
    pub plugins: Order,
    pub bytes: Vec<u8>,
}
pub struct Records {
    pub game: Vec<u8>,
    pub hud: Vec<u8>,
}
fn hash(data: &[u8]) -> [u8; 32] {
    let mut sha = Sha256::new();
    sha.update(data);
    sha.finalize()
}
fn abi(hud: bool) -> [u8; 32] {
    let mut sha = Sha256::new();
    sha.update(if hud { HUD_TAG } else { GAME_TAG });
    sha.update(API.as_bytes());
    sha.update(
        if hud {
            include_str!("presentation.lua")
        } else {
            FRAMEWORK
        }
        .replace("\r\n", "\n")
        .as_bytes(),
    );
    sha.finalize()
}
pub fn compiler_id(hud: bool) -> String {
    digest_hex(abi(hud))
}

fn frame(hud: bool, bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.is_empty() || bytes.len() > LIMIT {
        return Err("compiled record size".into());
    }
    let mut v = Vec::with_capacity(HEADER + bytes.len());
    v.extend_from_slice(if hud { HUD_TAG } else { GAME_TAG });
    v.extend_from_slice(&abi(hud));
    v.extend_from_slice(&hash(bytes));
    v.extend_from_slice(bytes);
    Ok(v)
}
fn body(hud: bool, v: &[u8]) -> Result<&[u8], String> {
    if !(HEADER + 1..=HEADER + LIMIT).contains(&v.len())
        || !v.starts_with(if hud { HUD_TAG } else { GAME_TAG })
        || v[8..40] != abi(hud)
    {
        return Err("incompatible Oreo record, rebuild this mod".into());
    }
    let b = &v[HEADER..];
    if hash(b) != v[40..HEADER] {
        return Err("corrupt Oreo record".into());
    }
    Ok(b)
}
fn push(v: &mut Vec<u8>, text: &[u8]) {
    v.extend_from_slice(&(text.len() as u32).to_le_bytes());
    v.extend_from_slice(text)
}
fn take<'a>(v: &mut &'a [u8]) -> Result<&'a [u8], String> {
    let (n, tail) = v.split_at_checked(4).ok_or("short record length")?;
    let size = u32::from_le_bytes(n.try_into().unwrap()) as usize;
    let (out, tail) = tail.split_at_checked(size).ok_or("short record")?;
    *v = tail;
    Ok(out)
}
fn order(v: &mut &[u8]) -> Result<Order, String> {
    let raw = take(v)?;
    if raw.len() > 64 << 10 {
        return Err("compiled plugin table size".into());
    }
    let list: Order = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    let mut names = BTreeSet::new();
    if !(1..=MAX_PLUGINS).contains(&list.len())
        || list.iter().any(|(name, ver)| {
            !key(name)
                || name == "oreo.legacy"
                || name.to_ascii_lowercase() != *name
                || name.contains("..")
                || name.ends_with('.')
                || !names.insert(name)
                || semver::Version::parse(ver).is_err()
        })
    {
        return Err("invalid compiled load order".into());
    }
    Ok(list)
}
pub fn compile(project: &Project, legacy: Option<&[u8]>) -> Result<Records, String> {
    let rules = project.bundle(legacy)?.ok_or("need gameplay plugins")?;
    let ids = project
        .plugins
        .iter()
        .map(|p| (&p.id, &p.version))
        .collect::<Vec<_>>();
    let id_bytes = serde_json::to_vec(&ids).map_err(|e| e.to_string())?;
    let mut game = Vec::new();
    push(&mut game, &id_bytes);
    game.extend_from_slice(&rules);
    let mut hud = Vec::new();
    push(&mut hud, &id_bytes);
    for p in &project.plugins {
        let text = Hud::source(p);
        push(&mut hud, text.as_bytes());
    }
    let records = Records {
        game: frame(false, &game)?,
        hud: frame(true, &hud)?,
    };
    let decoded = decode_game(&records.game)?;
    if decoded.bytes != rules {
        return Err("rules did not round-trip".into());
    }
    decode_hud(&records.hud, &decoded.plugins)?;
    Ok(records)
}
pub fn decode_game(v: &[u8]) -> Result<Game, String> {
    let mut v = body(false, v)?;
    let plugins = order(&mut v)?;
    let source = v
        .strip_prefix(NATIVE_LUA_TAG)
        .ok_or("expected tagged gameplay source")?;
    if source.len() > MAX_MOD_BYTES || !source.starts_with(GAMEPLAY_HEADER) || source.contains(&0) {
        return Err("invalid gameplay source".into());
    }
    let text = std::str::from_utf8(source).map_err(|e| e.to_string())?;
    vera20k_wasm_ext::check_lua(text)?;
    Ok(Game {
        plugins,
        bytes: v.to_vec(),
    })
}
pub fn decode_hud(v: &[u8], expected: &[(String, String)]) -> Result<Vec<Hud>, String> {
    let mut v = body(true, v)?;
    let list = order(&mut v)?;
    if list != expected {
        return Err("HUD plugin order mismatch".into());
    }
    let mut huds = Vec::new();
    let mut total = 0;
    for (name, _) in list {
        let script = std::str::from_utf8(take(&mut v)?).map_err(|e| e.to_string())?;
        if !script.starts_with(&include_str!("presentation.lua").replace("\r\n", "\n"))
            || script.as_bytes().contains(&0)
        {
            return Err("invalid compiled HUD text".into());
        }
        let hud = Hud::load_source(&name, script).map_err(|e| format!("{name} UI: {e}"))?;
        total += hud.widgets.len();
        if total > 512 {
            return Err("project exceeds 512 controls".into());
        }
        huds.push(hud);
    }
    if !v.is_empty() {
        return Err("unexpected bytes after HUD".into());
    }
    Ok(huds)
}
fn file(root: &Path, name: &str) -> Result<Vec<u8>, String> {
    let p = root.join(name);
    let meta = plain(&p)?;
    if !meta.is_file() || meta.len() > (HEADER + LIMIT) as u64 {
        return Err(format!("invalid {name}"));
    }
    let mut v = Vec::new();
    fs::File::open(&p)
        .and_then(|f| f.take((HEADER + LIMIT + 1) as u64).read_to_end(&mut v))
        .map_err(|e| e.to_string())?;
    Ok(v)
}
pub fn read_game(root: &Path) -> Result<Game, String> {
    for name in ["Plugins", "rules.lua"] {
        if root.join(name).try_exists().map_err(|e| e.to_string())? {
            return Err("cannot mix compiled and loose gameplay".into());
        }
    }
    decode_game(&file(root, GAME)?)
}
pub fn read_hud(root: &Path) -> Result<Vec<Hud>, String> {
    let game = read_game(root)?;
    decode_hud(&file(root, HUD)?, &game.plugins)
}

#[cfg(all(test, tests_sim_c_g))]
mod tests {
    use super::*;

    fn sample() -> (tempfile::TempDir, Records) {
        let tmp = tempfile::tempdir().unwrap();
        super::super::tests::plugin(tmp.path(), "entry", "lab.shield", "");
        let project = Project::read(tmp.path()).unwrap();
        let records = compile(&project, None).unwrap();
        assert_eq!(
            decode_game(&records.game).unwrap().bytes,
            project.bundle(None).unwrap().unwrap()
        );
        (tmp, records)
    }

    #[test]
    fn rejects_corruption_mixed_sources_and_incompatible_hud() {
        let (source, r) = sample();
        let game = decode_game(&r.game).unwrap();
        assert_eq!(decode_hud(&r.hud, &game.plugins).unwrap().len(), 1);
        assert!(decode_hud(&r.hud, &[("lab.shield".into(), "2.0.0".into())]).is_err());
        assert!(decode_game(&r.hud).is_err());
        assert!(decode_hud(&r.game, &game.plugins).is_err());
        for record in [&r.game, &r.hud] {
            for n in [0, 8, 40, HEADER, record.len() - 1] {
                let mut wrong = record.to_vec();
                wrong[n] ^= 1;
                for raw in [&record[..n], &wrong] {
                    assert!(decode_game(raw).is_err());
                    assert!(decode_hud(raw, &game.plugins).is_err());
                }
            }
        }
        fs::write(source.path().join(GAME), &r.game).unwrap();
        assert!(read_game(source.path()).is_err());
        let runtime = tempfile::tempdir().unwrap();
        fs::write(runtime.path().join(GAME), &r.game).unwrap();
        assert!(read_game(runtime.path()).is_ok());
        assert!(read_hud(runtime.path()).is_err());
        fs::write(runtime.path().join(HUD), &r.hud).unwrap();
        assert!(read_hud(runtime.path()).is_ok());
        fs::write(runtime.path().join("rules.lua"), b"return {}").unwrap();
        assert!(read_game(runtime.path()).is_err());
    }

    #[test]
    fn validates_internal_content_even_with_a_valid_envelope() {
        let (_, r) = sample();
        let game = decode_game(&r.game).unwrap();
        for table in [
            "[]",
            r#"[["foo","1.0.0"],["foo","1.0.0"]]"#,
            r#"[["..","1.0.0"]]"#,
            r#"[["oreo.legacy","1.0.0"]]"#,
            r#"[["p","not-semver"]]"#,
        ] {
            let mut v = Vec::new();
            push(&mut v, table.as_bytes());
            v.extend_from_slice(&game.bytes);
            assert!(decode_game(&frame(false, &v).unwrap()).is_err());
        }
        let mut v = Vec::new();
        push(&mut v, &serde_json::to_vec(&game.plugins).unwrap());
        for bytes in [b"\x1bLua".as_slice(), b"return {}"] {
            let mut value = v.clone();
            value.extend_from_slice(NATIVE_LUA_TAG);
            value.extend_from_slice(bytes);
            assert!(decode_game(&frame(false, &value).unwrap()).is_err());
        }
        v.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_hud(&frame(true, &v).unwrap(), &game.plugins).is_err());
        let mut extra = body(true, &r.hud).unwrap().to_vec();
        extra.push(0);
        assert!(decode_hud(&frame(true, &extra).unwrap(), &game.plugins).is_err());
    }
}
