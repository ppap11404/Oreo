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
    let mut ws = project::Workspace::open(&root, None, false)?;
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
            )?;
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
