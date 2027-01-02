use super::*;

#[test]
fn gameplay_sdk_hud_counts_down_without_republishing_values() {
    assert_eq!(
        expand_text(
            "{value} {remaining}/{max} {unit} {frame}",
            252,
            135,
            12,
            225
        ),
        "252 27/135 12 225"
    );
    assert_eq!(expand_text("{remaining}", i64::MIN, 0, 0, u32::MAX), "0");
    assert_eq!(
        expand_text("{remaining} {unknown}", 2, 0, 0, 4),
        "0 {unknown}"
    );
}

#[test]
fn gameplay_studio_input_reserves_only_explicit_visible_keys_and_ignores_repeats() {
    let mut hud = grid(true, false);
    hud.huds[0].widgets[1].hotkey = "Z".to_owned();
    assert!(!hud.claimed_shortcut("z", false));
    hud.huds[0].widgets[1].capture_hotkey = true;
    assert!(!hud.claimed_shortcut("x", false));
    assert!(hud.claimed_shortcut("z", true));
    assert_eq!(hud.huds[0].widgets[1].text, "open");
    for h in &mut hud.hits {
        if h.node == 1 {
            h.disabled = true
        }
    }
    assert!(hud.claimed_shortcut("z", false));
    assert_eq!(hud.huds[0].widgets[1].text, "open");
    for h in &mut hud.hits {
        if h.node == 1 {
            h.disabled = false
        }
    }
    assert!(hud.claimed_shortcut("Z", false));
    assert_eq!(hud.huds[0].widgets[1].text, "close");
    hud.hits.clear();
    assert!(!hud.claimed_shortcut("Z", false));
}

fn grid(with_callback: bool, sync: bool) -> Gameplay {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Plugins/Belt");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("plugin.toml"),
        r#"
[plugin]
id="belt"
api="1.0"
version="1.0.0"
[runtime]
presentation="hud.lua"
layout="ui.json"
"#,
    )
    .unwrap();
    let drop_command = if sync { "move" } else { "" };
    std::fs::write(
        folder.join("ui.json"),
        serde_json::to_vec(&serde_json::json!([
            {"id":"belt","kind":"grid","w":120,"h":40,"columns":2,"rows":1,
             "drag":true,"drop":drop_command,"items":["A","B","C","D"]},
            {"id":"help","kind":"button","w":120,"h":40,"text":"open"}
        ]))
        .unwrap(),
    )
    .unwrap();
    let src = if with_callback {
        "UI.on('help',function() UI.set('help','text','close') end)"
    } else {
        "return {}"
    };
    std::fs::write(folder.join("hud.lua"), src).unwrap();
    let mut g = Gameplay::read(root.path()).unwrap();
    for item in 1..=2 {
        g.hits.push(Hit {
            rect: [(item - 1) * 60, 0, 60, 40],
            hud: 0,
            node: 0,
            item,
            value: 0,
            disabled: false,
        });
    }
    g.hits.push(Hit {
        rect: [0, 50, 120, 40],
        hud: 0,
        node: 1,
        item: 0,
        value: 0,
        disabled: false,
    });
    g.routes
        .insert((0, "move".into()), Route { slot: 1, schema: 0 });
    g
}

#[test]
fn gameplay_sdk_drag_preserves_local_state_across_callbacks_and_rejects_stale_items() {
    for callbacks in [true, false] {
        let mut g = grid(callbacks, false);
        assert!(g.pointer(0, true, [6, 12], None, None));
        assert!(g.pointer(0, false, [68, 15], None, None));
        assert_eq!(g.huds[0].widgets[0].items, ["B", "A", "C", "D"]);
        assert!(g.pointer(0, true, [6, 60], None, None));
        assert!(g.pointer(0, false, [6, 60], None, None));
        assert_eq!(g.huds[0].widgets[0].items, ["B", "A", "C", "D"]);
        if callbacks {
            assert_eq!(g.huds[0].widgets[1].text, "close");
        }
        assert!(g.huds[0].swap_items(0, 5, 1).is_err());
        assert!(g.huds[0].swap_items(0, 1, 0).is_err());
        assert!(super::identity_tests::packet_bytes(&mut g).is_empty());
        g.cursor = [12, 10];
        assert!(g.wheel(-1.));
        assert!(g.wheel(-1.));
        assert_eq!(g.offsets[&(0, 0)], 1);
        assert!(g.wheel(1.));
        assert_eq!(g.offsets[&(0, 0)], 0);
    }
}

