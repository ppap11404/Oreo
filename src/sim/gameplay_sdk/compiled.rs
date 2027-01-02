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
// SDK 1.0 at c21a7d35e2, before Plugin.dataAt. Existing rules embed their
// complete runtime. Only read this historical ID, never use it for new builds.
const CLASSIC_GAME_ABI: [u8; 32] = [
    0xe9, 0x17, 0x23, 0x0b, 0x85, 0x85, 0x1e, 0xdb, 0x59, 0xf0, 0x24, 0x7e, 0x2a, 0x18, 0x55, 0x87,
    0x9c, 0xbf, 0xf3, 0xff, 0xa8, 0xfc, 0x38, 0x02, 0x3a, 0xf1, 0xcb, 0x40, 0xb2, 0x32, 0x98, 0x71,
];
// The SDK immediately before OnProjectileUpdate gained flight control
// (53e9447ff4). Compiled campaigns carry their own event dispatcher.
const PRE_FLIGHT_GAME_ABI: [u8; 32] = [
    0xba, 0xe5, 0xfb, 0x1c, 0x6e, 0x72, 0x57, 0xce, 0x2d, 0x16, 0x01, 0x99, 0x33, 0x87, 0xe1, 0xae,
    0xb0, 0x04, 0x90, 0x35, 0x23, 0xd4, 0xbe, 0x1e, 0xd3, 0xf4, 0x52, 0x01, 0xc1, 0x59, 0x2e, 0x94,
];
// SDK before the read-only shield event (1a258a5c31). Already packaged
// projects carry their own event table. Do not inject the new handler.
const PRE_SHIELD_GAME_ABI: [u8; 32] = [
    0xe7, 0xda, 0xdf, 0x40, 0x61, 0xe7, 0x24, 0xe2, 0xe1, 0xaf, 0xc6, 0x98, 0x7a, 0xc3, 0x7c, 0x65,
    0x95, 0xd4, 0x54, 0xa9, 0x7e, 0xb0, 0x00, 0xc3, 0xc3, 0x60, 0x01, 0x77, 0xe0, 0x71, 0x73, 0xa5,
];
// The three shipped Polar Echo previews carried the same base prelude but
// successive versions of signals.lua. Their complete Lua runs in the HUD VM.
const STORY_PREVIEW_HUD_IDS: [&str; 3] = [
    "c471c8ed6783b255ca128770b5b40966a415698ac12b5f5e01dfcc8d93d83c4f", // radio
    "b5aa1be01ae48e65b31d8de3ec4c1270d0f8376403fdec742e730aaae31b4d06", // camera
    "3b5962ce3bfad79c65b9f76773e6a47a3794f8bcabc15481324d4ebce067f317", // callouts
];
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
    framework_id(hud, hud)
}
fn framework_id(hud: bool, signals: bool) -> [u8; 32] {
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
    if signals {
        sha.update(
            super::presentation::SIGNALS
                .replace("\r\n", "\n")
                .as_bytes(),
        );
    }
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
fn supported_abi(hud: bool, id: &[u8]) -> bool {
    if id == abi(hud) {
        return true;
    }
    if !hud {
        return id == CLASSIC_GAME_ABI || id == PRE_FLIGHT_GAME_ABI || id == PRE_SHIELD_GAME_ABI;
    }
    // Classic HUDs have no signal helpers. Never accept an unknown prelude.
    id == framework_id(true, false)
        || id.try_into().is_ok_and(|old| {
            STORY_PREVIEW_HUD_IDS.contains(&digest_hex(old).as_str())
        })
}
fn body(hud: bool, v: &[u8]) -> Result<&[u8], String> {
    if !(HEADER + 1..=HEADER + LIMIT).contains(&v.len())
        || !v.starts_with(if hud { HUD_TAG } else { GAME_TAG })
        || !supported_abi(hud, &v[8..40])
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
    compile_project(project, legacy, None)
}

/// Reserve a single typed, offline-only input on a named rules plugin. A
/// normal package has no slot. Running a campaign as a plain mod uses nil.
pub fn compile_campaign(
    project: &Project,
    legacy: Option<&[u8]>,
    owner: &str,
) -> Result<Records, String> {
    if !project.plugins.iter().any(|p| {
        p.id == owner
            && p.simulation.is_some()
            && p.data.is_object()
            && p.data.get("flow").is_none()
    }) {
        return Err("campaign requires one rules owner with a free flow field".into());
    }
    compile_project(project, legacy, Some(owner))
}
fn compile_project(
    project: &Project,
    legacy: Option<&[u8]>,
    campaign: Option<&str>,
) -> Result<Records, String> {
    let rules = project
        .bundle_for(legacy, campaign)?
        .ok_or("need gameplay plugins")?;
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
pub(super) fn flow_slot(owner: &str) -> Result<String, String> {
    if !key(owner) || owner == "oreo.legacy" {
        return Err("invalid campaign owner".into());
    }
    Ok(format!(
        "-- oreo-flow-v1 {owner}\nlocal sdk_flow_data=nil\n"
    ))
}

/// Only bind the compiler's exact preamble, before framework or author text.
/// Use the normal data validator and encoder. The result is a private, fully
/// validated record for this match. Neither the installed package nor the
/// loaded HUD, visibility metadata or plugin registration order is changed.
pub fn campaign_match(
    bytes: &[u8],
    owner: &str,
    payload: &serde_json::Value,
) -> Result<Vec<u8>, String> {
    if !payload.is_object() {
        return Err("campaign context must be a data object".into());
    }
    super::check_value(payload, 0)?;
    let game = decode_game(bytes)?;
    if !game.plugins.iter().any(|(id, _)| id == owner) {
        return Err("campaign owner not registered".into());
    }
    let mut header = Vec::new();
    header.extend_from_slice(NATIVE_LUA_TAG);
    header.extend_from_slice(GAMEPLAY_HEADER);
    header.extend_from_slice(super::mode::Vision::read(&game.bytes).line().as_bytes());
    let rest = game
        .bytes
        .strip_prefix(header.as_slice())
        .and_then(|b| b.strip_prefix(flow_slot(owner).ok()?.as_bytes()))
        .ok_or("no matching campaign input, rebuild the package")?;
    let mut data = String::from("local sdk_flow_data=");
    super::lua_value(payload, &mut data);
    if data.len() > 64 << 10 {
        return Err("campaign context exceeds 64 KiB".into());
    }
    let mut out = Vec::new();
    push(
        &mut out,
        &serde_json::to_vec(&game.plugins).map_err(|e| e.to_string())?,
    );
    out.extend_from_slice(&header);
    out.extend_from_slice(data.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(rest);
    // Campaign context changes the payload only. Keep the identity of
    // the verified framework actually embedded in this package.
    let mut bound = frame(false, &out)?;
    bound[8..40].copy_from_slice(&bytes[8..40]);
    decode_game(&bound)?;
    Ok(bound)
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

    fn classic_hud(plugins: &Order) -> Vec<u8> {
        let mut plain = Vec::new();
        push(&mut plain, &serde_json::to_vec(plugins).unwrap());
        let lua = format!(
            "{}\nUI.create{{id='classic',w=12,h=20}}\nreturn snapshot()",
            include_str!("presentation.lua").replace("\r\n", "\n")
        );
        push(&mut plain, lua.as_bytes());
        let mut bytes = frame(true, &plain).unwrap();
        bytes[8..40].copy_from_slice(&framework_id(true, false));
        bytes
    }

    #[test]
    fn gameplay_sdk_classic_campaign_binds_without_upgrading_embedded_rules() {
        let (tmp, _) = sample();
        let project = Project::read(tmp.path()).unwrap();
        let owner = "lab.shield";
        let records = compile_campaign(&project, None, owner).unwrap();
        assert_eq!(records.game[8..40], abi(false));
        assert_ne!(abi(false), CLASSIC_GAME_ABI);

        // Recreate the exact pre-dataAt runtime without a second copy of all
        // the SDK Lua sources. Derive its compiler ID just as the old writer did.
        let current = FRAMEWORK.replace("\r\n", "\n");
        // Pin each published dispatcher independently. Reading a package
        // must never grant a new subscription to its embedded rules.
        // Compiled campaigns embed their own targeting code. Use the exact
        // published source only in the fixture; changing today's predicates
        // must not redefine which published compiler IDs the reader accepts.
        let targets = include_str!("targets.lua").replace("\r\n", "\n");
        let published = crate::test_fixture::text("tests/fixtures/gameplay/targets_before_geometry.lua")
            .replace("\r\n", "\n");
        assert_eq!(current.matches(&targets).count(), 1);
        let historical = current.replacen(&targets, &published, 1);
        // The published command route did not carry object-argument bit 3.
        // Recreate that declaration in this fixture only. The accepted IDs
        // stay pinned to the actual released bytes.
        let start = historical
            .find("        -- Only the full positive int32")
            .unwrap();
        let end = start
            + historical[start..]
                .find("        publish(-1,p.id..\":duration.\"")
                .unwrap();
        let historical = [
            &historical[..start],
            "        publish(-1,p.id..\":cmd.\"..name,(p.index<<8) | spec.kind | (spec.actor and 4 or 0))\n",
            &historical[end..],
        ].concat();
        // View.object is authoring syntax only in the new compiler.
        // The published dispatcher ended the View table after View.set.
        let set = "                publish(scope or 0,p.id..\":\"..name,value)\n";
        let object = historical.find(set).unwrap() + set.len();
        let end = historical[object..]
            .find("            end\n        }\n        publish(-1,p.id..")
            .unwrap();
        let historical = [&historical[..object], &historical[object + end..]].concat();
        let prior = historical.replace("    OnShieldBroken=\"ShieldBroken\",\n", "");
        let prior_id = hash(&[GAME_TAG.as_slice(), API.as_bytes(), prior.as_bytes()].concat());
        assert_eq!(prior_id, PRE_SHIELD_GAME_ABI);
        let pre = prior.replace("        e.age=e.value\n", "");
        let begin = pre.find("        -- A later flight step").unwrap();
        let tail = pre[begin..]
            .find("        return\n    end\n    if answer==nil")
            .unwrap();
        let pre = [
            &pre[..begin],
            "        if reflectable and answer==\"reflect\" then return 0x52464c54 end\n",
            &pre[begin + tail..],
        ]
        .concat();
        let pre_id = hash(&[GAME_TAG.as_slice(), API.as_bytes(), pre.as_bytes()].concat());
        assert_eq!(pre_id, PRE_FLIGHT_GAME_ABI);
        let start = pre.find("    -- Read a single chapter").unwrap();
        let end = pre.find("    function plugin.trace(").unwrap();
        let old = [&pre[..start], &pre[end..]].concat();
        let id = hash(&[GAME_TAG.as_slice(), API.as_bytes(), old.as_bytes()].concat());
        assert_eq!(id, CLASSIC_GAME_ABI);
        let mut payload = body(false, &records.game).unwrap().to_vec();
        let at = payload
            .windows(current.len())
            .position(|s| s == current.as_bytes())
            .unwrap();
        for (framework, expected) in [(&prior, prior_id), (&pre, pre_id)] {
            let mut previous = payload.clone();
            previous.splice(at..at + current.len(), framework.bytes());
            let mut record = frame(false, &previous).unwrap();
            record[8..40].copy_from_slice(&expected);
            let bound =
                campaign_match(&record, owner, &serde_json::json!({"stage":"intro"})).unwrap();
            assert_eq!(bound[8..40], expected);
            assert!(
                decode_game(&bound)
                    .unwrap()
                    .bytes
                    .windows(framework.len())
                    .any(|s| s == framework.as_bytes())
            );
        }
        payload.splice(at..at + current.len(), old.bytes());
        let mut classic = frame(false, &payload).unwrap();
        classic[8..40].copy_from_slice(&id);
        let game = decode_game(&classic).unwrap();
        let ui = classic_hud(&game.plugins);
        decode_hud(&ui, &game.plugins).unwrap();
        let bound = campaign_match(&classic, owner, &serde_json::json!({"stage":"intro"})).unwrap();
        let bound = decode_game(&bound).unwrap();
        assert_eq!(bound.plugins, game.plugins);
        assert!(bound.bytes.windows(old.len()).any(|s| s == old.as_bytes()));
        decode_hud(&ui, &bound.plugins).unwrap();

        let mut unknown = classic.clone();
        unknown[8] ^= 1;
        assert!(decode_game(&unknown).is_err());
        *classic.last_mut().unwrap() ^= 1;
        assert!(decode_game(&classic).is_err());
    }

    #[test]
    fn gameplay_sdk_story_preview_ids_are_hud_only() {
        let (_, records) = sample();
        for hex in STORY_PREVIEW_HUD_IDS {
            let id: [u8; 32] = std::array::from_fn(|i| {
                u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()
            });
            let mut ui = records.hud.clone();
            ui[8..40].copy_from_slice(&id);
            assert!(body(true, &ui).is_ok());
            assert!(!supported_abi(false, &id));
            *ui.last_mut().unwrap() ^= 1;
            assert!(body(true, &ui).is_err());
            ui[8] ^= 1;
            assert!(!supported_abi(true, &ui[8..40]));
        }
        assert!(!supported_abi(true, &CLASSIC_GAME_ABI));
    }

    #[test]
    fn gameplay_sdk_classic_hud_prelude_remains_readable() {
        let (_, records) = sample();
        let game = decode_game(&records.game).unwrap();
        let mut bytes = classic_hud(&game.plugins);
        let mut hud = decode_hud(&bytes, &game.plugins).unwrap().remove(0);
        hud.refresh(0, 0, 1, 0, |_, _| {
            panic!("classic HUD must not schedule events")
        })
        .unwrap();
        assert_eq!(hud.widgets[0].id, "classic");
        *bytes.last_mut().unwrap() ^= 1;
        assert!(decode_hud(&bytes, &game.plugins).is_err());
    }

    #[test]
    fn gameplay_sdk_campaign_only_accepts_matching_unbound_slot_and_data() {
        let (tmp, regular) = sample();
        let owner = "lab.shield";
        let project = Project::read(tmp.path()).unwrap();
        let original = compile_campaign(&project, None, owner).unwrap();
        let payload =
            serde_json::json!({"stage":"relay","text":"\\\"\nend) -- ","stats":{"goal":128}});
        let a = campaign_match(&original.game, owner, &payload).unwrap();
        let b = campaign_match(&original.game, owner, &payload).unwrap();
        assert_eq!(a, b);
        assert_ne!(a, original.game);
        let before = decode_game(&original.game).unwrap();
        let after = decode_game(&a).unwrap();
        assert_eq!(after.plugins, before.plugins);
        assert_eq!(regular.hud, original.hud);
        assert_eq!(
            super::super::mode::Vision::read(&before.bytes).line(),
            super::super::mode::Vision::read(&after.bytes).line()
        );
        assert!(campaign_match(&regular.game, owner, &payload).is_err());
        assert!(campaign_match(&a, owner, &payload).is_err());
        assert!(campaign_match(&original.game, "other", &payload).is_err());
        assert!(campaign_match(&original.game, owner, &serde_json::json!({"bad":null})).is_err());
        assert!(campaign_match(&original.game, owner, &serde_json::json!([1, 2])).is_err());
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
