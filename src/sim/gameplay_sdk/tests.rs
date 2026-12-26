use super::*;
use std::path::PathBuf;

pub(super) fn plugin(root: &Path, folder: &str, id: &str, extra: &str) -> PathBuf {
    let path = root.join("Plugins").join(folder);
    fs::create_dir_all(&path).unwrap();
    fs::write(
        path.join("plugin.toml"),
        format!(
            r#"
[plugin]
id="{id}"
version="1.0.0"
api="1.0"
{extra}
[runtime]
simulation="logic.lua"
presentation="hud.lua"
"#
        ),
    )
    .unwrap();
    fs::write(path.join("logic.lua"), "function on_start() end\n").unwrap();
    fs::write(path.join("hud.lua"), "return {}\n").unwrap();
    path
}

#[test]
fn gameplay_sdk_order_identity_and_lua_diagnostics() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let a = plugin(
        root,
        "first",
        "a.game",
        "[dependencies]\n\"z.stats\"=\"^1.0\"",
    );
    plugin(root, "last", "z.stats", "");
    plugin(root, "middle", "b.hud", "");
    let p = Project::read(root).unwrap();
    assert_eq!(
        p.plugins.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        ["b.hud", "z.stats", "a.game"]
    );
    let bytes = p.bundle(None).unwrap();
    // Reverse both creation order and folder order. Plugin slots and the
    // simulation source are assigned by dependency and ID alone.
    let other = tempfile::tempdir().unwrap();
    plugin(other.path(), "middle", "b.hud", "");
    plugin(other.path(), "first", "z.stats", "");
    plugin(
        other.path(),
        "last",
        "a.game",
        "[dependencies]\n\"z.stats\"=\"^1.0\"",
    );
    let reordered = Project::read(other.path()).unwrap();
    assert_eq!(reordered.bundle(None).unwrap(), bytes);
    let compile = || Project::read(root).unwrap().bundle(None).unwrap();
    fs::write(a.join("hud.lua"), "return {label='test'}").unwrap();
    fs::write(a.join("logic.lua"), "function on_start() end\r\n").unwrap();
    assert_eq!(compile(), bytes);
    fs::write(a.join("logic.lua"), "function on_start() return 5 end\n").unwrap();
    assert_ne!(compile(), bytes);
    fs::write(a.join("logic.lua"), "function broken(\n").unwrap();
    let err = Project::read(root).unwrap_err();
    assert!(err.contains("a.game/logic.lua"), "{err}");
}

