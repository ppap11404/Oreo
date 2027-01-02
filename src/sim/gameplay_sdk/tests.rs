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
fn gameplay_sdk_ui_signals_coalesce_and_survive_compilation() {
    use super::presentation::Hud;
    let tmp = tempfile::tempdir().unwrap();
    let path = plugin(tmp.path(), "radio", "test.comms", "");
    fs::write(
        path.join("hud.lua"),
        r#"
UI.create{id="message",text="idle",w=300,h=30}
local changes,frames=0,0
UI.onChange("global.line",function(value,old,e)
    changes=changes+1
    assert((changes==1 and old==nil) or (changes==2 and old==1))
    assert(e.frame==4 and e.house==12 and e.selection==80)
    UI.set("message","text",UI.content.lines[value])
end)
UI.onUpdate(50,function(e)
    frames=frames+1
    UI.set("message","value",changes*100+frames)
end)
"#,
    )
    .unwrap();
    let mut p = Project::read(tmp.path()).unwrap();
    p.plugins[0].data = serde_json::json!({"hud":{"lines":["收到","雪夜"]}});
    let records = compiled::compile(&p, None).unwrap();
    let mut huds = compiled::decode_hud(
        &records.hud,
        &compiled::decode_game(&records.game).unwrap().plugins,
    )
    .unwrap();
    huds.push(Hud::load(&p.plugins[0]).unwrap());
    for mut h in huds {
        for (ms, val, text, total) in [
            (0, 1, "收到", 101),
            (1, 1, "收到", 101),
            (49, 2, "雪夜", 101),
            (50, 2, "雪夜", 202),
            (500, 2, "雪夜", 203),
        ] {
            h.refresh(ms, 4, 12, 80, |id, k| {
                assert_eq!((id, k), ("test.comms", "global.line"));
                val
            })
            .unwrap();
            assert_eq!(
                (h.widgets[0].text.as_str(), h.widgets[0].value),
                (text, total)
            );
        }
    }
}

#[test]
fn gameplay_sdk_ground_layers_roundtrip_compile_and_clear() {
    use super::presentation::Hud;
    let tmp = tempfile::tempdir().unwrap();
    let path = plugin(tmp.path(), "zones", "test.zones", "");
    fs::write(
        path.join("hud.lua"),
        r##"
UI.onChange("global.mask",function(v)
    if v==1 then
        UI.ground{{id="a",kind="circle",color="#FFC850",points={0},radius=4},
            {id="g",kind="route",color="#40FFFF",points={7,4,2},animated=false,opacity=75}}
    elseif v==2 then UI.ground{}
    else UI.ground{{id="bad",kind="route",color="#010101",points={0}}} end
end)
"##,
    )
    .unwrap();
    let p = Project::read(tmp.path()).unwrap();
    let records = compiled::compile(&p, None).unwrap();
    let mut huds = compiled::decode_hud(
        &records.hud,
        &compiled::decode_game(&records.game).unwrap().plugins,
    )
    .unwrap();
    assert_eq!(huds.len(), 1);
    huds.push(Hud::load(&p.plugins[0]).unwrap());
    for mut h in huds {
        h.refresh(20, 10, 3, 0, |_, _| 1).unwrap();
        assert_eq!(h.ground.len(), 2);
        assert_eq!(h.ground[1].points, [7, 4, 2]);
        assert!(!h.ground[1].animated);
        assert_eq!(h.ground[1].opacity, 75);
        h.refresh(30, 11, 3, 0, |_, _| 2).unwrap();
        assert!(h.ground.is_empty());
        h.refresh(40, 12, 3, 0, |_, _| 1).unwrap();
        assert!(h.refresh(50, 13, 3, 0, |_, _| 3).is_err());
        assert!(h.ground.is_empty());
    }
}

