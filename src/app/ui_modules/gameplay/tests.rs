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
        assert!(g.take_packets().is_empty());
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
        g.take_packets(),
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
    assert!(g.take_packets().is_empty());
    g.routes.clear();
    assert!(g.pointer(0, true, [63, 20], None, None));
    assert!(g.pointer(0, false, [15, 20], None, None));
    assert!(g.take_packets().is_empty());
}

#[test]
fn gameplay_sdk_synchronized_drop_sends_once_without_predicting_the_order() {
    let mut g = grid(true, true);
    assert!(g.pointer(0, true, [63, 20], None, None));
    assert!(g.pointer(0, false, [15, 20], None, None));
    assert!(!g.pointer(0, false, [15, 20], None, None));
    assert_eq!(
        g.take_packets(),
        [packet(1, "move", 0, 0, 0, (2 << 16) | 1).unwrap()]
    );
    assert_eq!(g.huds[0].widgets[0].items, ["A", "B", "C", "D"]);
}
