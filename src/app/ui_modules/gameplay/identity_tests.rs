use super::*;
use crate::app::ui_modules::{LocalFacts, Source, Viewer};
use crate::rules::ruleset::RuleSet;
use crate::sim::{
    arena_fixture::{clear_ground_ini, rival_arena},
    ext_modules::{PreparedExtModules, house_ref},
    runtime::{SimResources, SimRuntime},
    vision::FogState,
};

fn arena(extra: u16) -> (SimRuntime, Viewer, u64, u64) {
    let ini = clear_ground_ini(
        "[Countries]\n0=Americans\n1=Russians\n\
        [VehicleTypes]\n0=MTNK\n[MTNK]\nStrength=300\nSpeed=4\n\
        Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\nMovementZone=Normal\n",
    );
    let rules = RuleSet::from_ini(&ini).unwrap();
    let mut sim = rival_arena(&rules, 73);
    let player = sim.interner().get("Americans").unwrap();
    let viewer = Viewer {
        house: house_ref(sim.houses().index_of(player).unwrap()),
        spectator: false,
        sees_whole_map: false,
    };
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(player));
    sim.session_mut_for_test()
        .game_options_mut_for_test()
        .fog_of_war = true;
    sim.resolve_type_handles(&rules);
    let hidden = sim
        .spawn_object("MTNK", "Russians", 26, 10, 0, &rules)
        .unwrap();
    for i in 0..extra {
        sim.spawn_object("MTNK", "Russians", 20 + i, 16, 0, &rules)
            .unwrap();
    }
    let own = sim
        .spawn_object("MTNK", "Americans", 4, 4, 0, &rules)
        .unwrap();
    sim.resolve_type_handles(&rules);
    *sim.fog_mut_for_test() = FogState::new(32, 32);
    let rt = SimRuntime {
        simulation: sim,
        resources: std::sync::Arc::new(SimResources::new(rules)),
    };
    (rt, viewer, hidden, own)
}

fn view(rt: &SimRuntime, player: Viewer) -> ClientView<'_> {
    ClientView::new(rt, player, LocalFacts::default(), Source::Mod)
}

/// Existing scalar-only drag tests use the same final encoder as a real click.
pub(super) fn packet_bytes(hud: &mut Gameplay) -> Vec<Vec<u8>> {
    let (rt, player, _, _) = arena(0);
    hud.take_packets(&view(&rt, player), &LocalState::new())
        .into_iter()
        .map(|(bytes, _)| bytes)
        .collect()
}

fn plugin_hud(rt: &mut SimRuntime, logic: &str, ui: &str) -> Gameplay {
    plugin_with_data(rt, logic, ui, None)
}

fn plugin_with_data(rt: &mut SimRuntime, logic: &str, ui: &str, data: Option<&str>) -> Gameplay {
    let folder = tempfile::tempdir().unwrap();
    let plugin = folder.path().join("Plugins/Observer");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(
        plugin.join("plugin.toml"),
        r#"
[plugin]
id="scope"
api="1.0"
version="1.0.0"
[runtime]
simulation="logic.lua"
presentation="hud.lua"
"#,
    )
    .unwrap();
    std::fs::write(plugin.join("logic.lua"), logic).unwrap();
    std::fs::write(plugin.join("hud.lua"), ui).unwrap();
    if let Some(data) = data {
        use std::io::Write;
        let mut manifest = std::fs::OpenOptions::new()
            .append(true)
            .open(plugin.join("plugin.toml"))
            .unwrap();
        writeln!(&mut manifest, "data=\"game.json\"").unwrap();
        std::fs::write(plugin.join("game.json"), data).unwrap();
    }
    let project = Project::read(folder.path()).unwrap();
    let bytes = project.bundle(None).unwrap().unwrap();
    let ini = crate::rules::ini_parser::IniFile::empty();
    let prepared = PreparedExtModules::load(&ini, Some(&bytes), &ini, 0, 0).unwrap();
    rt.simulation
        .install_scenario_ext_modules(&rt.resources.rules, prepared, ini)
        .unwrap();
    Gameplay::read(folder.path()).unwrap()
}