#[test]
fn gameplay_sdk_hud_uses_live_plugin_slot_and_rejects_stale_targets() {
    let mut g = grid(true, true);
    // Only belt remains in the local UI. Both live plugins implement move.
    let fields = [
        ("belt.extra:cmd.move", 1 << 8),
        ("belt:cmd.move", 2 << 8),
        ("belt:cmd.missing", 1),
        ("belt:cmd.malformed", 0x107),
    ];
    g.routes = routes(&g.huds[0].id, fields.into_iter())
        .map(|(name, route)| ((0, name.to_owned()), route))
        .collect();
    assert_eq!(g.routes.len(), 1);
    assert!(g.pointer(0, true, [63, 20], None, None));
    assert!(g.pointer(0, false, [15, 20], None, None));
    assert_eq!(
        super::identity_tests::packet_bytes(&mut g),
        [packet(2, "move", 0, 0, 0, (2 << 16) | 1).unwrap()]
    );
    let stale = Targeting {
        hud: 0,
        route: Route { slot: 1, schema: 1 },
        action: Intent {
            command: "move".into(),
            arg: 0,
        },
        actor: 0,
        kind: 1,
    };
    g.queue(&stale, 42);
    assert!(super::identity_tests::packet_bytes(&mut g).is_empty());
    g.routes.clear();
    assert!(g.pointer(0, true, [63, 20], None, None));
    assert!(g.pointer(0, false, [15, 20], None, None));
    assert!(super::identity_tests::packet_bytes(&mut g).is_empty());
}

#[test]
fn gameplay_sdk_synchronized_drop_sends_once_without_predicting_the_order() {
    let mut g = grid(true, true);
    assert!(g.pointer(0, true, [63, 20], None, None));
    assert!(g.pointer(0, false, [15, 20], None, None));
    assert!(!g.pointer(0, false, [15, 20], None, None));
    assert_eq!(
        super::identity_tests::packet_bytes(&mut g),
        [packet(1, "move", 0, 0, 0, (2 << 16) | 1).unwrap()]
    );
    assert_eq!(g.huds[0].widgets[0].items, ["A", "B", "C", "D"]);
}

#[test]
fn gameplay_studio_keeps_paint_and_key_ownership_separate() {
    let mut hud = grid(true, false);
    hud.observe_controls(true);
    for w in &mut hud.huds[0].widgets {
        w.hotkey = "Z".to_owned();
    }
    hud.huds[0].widgets[1].capture_hotkey = true;
    hud.hits[2].disabled = true;
    assert_eq!(hud.key_target("z", false), Some(0));
    assert_eq!(hud.key_target("z", true), Some(2));
    for i in [0usize, 1] {
        let rect = hud.hits[i * 2].rect;
        hud.shapes
            .push(Shape::Text(inset(rect, 3), format!("bound{i}"), INK, true));
        hud.paint.as_mut().unwrap().push(observed::Paint {
            hud: 0,
            node: i,
            rect,
            disabled: false,
            hits: i * 2..i * 2 + 1,
            shapes: i..i + 1,
            world: None,
        });
    }
    let rect = hud.hits[2].rect;
    hud.shapes
        .push(Shape::Text(inset(rect, 3), "passive".into(), INK, true));
    hud.paint.as_mut().unwrap().push(observed::Paint {
        hud: 0,
        node: 1,
        rect,
        disabled: false,
        hits: 3..3,
        shapes: 2..3,
        world: None,
    });
    let rows = &hud.trial_widgets()["hits"];
    assert_eq!(rows[0]["keyOwner"], false);
    assert_eq!(rows[1]["keyOwner"], true);
    assert_eq!(rows[1]["enabled"], false);
    assert_eq!(rows[1]["text"], "bound1");
    assert_eq!(rows[2]["text"], "passive");
    assert_eq!(rows[2]["interactive"], false);
    hud.huds[0].widgets[0].capture_hotkey = true;
    assert_eq!(hud.trial_widgets()["hits"][1]["keyOwner"], false);
    hud.observe_controls(false);
    assert!(hud.paint.is_none());
}