#[test]
fn gameplay_sdk_reject_bad_packages() {
    for (extra, other, err) in [
        ("[dependencies]\n\"b\"=\"^2\"", "", "needs b"),
        ("[dependencies]\n\"b\"=\"*\"", "enabled=false", "disabled"),
        (
            "[dependencies]\n\"b\"=\"*\"",
            "[dependencies]\n\"a\"=\"1.0\"",
            "cycle",
        ),
        ("conflicts=[\"b\"]", "", "conflicts"),
        ("unknown=true", "", "unknown"),
        ("budget=-1", "", "budget"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        plugin(tmp.path(), "x", "a", extra);
        plugin(tmp.path(), "y", "b", other);
        let message = Project::read(tmp.path()).unwrap_err();
        assert!(message.contains(err), "{message}");
    }
    let tmp = tempfile::tempdir().unwrap();
    plugin(tmp.path(), "x", "demo", "");
    plugin(tmp.path(), "y", "demo", "");
    assert!(Project::read(tmp.path()).unwrap_err().contains("duplicate"));
    for name in ["../x", "x/../x", "/x", "x:a", "x\\y", "x//y", "d:/c.lua"] {
        assert!(read_text(tmp.path(), name, 100).is_err());
    }
}

#[test]
fn gameplay_sdk_presentation_isolated_click_and_intent() {
    use super::presentation::{Hud, Intent, packet};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = plugin(root, "ui", "test.ui", "");
    fs::write(
        path.join("hud.lua"),
        r#"
assert(not vera and not io and not os and not load and not debug)
UI.create{id="label",text="Ready",x=0,y=0,w=120,h=24}
UI.create{id="button",kind="button",text="ARM",x=0,y=26,w=120,h=24,click=function(e)
    UI.set("label","text","unit "..e.selection)
    return UI.send("flare",e.index)
end}
"#,
    )
    .unwrap();
    let p = Project::read(root).unwrap();
    let mut hud = Hud::load(&p.plugins[0]).unwrap();
    assert_eq!(hud.widgets[0].text, "Ready");
    let action = hud.interact("button", [4, 2, 77, 9, 91]).unwrap().unwrap();
    assert_eq!(
        action,
        Intent {
            command: "flare".into(),
            arg: 4
        }
    );
    assert_eq!(hud.widgets[0].text, "unit 77");
    assert_eq!(packet(1, "flare", 77, 1, 112233, 4).unwrap().len(), 31);
    assert_eq!(packet(1, "", 0, 1, 0, 0), None);
    assert_eq!(packet(1, "hack", 0, 255, 0, 0), None);
}

#[test]
fn gameplay_sdk_bound_ui_errors_and_rejects_invalid_data() {
    use super::presentation::Hud;
    let tmp = tempfile::tempdir().unwrap();
    let path = plugin(tmp.path(), "broken", "test.ui", "");
    for source in [
        "while true do end",
        "UI.create{id='x',w=-1,h=2}",
        "UI.create{id='x',bind='io.bad',w=32,h=16}",
        "UI.create{id='x',w=40,h=12,color='invalid'}",
    ] {
        fs::write(path.join("hud.lua"), source).unwrap();
        let p = Project::read(tmp.path()).unwrap();
        assert!(Hud::load(&p.plugins[0]).is_err());
    }
}

#[test]
fn gameplay_sdk_invalid_ledgers_and_ambiguous_victory_fail_preflight() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let a = plugin(root, "a", "arena", "");
    let b = plugin(root, "b", "other", "");
    for path in [&a, &b] {
        let manifest = path.join("plugin.toml");
        fs::write(
            &manifest,
            fs::read_to_string(&manifest).unwrap() + "data=\"game.json\"\n",
        )
        .unwrap();
        fs::write(path.join("game.json"), "{}").unwrap();
    }
    let set = |s: &str| fs::write(a.join("game.json"), s).unwrap();
    for invalid in [
        r#"{"mode":{"id":"test","victory":"score"}}"#,
        r#"{"mode":{"id":"test","victory":"survive","duration":0}}"#,
        r#"{"mode":{"id":"test","fog":true}}"#,
        r#"{"attributes":{"hp":{"scope":"objects"}}}"#,
        r#"{"attributes":{"hp":{"min":10,"max":1}}}"#,
        r#"{"resources":{"ore":{"initial":100,"max":80}}}"#,
        r#"{"resources":{"ore":{"regen":1}}}"#,
        r#"{"resources":{"ore":{"period":0}}}"#,
    ] {
        set(invalid);
        assert!(Project::read(root).is_err(), "{invalid}");
    }
    let valid = r#"{"mode":{"id":"base","victory":"score","scoreLimit":50,"vision":"revealed","sharedVision":false}}"#;
    set(valid);
    let bytes = Project::read(root).unwrap().bundle(None).unwrap().unwrap();
    let vision = mode::Vision::read(&bytes);
    assert_eq!(vision.shared, Some(false));
    assert_eq!(vision.fog, Some(false));
    assert!(vision.reveal);
    fs::write(b.join("game.json"), valid).unwrap();
    assert!(Project::read(root).unwrap_err().contains("only one"));
}

#[test]
fn gameplay_sdk_check_ini_assets_and_ui_without_a_game_window() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let p = plugin(root, "project", "arena", "");
    fs::write(root.join("mod.ini"), "[Mod]\nName=Test\n").unwrap();
    assert!(check::validate_directory(root).unwrap().contains("arena"));
    fs::write(
        p.join("hud.lua"),
        r#"UI.create{id="portrait",kind="image",image="portrait.shp",x=0,y=0,w=20,h=20}"#,
    )
    .unwrap();
    assert!(
        check::validate_directory(root)
            .unwrap_err()
            .contains("portrait.shp")
    );
    fs::write(root.join("portrait.shp"), b"test only").unwrap();
    fs::write(root.join("rulesmd.ini"), "[Broken\nName=x").unwrap();
    assert!(
        check::validate_directory(root)
            .unwrap_err()
            .contains("rulesmd.ini:1")
    );
    fs::write(root.join("rulesmd.ini"), "[Valid]\nAmount=3").unwrap();
    assert!(check::validate_directory(root).is_ok());
}