fn with_hud(rt: &mut SimRuntime, own: u64) -> Gameplay {
    plugin_hud(
        rt,
        &format!(
            r#"
View.set("tech",87,{own})
View.set("ai.target",{own},{own})
Commands.register("cast",{{actor=true,max=2147483647}},function(e)
    assert(e.arg == e.actor and vera.get(e.actor,"Owner") == e.sender)
end)
"#
        ),
        r#"
UI.create{id="tap",kind="button",text="tap",bind="selection",w=140,h=30,
    click=function(e)
        assert(e.selection==e.value)
        UI.set("seen","text","click "..e.selection)
        return UI.send("cast",e.selection)
    end}
UI.create{id="seen",text="pending",x=160,w=180,h=24}
UI.create{id="unit",kind="world",bind="selection",text="{unit}/{value}",w=160,h=24}
UI.create{id="tech",kind="world",bind="unit.tech",text="{value}",w=80,h=24}
UI.create{id="target",kind="world",bind="unit.ai.target",text="{value}",w=80,h=24}
UI.onChange("selection",function(value,previous,ctx)
    assert(value==ctx.selection)
    UI.set("seen","text","watch "..ctx.selection)
    FX.spawn("Ribbon",{follow=ctx.selection,target=ctx.selection})
    UI.callouts({{id="tag",kind="marker",object=ctx.selection,text="ok"}})
end)
"#,
    )
}

#[test]
fn hud_identity_real_lua_selection_does_not_reveal_other_births() {
    let mut traces = Vec::new();
    let mut actors = Vec::new();
    for extra in [0, 5] {
        let (mut rt, viewer, hidden, own) = arena(extra);
        let mut hud = with_hud(&mut rt, own);
        let before = rt.simulation.state_hash();
        let mut selected = vec![hidden, own];
        let mut view = view(&rt, viewer);
        view.set_visible_selection(&mut selected);
        let mut local = LocalState::new();
        local.begin_view(viewer);
        hud.update(
            &view,
            &mut local,
            (0, 0, 1280, 720),
            [0; 2],
            50,
            (1280, 720),
            false,
            &mut crate::app::presentation::story::Director::default(),
        );
        let handle = hud.selected.handle;
        assert!(handle > i64::from(i32::MAX));
        assert_eq!(local.resolve(handle), Some(own as i64));
        assert_eq!(local.handles.handle(hidden), None);
        assert_eq!(hud.hits[0].value, handle);
        assert_eq!(hud.huds[0].widgets[1].text, format!("watch {handle}"));
        assert_eq!(hud.world[0].0, own);
        assert_eq!(hud.world[0].1, format!("{handle}/{handle}"));
        assert_eq!(hud.world[1].1, "87");
        assert_eq!(hud.world[2].1, handle.to_string());
        let (_, _, raw, disclosed) = hud.notes().next().unwrap();
        assert_eq!((raw, disclosed), (own, handle as u64));
        let mut fx = hud.huds[0].take_fx().pop().unwrap();
        assert_eq!(fx["follow"], handle);
        assert!(identity::resolve_fx(&view, &local, &mut fx));
        assert_eq!(fx["follow"], own);
        assert_eq!(fx["target"], own);
        assert!(hud.pointer(0, true, [10, 10], None, None));
        assert!(hud.pointer(0, false, [10, 10], None, None));
        assert_eq!(hud.huds[0].widgets[1].text, format!("click {handle}"));
        let batch = hud.take_packets(&view, &local);
        assert_eq!(batch.len(), 1);
        let (bytes, echo) = &batch[0];
        assert_eq!(
            *bytes,
            packet(1, "cast", own as i64, 0, 0, own as i32).unwrap()
        );
        assert_eq!(
            hud.command_origin(bytes, *echo),
            Some(("scope".into(), "cast".into(), handle))
        );
        assert_eq!(rt.simulation.state_hash(), before);
        traces.push((handle, hud.world[0].1.clone(), hud.hits[0].value, *echo));
        actors.push(own);
    }
    assert_ne!(actors[0], actors[1]);
    assert_eq!(traces[0], traces[1]);
}