#[test]
fn gameplay_studio_observes_clipped_label_under_a_pass_through_panel() {
    let mut hud = grid(true, false);
    hud.observe_controls(true);
    hud.huds[0].widgets[0].kind = Kind::Label;
    hud.huds[0].widgets[1].kind = Kind::Panel;
    hud.huds[0].widgets[1].pass_through = true;
    let font = crate::render::bit_font::tests::make_test_font(&[], 4);
    let rect = [10, 10, font.text_width("AB...") as i32, 24];
    hud.shapes
        .push(Shape::Text(rect, "ABCDEFGHIJ".into(), INK, false));
    hud.paint.as_mut().unwrap().push(observed::Paint {
        hud: 0,
        node: 0,
        rect,
        disabled: false,
        hits: 0..0,
        shapes: 0..1,
        world: None,
    });
    let observed = hud.observed_widgets(Some(&font));
    let hint = &observed["hits"][0];
    assert_eq!(hint["text"], "ABCDEFGHIJ");
    assert_eq!(hint["caption"], "AB...");
    assert_eq!(hint["obscured"], false);
    let cover = [rect[0] + 1, rect[1], 10, rect[3]];
    hud.shapes.push(Shape::Fill(cover, BASE));
    hud.paint.as_mut().unwrap().push(observed::Paint {
        hud: 0,
        node: 1,
        rect: cover,
        disabled: false,
        hits: 0..0,
        shapes: 1..2,
        world: None,
    });
    let covered = hud.observed_widgets(Some(&font));
    assert_eq!(covered["hits"][0]["obscured"], true);
    assert_eq!(covered["hits"][0]["cover"], "help");
    assert_eq!(covered["hits"][1]["interactive"], false);
    hud.shapes[1] = Shape::Fill(cover, [0; 4]);
    assert_eq!(
        hud.observed_widgets(Some(&font))["hits"][0]["obscured"],
        false
    );
}

#[test]
fn gameplay_studio_locates_each_duplicate_grid_caption_independently() {
    let mut hud = grid(true, false);
    hud.observe_controls(true);
    hud.huds[0].widgets[1].kind = Kind::Panel;
    hud.huds[0].widgets[1].pass_through = true;
    let font = crate::render::bit_font::tests::make_test_font(&[], 4);
    for h in &hud.hits[..2] {
        hud.shapes
            .push(Shape::Text(inset(h.rect, 3), "AA".into(), INK, true));
    }
    hud.paint.as_mut().unwrap().push(observed::Paint {
        hud: 0,
        node: 0,
        rect: [0, 0, 120, 40],
        disabled: false,
        hits: 0..2,
        shapes: 0..2,
        world: None,
    });
    let right = hud.hits[1].rect;
    hud.shapes.push(Shape::Fill(right, BASE));
    hud.paint.as_mut().unwrap().push(observed::Paint {
        hud: 0,
        node: 1,
        rect: right,
        disabled: false,
        hits: 2..2,
        shapes: 2..3,
        world: None,
    });
    for covered in [1, 0] {
        hud.shapes[2] = Shape::Fill(hud.hits[covered].rect, BASE);
        let scene = hud.observed_widgets(Some(&font));
        let hits = &scene["hits"];
        assert_eq!(hits[covered]["caption"], "AA");
        assert_eq!(hits[covered]["cover"], "help");
        assert_eq!(hits[covered]["obscured"], true);
        assert_eq!(hits[1 - covered]["caption"], "AA");
        assert_eq!(hits[1 - covered]["obscured"], false);
    }
}