#[test]
fn gameplay_sdk_checks_topology_and_animation_before_start() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    let p = plugin(root, "graph", "test.graph", "");
    let mf = p.join("plugin.toml");
    fs::write(
        &mf,
        fs::read_to_string(&mf).unwrap() + "data=\"game.json\"\n",
    )
    .unwrap();
    let check = |s: &str| {
        fs::write(p.join("game.json"), s).unwrap();
        Project::read(root)
    };
    for (bad, needle) in [
        (
            r#"{"behaviors":{"test":{"root":"a","nodes":[{"id":"a","kind":"cast","name":"Missing"}]}}}"#,
            "requires an active",
        ),
        (
            r#"{"timelines":{"test":{"duration":20,"keys":[{"kind":"bolt","at":1,"anchor":"actor"}]}}}"#,
            "bolt expects",
        ),
        (
            r#"{"behaviors":{"test":{"root":"a","nodes":[{"id":"a","kind":"sequence","children":["a"]}]}}}"#,
            "cycle",
        ),
        (
            r#"{"behaviors":{"test":{"root":"a","nodes":[{"id":"a","kind":"selector","children":["b"]}]}}}"#,
            "missing node",
        ),
        (
            r#"{"behaviors":{"test":{"root":"a","nodes":[{"id":"a","kind":"hunt"},{"id":"b","kind":"hunt"}]}}}"#,
            "unreachable",
        ),
        (
            r#"{"behaviors":{"test":{"root":"a","nodes":[{"id":"a","kind":"play","name":"missing"}]}}}"#,
            "unknown timeline",
        ),
        (
            r#"{"behaviors":{"test":{"root":"a","nodes":[{"id":"a","kind":"wait","frames":0}]}}}"#,
            "frames",
        ),
        (
            r#"{"timelines":{"test":{"duration":25,"keys":[{"at":26,"kind":"event","name":"x"}]}}}"#,
            "expected at",
        ),
        (
            r#"{"timelines":{"test":{"duration":25,"keys":[{"at":20,"kind":"scale","anchor":"actor","from":100,"to":50,"frames":7}]}}}"#,
            "extends",
        ),
        (
            r#"{"timelines":{"test":{"duration":25,"keys":[{"at":0,"kind":"event","name":"x","typo":1}]}}}"#,
            "unknown field",
        ),
    ] {
        let e = check(bad).unwrap_err();
        assert!(e.contains(needle), "{e} missing {needle}");
    }
    check(r#"{"behaviors":{"unit":{"root":"first","nodes":[{"id":"first","kind":"play","name":"spark"}]}},"timelines":{"spark":{"duration":30,"keys":[{"at":11,"kind":"rotate","from":120,"to":0,"frames":16,"anchor":"actor"}]}}}"#).unwrap();
}

#[test]
fn gameplay_sdk_reserves_authoring_metadata_and_keeps_roles_distinct() {
    let tmp = tempfile::tempdir().unwrap();
    let p = plugin(tmp.path(), "First", "first", "");
    let path = p.join("plugin.toml");
    let raw = fs::read_to_string(&path).unwrap();
    for text in [
        raw.replace("hud.lua", "LOGIC.lua"),
        format!("{raw}data=\"studio.json\"\n"),
    ] {
        fs::write(&path, text).unwrap();
        assert!(
            Project::read(tmp.path())
                .unwrap_err()
                .contains("distinct runtime")
        );
    }
    fs::write(&path, raw).unwrap();
    let p = Project::read(tmp.path()).unwrap();
    assert!(p.local_files.contains("PLUGINS/FIRST/HUD.LUA"));
    assert!(p.local_files.contains("PLUGINS/FIRST/STUDIO.JSON"));
    assert!(!p.local_files.contains("PLUGINS/FIRST/LOGIC.LUA"));
}

#[test]
fn gameplay_sdk_network_match_loads_only_agreed_bytes_while_editor_can_reload() {
    use crate::assets::asset_manager::AssetManager;
    use crate::sim::ext_modules::PreparedExtModules;
    let tmp = tempfile::tempdir().unwrap();
    let game = tempfile::tempdir().unwrap();
    let p = plugin(tmp.path(), "First", "first", "");
    let assets = AssetManager::from_loose_roots_with_mod_for_test(game.path(), tmp.path());
    let load = PreparedExtModules::read_mod_file;
    let old = assets.network_module(load).unwrap().unwrap();
    fs::write(
        p.join("logic.lua"),
        "function on_frame(tick) return 7 end\n",
    )
    .unwrap();
    assert_ne!(load(&assets).unwrap().unwrap(), old);
    assert_eq!(assets.network_module(load).unwrap().unwrap(), old);
}