#[test]
fn hud_identity_revalidates_objects_and_scopes_arguments_to_the_viewer() {
    let (mut rt, viewer, enemy, own) = arena(0);
    let owner = rt.simulation.session().current_house().unwrap();
    let mut local = LocalState::new();
    local.begin_view(viewer);
    rt.simulation
        .fog_mut_for_test()
        .mark_visible_for_owner(owner, 26, 10);
    let alias = identity::field(&view(&rt, viewer), &mut local, enemy as i64);
    assert_ne!(alias, 0);
    assert!(Subject::callout(&view(&rt, viewer), &mut local, enemy as i64, false).is_none());
    assert!(Subject::callout(&view(&rt, viewer), &mut local, alias, false).is_some());
    *rt.simulation.fog_mut_for_test() = FogState::new(32, 32);
    let current = view(&rt, viewer);
    assert_eq!(identity::field(&current, &mut local, enemy as i64), 0);
    let attempt = |arg, target, local: &LocalState| {
        let request = Targeting {
            hud: 0,
            route: Route {
                slot: 1,
                schema: 12,
            },
            action: Intent {
                command: "cast".into(),
                arg,
            },
            actor: own as i64,
            kind: if target == 0 { 0 } else { 2 },
        };
        identity::encode(&current, local, request, target)
    };
    for hidden in [enemy as i64, alias] {
        assert!(Subject::callout(&current, &mut local, hidden, true).is_none());
        for mut fx in [
            serde_json::json!({"follow":hidden}),
            serde_json::json!({"target":hidden}),
        ] {
            assert!(!identity::resolve_fx(&current, &local, &mut fx));
        }
    }
    assert!(attempt(alias, 0, &local).is_none());
    assert!(attempt(0, enemy as i64, &local).is_none());
    assert!(attempt(i64::MAX, 0, &local).is_none());
    assert!(attempt(viewer.house, 0, &local).is_none());
    for scalar in [i32::MIN, 0, enemy as i32, i32::MAX] {
        let (bytes, echoed) = attempt(i64::from(scalar), 0, &local).unwrap();
        assert_eq!(bytes, packet(1, "cast", own as i64, 0, 0, scalar).unwrap());
        assert_eq!(echoed, i64::from(scalar));
    }
    let own_alias = local.disclose(own as i64);
    assert!(attempt(own_alias, 0, &local).is_some());
    assert!(local.begin_view(Viewer {
        house: 0,
        spectator: true,
        sees_whole_map: true
    }));
    assert!(local.begin_view(viewer));
    assert!(attempt(own_alias, 0, &local).is_none());
    assert!(Subject::callout(&current, &mut local, own_alias, false).is_none());
    assert_ne!(local.disclose(own as i64), own_alias);
}

#[test]
fn hud_identity_switch_discards_drags_pending_orders_and_anchors() {
    use crate::app::ui_modules::UiModules;
    let mut ui = UiModules::new(Default::default());
    let (_, player, _, own) = arena(0);
    ui.begin_view(player);
    let handle = ui.local.disclose(own as i64);
    let mut hud = Gameplay::default();
    hud.selected = Subject {
        raw: own as i64,
        handle,
    };
    hud.world.push((own, "old".into(), MINT, 0, 0));
    hud.active_notes.push((0, 0, hud.selected));
    hud.pressed = 1;
    let request = Targeting {
        hud: 0,
        route: Route { slot: 1, schema: 4 },
        action: Intent {
            command: "cast".into(),
            arg: handle,
        },
        actor: own as i64,
        kind: 0,
    };
    hud.armed = Some(request.clone());
    hud.packets.push((request, 0));
    ui.gameplay = Some(hud);
    ui.begin_view(player);
    assert_eq!(ui.gameplay.as_ref().unwrap().packets.len(), 1);
    ui.begin_view(Viewer {
        house: 0,
        spectator: true,
        sees_whole_map: true,
    });
    let hud = ui.gameplay.as_ref().unwrap();
    assert!(hud.packets.is_empty() && hud.armed.is_none());
    assert!(hud.world.is_empty() && hud.active_notes.is_empty());
    assert_eq!((hud.selected.handle, hud.pressed), (0, 0));
    assert_eq!(ui.local.resolve(handle), None);
}

