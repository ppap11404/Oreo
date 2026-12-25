use super::*;
use std::path::PathBuf;

fn plugin(root: &Path, folder: &str, id: &str, extra: &str) -> PathBuf {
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
