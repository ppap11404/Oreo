use super::*;
use slint::platform::{
    Platform, PointerEventButton, WindowAdapter, WindowEvent,
    software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
};
use slint::{LogicalPosition, Model, PhysicalSize};

#[path = "../../src/bin/gameplay_studio/project.rs"]
mod project;

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

#[test]
fn desktop_editor() -> Result<()> {
    let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(adapter.clone()))).unwrap();
    let base = tempfile::tempdir()?;
    let root = base.path().join("Mods/MyMode");
    project::create_project(&root)?;
    let programs = root.join("Scenarios");
    std::fs::create_dir(&programs)?;
    std::fs::write(
        programs.join("case.json"),
        serde_json::to_vec(&project::Workspace::trial_format()["example"])?,
    )?;
    for (file, title) in [
        ("arc", "连锁电弧与资源扣费"),
        ("channel", "持续修复与自然结束"),
        ("controller", "自动索敌与释放条件"),
        ("interrupt", "干扰中断与恢复"),
    ] {
        let mut t = project::Workspace::trial_format()["example"].clone();
        t["title"] = json!(title);
        std::fs::write(
            programs.join(format!("{file}.json")),
            serde_json::to_vec(&t)?,
        )?;
    }
    let game = base.path().join("game.stub");
    // The list test only opens the modal. A dummy file can never start a match.
    std::fs::write(&game, b"studio fixture")?;
    let mut ws = project::Workspace::open(&root, Some(&game), false)?;
    let list = ws.dispatch("/api/scenarios", b"{}")?;
    assert_eq!(list[0]["name"], "arc.json");
    assert_eq!(list[0]["title"], "连锁电弧与资源扣费");
    assert_eq!(list[1]["title"], "case.json");
    assert!(list[0]["detail"].as_str().unwrap().contains("30 帧"));
    let (w, _poll) =
        create(move |op, v| ws.dispatch(&format!("/api/{op}"), &serde_json::to_vec(&v)?))?;
    adapter.set_size(PhysicalSize::new(1410, 874));
    w.show()?;
    let snap = |name: &str| -> Result<()> {
        slint::platform::update_timers_and_animations();
        let image = w.window().take_snapshot()?;
        if let Some(dir) = std::env::var_os("OREO_STUDIO_TEST_OUTPUT") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!(
                    "{name}-{}-{}.rgba",
                    image.width(),
                    image.height()
                )),
                image.as_bytes(),
            )
            .map_err(|err| anyhow::anyhow!("snapshot {name} into {dir:?}: {err}"))?;
        }
        Ok(())
    };
    let mouse = |x: f32, y: f32, click: bool| {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        w.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        if click {
            w.window()
                .dispatch_event(WindowEvent::PointerPressed { position, button });
            w.window()
                .dispatch_event(WindowEvent::PointerReleased { position, button });
        }
    };
    let act = |op: &str, arg: &str| w.invoke_action(op.into(), arg.into());
    snap("tree")?;
    assert_eq!(w.get_tiles().row_count(), 5);
    mouse(130., 303., false);
    slint::platform::update_timers_and_animations();
    assert!(!w.get_show_tip());
    std::thread::sleep(Duration::from_millis(490));
    snap("hover")?;
    assert!(w.get_show_tip(), "Hover should reveal contextual help");
    mouse(450., 160., false);
    slint::platform::update_timers_and_animations();
    assert!(!w.get_show_tip());
    mouse(36., 171., true);
    snap("timeline")?;
    assert_eq!(w.get_tab(), 1);
    act("item", "anim");
    assert!(w.get_dirty());
    act("undo", "");
    assert!(!w.get_dirty());
    for (i, key) in ["tree", "timeline", "hud", "rules", "code", "maps"]
        .iter()
        .enumerate()
        .skip(2)
    {
        act("tab", &i.to_string());
        snap(key)?;
    }
    act("scenarios", "");
    assert_eq!(
        w.get_dialog_title(),
        "选择自动测试场景",
        "{}",
        w.get_prompt()
    );
    assert_eq!(w.get_options().row_count(), 6);
    assert_eq!(w.get_options().row_data(0).unwrap().key, "*");
    snap("scenarios")?;
    act("search", "干扰");
    assert_eq!(w.get_options().row_count(), 1);
    assert_eq!(w.get_options().row_data(0).unwrap().key, "interrupt.json");
    act("cancel", "");
    adapter.set_size(PhysicalSize::new(1100, 690));
    snap("maps_small")?;
    adapter.set_size(PhysicalSize::new(1410, 874));
    act("tab", "2");
    act("resolution", "");
    act("pick", "1280 720 168 32");
    assert!(w.get_preview());
    assert_eq!((w.get_span_x(), w.get_span_y()), (1112., 688.));
    assert!(!w.get_dirty());
    act("tab", "0");
    act("newdoc", "");
    act("confirm", "alt");
    assert_eq!(w.get_doc().split_whitespace().next(), Some("alt"));
    act("undo", "");
    assert!(!w.get_dirty());
    act("item", "wait");
    assert_eq!(w.get_tiles().row_count(), 6);
    w.invoke_set_field("id".into(), "new_wait".into());
    act("commit", "");
    act("check", "");
    assert_eq!(w.get_dialog_title(), "校验通过", "{}", w.get_prompt());
    act("cancel", "");
    act("copy", "");
    assert_eq!(w.get_tiles().row_count(), 7);
    act("undo", "");
    assert_eq!(w.get_tiles().row_count(), 6);
    act("save", "");
    assert!(!w.get_dirty());
    act("export", "");
    assert_eq!(w.get_dialog_title(), "已导出玩法包");
    act("cancel", "");
    act("plugins", "");
    snap("dialog")?;
    act("cancel", "");
    adapter.set_size(PhysicalSize::new(1100, 690));
    snap("small")?;
    w.hide()?;
    Ok(())
}

#[test]
fn gameplay_studio_trial_detail_names_the_first_failed_operation() {
    let mut r = json!({"preview":{"report":{"reason":""}},
        "actions":[{"passed":false,"action":{"frame":10,"op":"cast","actor":"pilot","name":"Foo"},"actual":false,"reason":"charges"}],
        "assertions":[{"passed":false,"assertion":{"frame":12,"metric":"component","actor":"pilot","name":"Core","field":"used","op":"eq","value":1},"actual":0}]});
    assert!(trial_detail(&r).contains("charges"));
    r["actions"][0]["passed"] = json!(true);
    assert!(trial_detail(&r).contains("pilot.component.Core.used"));
    r["assertions"][0]["passed"] = json!(true);
    r["captures"] = json!([{"frame":77,"captured":false}]);
    assert!(trial_detail(&r).contains("77"));
}