#[test]
fn hud_identity_only_the_project_can_publish_anchors_and_casting_is_a_flag() {
    use crate::app::presentation::story::Director;

    let mut observations = Vec::new();
    let mut serials = Vec::new();
    // The identical probe would match a visible unit only in the first match.
    let guessed = arena(0).3;
    for extra in [0, 5] {
        let (mut rt, viewer, hidden, own) = arena(extra);
        assert_eq!(guessed == own, extra == 0);
        rt.simulation
            .session_mut_for_test()
            .install_waypoints(&std::collections::HashMap::from([(
                0,
                crate::map::waypoints::Waypoint {
                    index: 0,
                    rx: 9,
                    ry: 9,
                },
            )]));
        let logic = format!(
            r#"
View.set("lead",87)
View.object("lead",{own})
View.object("lead",{own},{own})
View.object("pilot",{own},{house})
View.object("gone",{hidden})
View.object("cleared",{own})
View.object("cleared",nil)
View.set("casting.pulse",{serial},{own})
View.set("casting.pulse",25)
"#,
            house = viewer.house,
            serial = extra + 1
        );
        // Exercise direct literals, name collisions, the typed subscription
        // and both active and future keyframes of an actual camera track.
        let ui = r#"
UI.create{id="scalar",kind="world",bind="global.lead",text="{value}",w=80,h=24}
UI.create{id="global",kind="world",bind="global.@lead",text="{value}",w=80,h=24}
UI.create{id="unit",kind="world",bind="unit.@lead",text="{value}",w=80,h=24}
UI.create{id="house",kind="world",bind="house.@pilot",text="{value}",w=80,h=24}
UI.create{id="hidden",kind="world",bind="global.@gone",text="{value}",w=80,h=24}
UI.create{id="removed",kind="world",bind="global.@cleared",text="{value}",w=80,h=24}
UI.create{id="casting",kind="world",bind="unit.casting.pulse",text="{value}",w=80,h=24}
UI.create{id="ordinary",kind="world",bind="global.casting.pulse",text="{value}",w=80,h=24}
UI.onChange("global.@lead",function(value,old,ctx)
    assert(value==ctx.selection)
    local guess=GUESS
    UI.callouts({
        {id="raw",kind="marker",object=guess,text="guess"},
        {id="issued",kind="marker",object=value,text="ok"},
        {id="published",kind="marker",bind="global.@lead",text="ok"},
        {id="gone",kind="marker",bind="global.@gone",waypoint=0,text="hidden"}
    })
    FX.spawn("Ribbon",{follow=guess,target=value})
    FX.spawn("Ribbon",{follow=value,target=guess})
    FX.spawn("Ribbon",{follow=ctx.selection,target=value})
    UI.scene{mode="guide",frames=30,camera={
        {at=0,waypoint=0,follow=ctx.selection},
        {at=3,waypoint=0,follow=guess},
        {at=6,waypoint=0,follow=value}}}
end)
"#
        .replace("GUESS", &guessed.to_string());
        let mut hud = plugin_hud(&mut rt, &logic, &ui);
        let mut local = LocalState::new();
        local.begin_view(viewer);
        let mut selected = vec![own];
        let mut view = view(&rt, viewer);
        view.set_visible_selection(&mut selected);
        let mut story = Director::default();
        let before = rt.simulation.state_hash();
        hud.update(
            &view,
            &mut local,
            (0, 0, 1280, 720),
            [0; 2],
            50,
            (1280, 720),
            true,
            &mut story,
        );
        let alias = hud.selected.handle;
        assert_eq!(local.resolve(alias), Some(own as i64));
        assert_eq!(local.handles.handle(hidden), None);
        let output: Vec<_> = hud.world.iter().map(|x| x.1.clone()).collect();
        let label = alias.to_string();
        assert_eq!(
            output,
            [
                "87",
                label.as_str(),
                label.as_str(),
                label.as_str(),
                "0",
                "0",
                "1",
                "25"
            ]
            .map(str::to_owned)
        );
        let notes: Vec<_> = hud
            .notes()
            .map(|(_, note, raw, handle)| {
                assert_eq!(raw, own);
                (note.id.clone(), handle)
            })
            .collect();
        assert_eq!(
            notes,
            vec![
                ("issued".to_owned(), alias as u64),
                ("published".to_owned(), alias as u64)
            ]
        );
        let mut fx = hud.huds[0].take_fx();
        assert_eq!(fx.len(), 3);
        fx.retain_mut(|cmd| identity::resolve_fx(&view, &local, cmd));
        assert_eq!(fx.len(), 1);
        assert_eq!(fx[0]["follow"], own);
        assert_eq!(fx[0]["target"], own);
        let tick = rt.simulation.session().binary_frame();
        let keys: Vec<_> = story
            .shot()
            .unwrap()
            .spec
            .camera
            .iter()
            .map(|k| k.follow)
            .collect();
        assert_eq!(keys, [alias as u64, 0, alias as u64]);
        assert_eq!(story.subject(alias as u64, tick), Some(own));
        assert_eq!(story.subject(own, tick), None);
        assert_eq!(story.subject(alias as u64, tick + 1), None);
        let value = rt
            .simulation
            .ext_modules()
            .gameplay_view()
            .unwrap()
            .get(own as i64, "scope:casting.pulse")
            .unwrap();
        assert_eq!(
            identity::projection(
                &view,
                &mut local,
                hud.selected,
                own as i64,
                "scope:casting.pulse",
                value,
                false
            ),
            1
        );
        assert_eq!(
            identity::projection(
                &view,
                &mut local,
                hud.selected,
                own as i64,
                "scope:casting.pulse",
                value,
                true
            ),
            value
        );
        serials.push(value);
        assert_eq!(rt.simulation.state_hash(), before);
        observations.push((output, notes, keys));
    }
    assert_ne!(serials[0], serials[1]);
    assert_eq!(observations[0], observations[1]);
}