#[test]
fn gameplay_sdk_ui_callouts_replace_clear_and_survive_compilation() {
    use super::presentation::Hud;
    let tmp = tempfile::tempdir().unwrap();
    let path = plugin(tmp.path(), "field", "test.field", "");
    fs::write(path.join("hud.lua"), r#"
UI.create{id="note",text="keep",w=120,h=22}
UI.onChange("global.page",function(v)
    if v==1 then
        UI.callouts{{id="t",kind="bubble",speaker="甲",text="到站",object=24},
            {id="g",kind="marker",text="车队",waypoint=4,bind="global.@truck",icon="escort",edge=true}}
    elseif v==2 then UI.callouts{}
    else UI.callouts{{id="bad",kind="bubble",text="无位置"}} end
end)
"#).unwrap();
    let p = Project::read(tmp.path()).unwrap();
    let records = compiled::compile(&p, None).unwrap();
    let mut huds = compiled::decode_hud(
        &records.hud,
        &compiled::decode_game(&records.game).unwrap().plugins,
    )
    .unwrap();
    huds.push(Hud::load(&p.plugins[0]).unwrap());
    for mut h in huds {
        h.refresh(20, 10, 3, 0, |_, _| 1).unwrap();
        assert_eq!(h.callouts.len(), 2);
        assert_eq!(h.callouts[0].start, Some(9));
        assert_eq!(h.callouts[0].frames, Some(100));
        assert_eq!(h.callouts[1].bind, "global.@truck");
        h.refresh(30, 11, 3, 0, |_, _| 1).unwrap();
        assert_eq!(h.callouts[0].start, Some(9));
        h.refresh(40, 12, 3, 0, |_, _| 2).unwrap();
        assert!(h.callouts.is_empty());
        h.refresh(50, 13, 3, 0, |_, _| 1).unwrap();
        assert!(h.refresh(60, 14, 3, 0, |_, _| 3).is_err());
        assert!(h.callouts.is_empty());
        assert_eq!(h.widgets[0].text, "keep");
    }
}

#[test]
fn gameplay_sdk_ui_observer_failure_cannot_enqueue_an_order() {
    use super::presentation::Hud;
    let tmp = tempfile::tempdir().unwrap();
    let path = plugin(tmp.path(), "hud", "test.comms", "");
    for invalid in [
        "UI.onChange('private.secret',function() end)",
        "UI.onChange('global.@',function() end)",
        "UI.onChange('house.@@lead',function() end)",
        "UI.onUpdate(0,function() end)",
        "for i=1,25 do UI.onChange('global.v'..i,function() end) end",
    ] {
        fs::write(path.join("hud.lua"), invalid).unwrap();
        assert!(Hud::load(&Project::read(tmp.path()).unwrap().plugins[0]).is_err());
    }
    for invalid in [
        "return UI.send('force',1)",
        "UI.set('next','w',0)",
        "UI.create{id='extra',w=1,h=1}",
        "UI.set('next','kind','panel')",
        "UI.voice('undeclared.wav')",
        "UI.callouts{oops={}}",
        "UI.callouts{{id='bad',kind='marker',object=7,text='x',command='force'}}",
        "error('failed')",
    ] {
        fs::write(
            path.join("hud.lua"),
            format!(
                r#"
UI.create{{id="next",kind="button",w=100,h=30,click=function() return UI.send("ok") end}}
UI.onChange("global.x", function() {invalid} end)
"#
            ),
        )
        .unwrap();
        let mut h = Hud::load(&Project::read(tmp.path()).unwrap().plugins[0]).unwrap();
        assert!(h.refresh(0, 0, 0, 0, |_, _| 2).is_err());
        assert_eq!(h.widgets[0].w, 100);
        h.refresh(20, 1, 1, 2, |_, _| panic!("observer was not retired"))
            .unwrap();
        let intent = h.interact("next", [0; 5]).unwrap().unwrap();
        assert_eq!(intent.command, "ok");
        assert_eq!(h.widgets[0].w, 100);
    }
}

#[test]
fn gameplay_sdk_ui_voice_is_local_declared_and_independent_of_widget_edits() {
    use super::presentation::Hud;
    let tmp = tempfile::tempdir().unwrap();
    let path = plugin(tmp.path(), "radio", "test.radio", "");
    fs::write(
        path.join("hud.lua"),
        r#"
UI.create{id="call",kind="button",w=110,h=24,text="test",click=function() UI.voice("") end}
UI.create{id="second",w=80,h=24,text="still"}
UI.onChange("global.a",function(v)
    if v==1 then UI.voice("cue.wav")
    elseif v==2 then UI.set("second","text","new")
    else UI.voice("../cue.wav") end
end)
"#,
    )
    .unwrap();
    let mut p = Project::read(tmp.path()).unwrap();
    p.plugins[0].data = serde_json::json!({"files":["cue.wav","../cue.wav"]});
    let mut hud = Hud::load(&p.plugins[0]).unwrap();
    hud.refresh(0, 0, 0, 0, |_, _| 1).unwrap();
    assert_eq!(hud.take_voice().as_deref(), Some("cue.wav"));
    assert_eq!(hud.take_voice(), None);
    hud.refresh(20, 1, 0, 0, |_, _| 2).unwrap();
    assert_eq!(hud.widgets[0].text, "test");
    assert_eq!(hud.widgets[1].text, "new");
    assert!(hud.interact("call", [0; 5]).unwrap().is_none());
    assert_eq!(hud.take_voice().as_deref(), Some(""));
    assert!(hud.refresh(40, 2, 0, 0, |_, _| 3).is_err());
    assert!(hud.take_voice().is_none());
    for bad in [
        "../cue.wav",
        "a/b.wav",
        "bad:track.wav",
        "a..b.wav",
        ".wav",
        "a.png",
        "",
    ] {
        assert!(check::voice_bytes(tmp.path(), bad).is_err());
    }
    let f = tmp.path().join("cue.wav");
    fs::write(&f, b"sound").unwrap();
    assert_eq!(check::voice_bytes(tmp.path(), "cue.wav").unwrap(), b"sound");
    fs::File::create(&f).unwrap().set_len(4194305).unwrap();
    assert!(check::voice_bytes(tmp.path(), "cue.wav").is_err());
}

#[test]
fn gameplay_sdk_storywatch_ledger_pages_twenty_goals_and_expires_notices() {
    use super::presentation::Hud;
    let tmp = tempfile::tempdir().unwrap();
    let path = plugin(tmp.path(), "ledger", "story.goals", "");
    fs::write(
        path.join("hud.lua"),
        include_str!("../../../examples/gameplay/Storywatch/Plugins/Goals/ui.lua"),
    )
    .unwrap();
    let mut p = Project::read(tmp.path()).unwrap();
    p.plugins[0].layout = serde_json::from_str(include_str!(
        "../../../examples/gameplay/Storywatch/Plugins/Goals/ui.json"
    ))
    .unwrap();
    let mut goals = (1..=20)
        .map(|i| {
            serde_json::json!({
                "id":format!("goal{i}"), "title":format!("任务{i}"), "kind":"side", "max":15
            })
        })
        .collect::<Vec<_>>();
    goals[19]["waypoint"] = serde_json::json!(0);
    p.plugins[0].data = serde_json::json!({"hud":{"goals":goals}});
    let mut hud = Hud::load(&p.plugins[0]).unwrap();
    let entry = |h: &Hud, id: &str| h.widgets.iter().find(|w| w.id == id).unwrap().clone();
    let refresh = |h: &mut Hud, ts, version| {
        h.refresh(ts, 2, 1, 0, |_, key| match key {
            "global.revision" => version,
            "global.row20" if version > 1 => 2_000_015,
            _ => 1_000_003,
        })
        .unwrap();
    };
    refresh(&mut hud, 0, 1);
    assert_eq!(entry(&hud, "pages").text, "1/5  >");
    assert!(entry(&hud, "pages").tooltip.is_empty());
    assert!(entry(&hud, "focus4").hidden);
    assert!(!entry(&hud, "group4").hidden);
    assert_eq!(entry(&hud, "name1").text, "任务1");
    assert!(entry(&hud, "alert").hidden);
    refresh(&mut hud, 100, 2);
    assert_eq!(entry(&hud, "alert").text, "已完成  ·  任务20");
    assert!(!entry(&hud, "alert").hidden);
    for _ in 0..4 {
        hud.interact("pages", [0; 5]).unwrap();
    }
    assert_eq!(entry(&hud, "state4").text, "完成");
    assert_eq!(entry(&hud, "focus4").arg, 20);
    assert!(!entry(&hud, "focus4").hidden);
    assert!(entry(&hud, "group4").hidden);
    assert!(entry(&hud, "alert").hidden);
    hud.interact("fold", [0; 5]).unwrap();
    assert!(entry(&hud, "name4").hidden);
    assert!(entry(&hud, "focus4").hidden);
    assert!(!entry(&hud, "alert").hidden);
    refresh(&mut hud, 3400, 2);
    assert!(entry(&hud, "alert").hidden);
    hud.interact("fold", [0; 5]).unwrap();
    hud.interact("pages", [0; 5]).unwrap();
    assert_eq!(entry(&hud, "pages").text, "1/5  >");
    assert!(entry(&hud, "focus4").hidden);
}

#[test]
fn gameplay_sdk_storywatch_voice_changes_only_with_a_page_or_explicit_replay() {
    use super::presentation::Hud;
    let tmp = tempfile::tempdir().unwrap();
    let path = plugin(tmp.path(), "radio", "story.radio", "");
    fs::write(
        path.join("hud.lua"),
        include_str!("../../../examples/gameplay/Storywatch/Plugins/Radio/ui.lua"),
    )
    .unwrap();
    let mut p = Project::read(tmp.path()).unwrap();
    p.plugins[0].layout = serde_json::from_str(include_str!(
        "../../../examples/gameplay/Storywatch/Plugins/Radio/ui.json"
    ))
    .unwrap();
    p.plugins[0].data = serde_json::from_str(include_str!(
        "../../../examples/gameplay/Storywatch/Plugins/Radio/game.json"
    ))
    .unwrap();
    let mut hud = Hud::load(&p.plugins[0]).unwrap();
    let refresh = |h: &mut Hud, ts, page| {
        h.refresh(ts, 2, 1, 0, |_, key| match key {
            "global.page" | "global.serial" => page,
            "global.@subject1" => 207,
            "global.log1" => page * 4,
            "global.log2" if page > 2 => (page - 1) * 4,
            _ => 0,
        })
        .unwrap();
    };
    refresh(&mut hud, 0, 2);
    assert_eq!(hud.take_voice().as_deref(), Some("radio-contact.wav"));
    let shot = hud.take_scene().unwrap();
    assert_eq!(shot.mode, super::scene::Mode::Movie);
    assert_eq!((shot.frames, shot.skip.as_str()), (222, "skip"));
    assert_eq!(shot.filter, "polar-signal.wgsl");
    assert_eq!((shot.camera[0].waypoint, shot.camera[0].follow), (2, 207));
    refresh(&mut hud, 850, 2);
    assert!(hud.take_scene().is_none());
    assert!(hud.take_voice().is_none());
    refresh(&mut hud, 900, 3);
    assert_eq!(hud.take_voice().as_deref(), Some("radio-silence.wav"));
    for click in ["history", "earlier"] {
        assert!(hud.interact(click, [0; 5]).unwrap().is_none());
        assert_eq!(hud.take_voice().as_deref(), Some(""));
    }
    assert!(hud.interact("replay", [0; 5]).unwrap().is_none());
    assert_eq!(hud.take_voice().as_deref(), Some("radio-contact.wav"));
    refresh(&mut hud, 1200, 0);
    assert_eq!(hud.take_scene().unwrap().mode, super::scene::Mode::Stop);
    assert_eq!(hud.take_voice().as_deref(), Some(""));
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

#[test]
fn gameplay_sdk_fx_deltas_are_local_and_delivered_once() {
    use super::presentation::Hud;
    let script = r#"
local beam
UI.onChange("frame",function(v,previous,ctx)
    if v==1 then beam=FX.spawn("Ribbon",{follow=ctx.selection,radius=6,params={heat=0.75}})
    elseif v==2 then FX.update(beam,{strength=0.5})
    else FX.stop(beam,8) end
end)
UI.create{id="tap",kind="button",w=80,h=24,click=function()
    FX.signal("impact",{position={128,256,0}})
end}
"#;
    let mut hud = Hud::load(&Plugin {
        id: "test.fx".into(),
        version: "1.0.0".into(),
        settings: Value::Null,
        data: Value::Null,
        layout: Value::Null,
        simulation: None,
        presentation: Some(script.into()),
        dependencies: Vec::new(),
        budget: 120000,
        critical: true,
    })
    .unwrap();
    for (i, op) in ["spawn", "update", "stop"].into_iter().enumerate() {
        hud.refresh(i as u64 * 20, i as u32, 1, 33, |_, _| i as i64 + 1)
            .unwrap();
        let delta = hud.take_fx();
        assert_eq!(delta.len(), 1);
        assert_eq!(delta[0]["op"], op);
        assert_eq!(delta[0]["handle"], 1);
        if i == 0 {
            assert_eq!(delta[0]["follow"], 33);
        }
        assert!(hud.take_fx().is_empty());
    }
    assert!(hud.interact("tap", [0; 5]).unwrap().is_none());
    assert_eq!(hud.take_fx()[0]["op"], "signal");
}
