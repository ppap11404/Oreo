//! HUD operations admitted by the offline workshop controller.
use super::{developer, packet};
use crate::app::match_runtime::sim_host::SimHost;
use crate::app::presentation::story::Director;
use crate::app::ui_modules::UiModules;
use crate::assets::asset_manager::AssetManager;
use serde_json::{Value, json};
use std::collections::BTreeMap;

impl UiModules {
    pub(crate) fn rehearsal_reload(
        &mut self,
        host: &mut SimHost,
        assets: Option<&AssetManager>,
        logic: bool,
    ) -> Result<(&'static str, bool), String> {
        let hud = self.gameplay.as_mut().ok_or("没有可重载的界面")?;
        developer::reload(hud, host, assets, logic)
    }

    pub(crate) fn rehearsal_send(&mut self, slot: u8, name: &str, arg: i32) -> Result<(), String> {
        packet(slot, name, 0, 0, 0, arg).ok_or("排练命令编码失败")?;
        let hud = self.gameplay.as_mut().ok_or("本关没有工坊界面")?;
        if hud.packets.len() >= 8 {
            return Err("指令队列已满".into());
        }
        hud.packets.push((
            super::Targeting {
                hud: 0,
                route: super::Route { slot, schema: 0 },
                action: super::Intent {
                    command: name.to_owned(),
                    arg: i64::from(arg),
                },
                actor: 0,
                kind: 0,
            },
            0,
        ));
        hud.dirty = true;
        Ok(())
    }

    pub(crate) fn rehearsal_snapshot(ui: Option<&Self>, director: &Director) -> Value {
        let mut content = BTreeMap::new();
        let mut rev = 0;
        let mut layers = Vec::new();
        let mut labels = Vec::new();
        let mut feedback = None;
        if let Some(h) = ui.and_then(|ui| ui.gameplay.as_ref()) {
            rev = h.revision;
            feedback = h.feedback.as_ref().map(|(s, _)| s.as_str());
            for panel in &h.huds {
                for w in &panel.widgets {
                    if !w.hidden && !w.text.is_empty() && content.len() < 64 {
                        content.insert(
                            format!("{}:{}", panel.id, w.id),
                            w.text.chars().take(160).collect::<String>(),
                        );
                    }
                }
                for layer in &panel.ground {
                    layers.push((&layer.id, &layer.color, layer.radius))
                }
                for label in &panel.callouts {
                    labels.push((&label.id, &label.text))
                }
            }
        }
        let shot = director.shot().map(|s| {
            json!({"mode":format!("{:?}",s.spec.mode),"elapsed":s.elapsed,"frames":s.spec.frames,
                "camera":s.spec.camera.len(),"weather":s.spec.weather.len(),"filter":s.spec.filter})
        });
        json!({
            "revision": rev, "text": content, "feedback": feedback,
            "shot": shot, "layers": layers, "labels": labels
        })
    }
}