#[test]
fn hud_identity_subjects_are_rechecked_after_fog_death_and_view_change() {
    use crate::app::presentation::story::Director;
    let (mut rt, viewer, hidden, own) = arena(0);
    let owner = rt.simulation.session().current_house().unwrap();
    let mut local = LocalState::new();
    local.begin_view(viewer);
    rt.simulation
        .fog_mut_for_test()
        .mark_visible_for_owner(owner, 26, 10);
    let enemy = identity::field(&view(&rt, viewer), &mut local, hidden as i64) as u64;
    let alias = identity::field(&view(&rt, viewer), &mut local, own as i64) as u64;
    assert!(alias != 0 && enemy != 0);
    let tick = rt.simulation.session().binary_frame();
    let mut story = Director::default();
    let scene = serde_json::from_value(serde_json::json!({
    "mode":"movie","frames":40,"camera":[
        {"at":0,"waypoint":0,"follow":enemy},
        {"at":9,"waypoint":0,"follow":alias}
    ]}))
    .unwrap();
    story.accept(0, scene, tick, |_| Some((1.0, 2.0)));
    identity::camera(&view(&rt, viewer), &local, &mut story);
    assert_eq!(story.subject(enemy, tick), Some(hidden));
    *rt.simulation.fog_mut_for_test() = FogState::new(32, 32);
    identity::camera(&view(&rt, viewer), &local, &mut story);
    assert_eq!(story.subject(enemy, tick), None);
    assert_eq!(story.subject(alias, tick), Some(own));
    assert_eq!(story.shot().unwrap().spec.camera[0].follow, 0);
    local.begin_view(Viewer {
        house: 0,
        spectator: true,
        sees_whole_map: true,
    });
    local.begin_view(viewer);
    identity::camera(&view(&rt, viewer), &local, &mut story);
    assert_eq!(story.subject(alias, tick), None);

    let next = identity::field(&view(&rt, viewer), &mut local, own as i64);
    assert_ne!(next as u64, alias);
    rt.simulation
        .entity_mut_for_test(own)
        .unwrap()
        .health
        .set_for_test(0);
    let current = view(&rt, viewer);
    assert_eq!(identity::field(&current, &mut local, own as i64), 0);
    assert!(Subject::callout(&current, &mut local, next, true).is_none());
    assert!(!identity::resolve_fx(
        &current,
        &local,
        &mut serde_json::json!({"follow":next})
    ));
}

#[test]
fn hud_identity_narrow_scalar_bounds_cannot_probe_a_unit_id() {
    for extra in [0, 10] {
        let (mut rt, viewer, _, own) = arena(extra);
        let mut hud = plugin_hud(
            &mut rt,
            r#"Commands.register("ping",{max=8,cooldown=30},function() end)"#,
            r#"UI.create{id="go",kind="button",w=140,h=30,bind="selection",
                click=function(e) return UI.send("ping",e.selection) end}"#,
        );
        let mut selected = vec![own];
        let mut view = view(&rt, viewer);
        view.set_visible_selection(&mut selected);
        let mut local = LocalState::new();
        local.begin_view(viewer);
        hud.update(
            &view,
            &mut local,
            (0, 0, 1280, 720),
            [0; 2],
            50,
            (1280, 720),
            false,
            &mut crate::app::presentation::story::Director::default(),
        );
        assert_ne!(hud.selected.handle, 0);
        assert!(hud.pointer(0, true, [10, 10], None, None));
        assert!(hud.pointer(0, false, [10, 10], None, None));
        assert!(hud.take_packets(&view, &local).is_empty());
        let request = Targeting {
            hud: 0,
            route: hud.routes[&(0, "ping".to_owned())],
            action: Intent {
                command: "ping".into(),
                arg: 1,
            },
            actor: 0,
            kind: 0,
        };
        assert_eq!(
            identity::encode(&view, &local, request, 0).unwrap().0,
            packet(1, "ping", 0, 0, 0, 1).unwrap()
        );
    }
}

#[test]
fn hud_identity_auto_modifier_sources_do_not_disclose_unseen_effects() {
    use crate::sim::ext_modules::client_reads::public_hud_field;
    let data = r#"{
        "attributes":{"power":{"min":0,"initial":10,"max":100}},
        "effects":{"Boost":{"kind":"modifier","operation":"flat","value":5,
                  "attribute":"power","duration":100,"policy":"stack","maxStacks":4}}
    }"#;
    for extra in [0, 3] {
        let (mut rt, viewer, hidden, own) = arena(extra);
        let logic = format!(
            r#"
            for i=1,{extra} do assert(Effect.apply("Boost",{hidden},{hidden})) end
            assert(Effect.apply("Boost",{own},{own}))
        "#
        );
        let mut hud = plugin_with_data(
            &mut rt,
            &logic,
            r#"
            UI.create{id="power",kind="world",bind="unit.attr.power",text="{value}",w=80,h=24}
            UI.create{id="count",kind="world",bind="unit.stacks.Boost",text="{value}",w=80,h=24}
            UI.create{id="first",kind="world",bind="unit.mod.power.flat.sdk.fx.1",text="{value}",w=80,h=24}
            UI.create{id="fourth",kind="world",bind="unit.mod.power.flat.sdk.fx.4",text="{value}",w=80,h=24}
            "#,
            Some(data),
        );
        let mut selected = vec![own];
        let mut view = view(&rt, viewer);
        view.set_visible_selection(&mut selected);
        let mut local = LocalState::new();
        local.begin_view(viewer);
        hud.update(
            &view,
            &mut local,
            (0, 0, 1280, 720),
            [0; 2],
            50,
            (1280, 720),
            false,
            &mut crate::app::presentation::story::Director::default(),
        );
        let raw = rt.simulation.ext_modules().gameplay_view().unwrap();
        let key = format!("scope:mod.power.flat.sdk.fx.{}", extra + 1);
        assert_eq!(raw.get(own as i64, &key), Some(5));
        assert!(!public_hud_field(&key));
        assert!(public_hud_field("scope:mod.power.flat.morale"));
        assert!(public_hud_field("scope:attr.power"));
        assert_eq!(
            hud.world
                .iter()
                .map(|entry| entry.1.as_str())
                .collect::<Vec<_>>(),
            ["15", "1", "0", "0"]
        );
    }
}
