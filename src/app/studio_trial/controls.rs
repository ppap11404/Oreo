//! A script runs only inside the private Studio skirmish gate. The recorder
//! observes input packets and script assertions independently. Never inject
//! platform events (or talk to another window) and never call a spell directly.
use super::Recorder;
#[path = "blind_driver.rs"]
mod blind;
#[path = "dialogue.rs"]
pub(super) mod dialogue;
#[path = "../../bin/gameplay_studio/input_plan.rs"]
mod input_plan;
use anyhow::{Context, Result, ensure};
use input_plan::{Edge, Script};
use serde_json::{Value, json};
use winit::{
    event::{ElementState, MouseButton},
    keyboard::KeyCode,
};

pub(super) struct Driver {
    plan: Script,
    pub(super) tick: u32,
    size: [u32; 2],
    steps: Vec<Value>,
    observation: Value,
    pilot: blind::Pilot,
    dialogue: dialogue::Navigation,
    mailbox: Option<blind::Mailbox>,
    labels: Option<blind::LabelClock>,
}

impl Driver {
    pub(super) fn parse(probe: &Value, end: u32) -> Result<Option<Self>> {
        if probe["player"].is_null() {
            return Ok(None);
        }
        let plan: Script = serde_json::from_value(probe["player"].clone())?;
        plan.validate(end)?;
        ensure!(
            probe["plugin"].is_null() || probe["plugin"] == plan.plugin,
            "player probe plugin mismatch"
        );
        let labels = plan
            .inputs
            .first()
            .is_some_and(|e| e.turn.is_some())
            .then(blind::LabelClock::default);
        Ok(Some(Self {
            labels,
            plan,
            tick: 0,
            size: [0; 2],
            steps: vec![],
            observation: Value::Null,
            pilot: blind::Pilot::default(),
            dialogue: Default::default(),
            mailbox: None,
        }))
    }

    pub(super) fn open_player_port(&mut self, dir: &std::path::Path) -> Result<()> {
        ensure!(
            self.plan.inputs.iter().all(|e| e
                .turn
                .as_ref()
                .is_some_and(|t| t.policy == "manual" && t.choice.is_none())),
            "a live blind plan accepts unscripted turns only"
        );
        self.mailbox = Some(blind::Mailbox::new(dir));
        Ok(())
    }

    pub(super) fn due(&self) -> bool {
        self.labels
            .as_ref()
            .is_some_and(|v| v.changed_at(self.tick))
            || self
                .steps
                .last()
                .and_then(|s| s["frame"].as_u64())
                .is_some_and(|at| (1..=3).contains(&u64::from(self.tick).saturating_sub(at)))
    }
    pub(super) fn receipt(&self) -> Value {
        if let Some(input) = self.plan.inputs.first().and_then(|i| i.dialogue.as_ref()) {
            return self.dialogue.receipt(input, &self.steps, self.size);
        }
        let mut steps = self.steps.clone();
        let mut all = steps.len() == self.plan.inputs.len() && self.size == self.plan.size;
        for (entry, e) in steps.iter_mut().zip(&self.plan.inputs) {
            let sent = entry["sent"].as_array().map_or(&[][..], Vec::as_slice);
            let check_direct = matches!(e.op.as_str(), "check" | "move");
            let mut error = None;
            if entry["error"].is_null() {
                if e.enabled == Some(false) && !sent.is_empty() {
                    error = Some("disabled_widget_submitted_command");
                } else if let Some(name) = &e.command {
                    if check_direct || e.enabled == Some(false) {
                        if entry["hit"]["command"] != *name {
                            error = Some("binding_mismatch")
                        }
                    } else if sent.is_empty() {
                        error = Some("command_not_submitted")
                    } else if sent.len() != 1 {
                        error = Some("unexpected_command_count")
                    } else if sent[0]["plugin"]
                        != e.plugin.as_ref().unwrap_or(&self.plan.plugin).as_str()
                        || sent[0]["command"] != *name
                    {
                        error = Some("command_mismatch")
                    } else if e.arg.is_some_and(|arg| sent[0]["arg"] != arg) {
                        error = Some("argument_mismatch")
                    }
                }
            }
            if let Some(reason) = error {
                entry["error"] = json!(reason)
            }
            let ok = entry["error"].is_null();
            entry["passed"] = json!(ok);
            all &= ok;
        }
        let mut report =
            json!({"passed":all,"size":self.size,"steps":steps,"expected":self.plan.inputs.len()});
        if let Some(clock) = &self.labels {
            report["clock"] = clock.report();
        }
        report
    }
}

impl Recorder {
    pub(in crate::app) fn controls_active(&self) -> bool {
        self.0.as_ref().is_some_and(|r| r.player.is_some())
    }
    pub(in crate::app) fn sent(&mut self, packet: Option<(String, String, i64)>) {
        if let Some(row) = self
            .0
            .as_mut()
            .and_then(|r| r.player.as_mut())
            .and_then(|d| d.steps.last_mut())
        {
            let Some(sent) = row["sent"].as_array_mut() else {
                return;
            };
            if sent.len() < 9 {
                sent.push(match packet {
                    Some((plugin, command, arg)) => {
                        json!({"plugin":plugin,"command":command,"arg":arg})
                    }
                    None => json!({"error":"unknown_packet"}),
                });
            }
        }
    }
}

/// Events are consumed immediately by the ordinary frame/input entry point.
/// No recorder can borrow the whole client or retain a callback into it.
pub(in crate::app) enum Action {
    Cursor([i32; 2]),
    Button(MouseButton, ElementState),
    Key(KeyCode, String),
    Selection(u32),
}

impl Recorder {
    pub(in crate::app) fn input(
        &mut self,
        size: [u32; 2],
        widgets: impl FnOnce() -> Option<Value>,
    ) -> Vec<Action> {
        let Some(d) = self.0.as_mut().and_then(|run| run.player.as_mut()) else {
            return Vec::new();
        };
        if d.plan.inputs.first().is_some_and(|i| i.dialogue.is_some()) {
            return d.dialogue_input(size, widgets);
        }
        let mut widgets = Some(widgets);
        let mut cached = None;
        if let Some(clock) = &mut d.labels
            && clock.ready(d.tick)
        {
            let hud = widgets.take().and_then(|f| f());
            clock.sample(d.tick, hud.as_ref(), size);
            cached = Some(hud);
        }
        let Some(step) = d
            .plan
            .inputs
            .get(d.steps.len())
            .filter(|e| e.frame <= d.tick)
        else {
            return Vec::new();
        };
        let widgets = || cached.unwrap_or_else(|| widgets.and_then(|f| f()));
        let mut row = json!({"frame":step.frame,"observed":d.tick,"op":step.op,"widget":step.widget,
            "expectedCommand":step.command,"sent":[]});
        let mut events = Vec::new();
        if size != d.plan.size {
            row["error"] = json!("resolution_mismatch");
        } else if d.tick != step.frame {
            row["error"] = json!("missed_input_frame");
        } else {
            let input = if let Some(turn) = &step.turn {
                blind::decide(
                    &mut d.pilot,
                    turn,
                    widgets(),
                    &d.observation,
                    size,
                    &mut row,
                    d.mailbox.as_mut(),
                )
            } else {
                let plugin = step.plugin.as_ref().unwrap_or(&d.plan.plugin);
                row["plugin"] = json!(plugin);
                edge(step, plugin, size, &mut row, widgets)
            };
            match input {
                Ok(v) => events = v,
                Err(e) => row["error"] = json!(e.to_string()),
            }
        }
        d.size = size;
        d.steps.push(row);
        events
    }

    pub(in crate::app) fn selection(&mut self, count: usize, min: u32) {
        if let Some(row) = self
            .0
            .as_mut()
            .and_then(|r| r.player.as_mut())
            .and_then(|d| d.steps.last_mut())
        {
            row["selected"] = json!(count);
            if count < min as usize {
                row["error"] = json!("selection_too_small");
            }
        }
    }
}

fn rect(hit: &Value) -> Result<[i32; 4]> {
    Ok(serde_json::from_value(hit["rect"].clone())?)
}
fn center(hit: &Value) -> Result<[i32; 2]> {
    let [x, y, w, h] = rect(hit)?;
    Ok([x + w / 2, y + h / 2])
}
fn inside(hit: &Value, [px, py]: [i32; 2]) -> bool {
    rect(hit).is_ok_and(|[x, y, w, h]| px >= x && py >= y && px < x + w && py < y + h)
}

fn on_screen(hit: &Value, size: [u32; 2]) -> Result<bool> {
    let [x, y, w, h] = rect(hit)?;
    Ok(w > 0
        && h > 0
        && x >= 0
        && y >= 0
        && x.saturating_add(w) <= size[0] as i32
        && y.saturating_add(h) <= size[1] as i32)
}

// Both the blind pilot and scripted checks read the font-fitted paint result.
// The source text may include a suffix which never appeared on screen.
fn visible_caption(hit: &Value) -> Option<&str> {
    if hit["obscured"] != false {
        return None;
    }
    hit["caption"].as_str().filter(|s| !s.trim().is_empty())
}

fn resolve(
    e: &Edge,
    plugin: &str,
    hud: &Value,
    size: [u32; 2],
    row: &mut Value,
) -> Result<(Option<[i32; 2]>, Option<[i32; 2]>)> {
    let Some(widget) = &e.widget else {
        return Ok((e.point, e.to));
    };
    ensure!(hud["truncated"] == false, "unavailable_hit_test");
    let hits = hud["hits"].as_array().context("missing_hud")?;
    let lookup = |item: Option<i32>| -> Result<Option<&Value>> {
        let mut it = hits.iter().filter(|h| {
            h["plugin"] == plugin && h["id"] == *widget && item.is_none_or(|i| h["item"] == i)
        });
        let first = it.next();
        ensure!(it.next().is_none(), "ambiguous_widget_specify_item");
        Ok(first)
    };
    let Some(hit) = lookup(e.item)? else {
        ensure!(e.visible == Some(false), "widget_not_visible");
        return Ok((None, None));
    };
    let interactive = hit["interactive"] == true;
    // Textless decorations have no glyphs to test. The source distinguishes
    // them from transparent text, for which the projected caption is null.
    let passive_text = !interactive && hit["world"] != true && hit["text"].is_string();
    let in_view = on_screen(hit, size)?;
    let caption = visible_caption(hit);
    if e.visible == Some(false) {
        ensure!(
            passive_text && (!in_view || caption.is_none()),
            "unexpected_visible_widget"
        );
        return Ok((None, None));
    }
    row["hit"] = hit.clone();
    ensure!(in_view, "widget_clipped");
    let point = e.point.unwrap_or(center(hit)?);
    ensure!(inside(hit, point), "point_outside_widget");
    ensure!(hit["world"] != true, "world_label_not_screen_widget");
    if interactive {
        let top = hits
            .iter()
            .rev()
            .find(|h| h["interactive"] == true && inside(h, point))
            .context("no_target")?;
        if !std::ptr::eq(hit, top) {
            row["blocker"] = json!({"plugin":top["plugin"],"id":top["id"],"rect":top["rect"]});
            anyhow::bail!("widget_occluded")
        }
    } else {
        ensure!(
            matches!(e.op.as_str(), "check" | "move"),
            "widget_not_interactive"
        );
    }
    if passive_text || e.text.is_some() {
        ensure!(hit["obscured"] != true, "widget_occluded");
    }
    if let Some(text) = &e.text {
        ensure!(caption == Some(text.as_str()), "caption_mismatch")
    } else if passive_text {
        ensure!(caption.is_some(), "widget_not_visible");
    }
    let want_enabled = e
        .enabled
        .or_else(|| matches!(e.op.as_str(), "click" | "key" | "drag").then_some(true));
    if let Some(enabled) = want_enabled {
        ensure!(hit["enabled"] == enabled, "widget_enabled_mismatch")
    }
    if let Some(key) = &e.key {
        ensure!(
            hit["key"]
                .as_str()
                .is_some_and(|k| k.eq_ignore_ascii_case(key)),
            "hotkey_binding_mismatch"
        );
        ensure!(hit["keyOwner"] == true, "hotkey_shadowed");
    }
    let to = if let Some(item) = e.to_item {
        let dest = lookup(Some(item))?.context("missing_drop_target")?;
        let p = center(dest)?;
        ensure!(
            hits.iter()
                .rev()
                .find(|h| h["interactive"] == true && inside(h, p))
                .is_some_and(|h| std::ptr::eq(h, dest)),
            "drop_target_occluded"
        );
        Some(p)
    } else {
        e.to
    };
    Ok((Some(point), to))
}

fn edge(
    e: &Edge,
    plugin: &str,
    size: [u32; 2],
    row: &mut Value,
    widgets: impl FnOnce() -> Option<Value>,
) -> Result<Vec<Action>> {
    let hud = if e.widget.is_some() {
        widgets().context("missing_hud")?
    } else {
        Value::Null
    };
    let (point, to) = resolve(e, plugin, &hud, size, row)?;
    row["point"] = json!(point);
    let mut events = Vec::new();
    if let Some(key) = &e.key {
        events.push(Action::Key(key_code(key.as_bytes()[0])?, key.clone()));
        row["key"] = json!(key);
    } else if e.op != "check" {
        let start = point.context("no_input_point")?;
        let button = if e.button.as_deref() == Some("right") {
            MouseButton::Right
        } else {
            MouseButton::Left
        };
        events.push(Action::Cursor(start));
        if e.op != "move" {
            events.push(Action::Button(button, ElementState::Pressed));
            if let Some(end) = to {
                for i in 1..=8 {
                    events.push(Action::Cursor([
                        start[0] + (end[0] - start[0]) * i / 8,
                        start[1] + (end[1] - start[1]) * i / 8,
                    ]));
                }
                row["to"] = json!(end);
            }
            events.push(Action::Button(button, ElementState::Released));
        }
    }
    if let Some(min) = e.min_selected {
        events.push(Action::Selection(min));
    }
    Ok(events)
}

fn key_code(byte: u8) -> Result<KeyCode> {
    use KeyCode::*;
    const LETTERS: [KeyCode; 26] = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    ];
    const DIGITS: [KeyCode; 10] = [
        Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    ];
    Ok(match byte.to_ascii_uppercase() {
        b @ b'A'..=b'Z' => LETTERS[usize::from(b - b'A')],
        b @ b'0'..=b'9' => DIGITS[usize::from(b - b'0')],
        _ => anyhow::bail!("invalid_key"),
    })
}

#[cfg(all(test, tests_app))]
mod tests {
    use super::*;

    fn check(hit: &Value, visible: bool, text: Option<&str>) -> Result<()> {
        let step: Edge = serde_json::from_value(json!({
            "op":"check","frame":20,"widget":"hint","visible":visible,"text":text
        }))?;
        let hud = json!({"truncated":false,"hits":[hit]});
        let mut row = json!({});
        let (point, _) = resolve(&step, "game", &hud, [800, 600], &mut row)?;
        assert_eq!(point.is_some(), visible);
        Ok(())
    }

    fn hint() -> Value {
        json!({"plugin":"game","id":"hint","rect":[10,12,100,24],"interactive":false,
            "text":"Move to the bridge","caption":"Move to...","obscured":false})
    }

    #[test]
    fn scripted_checks_only_match_visible_painted_captions() {
        let mut hit = hint();
        for interactive in [false, true] {
            hit["interactive"] = json!(interactive);
            check(&hit, true, Some("Move to...")).unwrap();
            assert_eq!(
                check(&hit, true, Some("Move to the bridge"))
                    .unwrap_err()
                    .to_string(),
                "caption_mismatch"
            );
            hit["obscured"] = json!(true);
            assert_eq!(
                check(&hit, true, Some("Move to..."))
                    .unwrap_err()
                    .to_string(),
                "widget_occluded"
            );
            hit["obscured"] = json!(false);
        }
    }

    #[test]
    fn scripted_passive_hint_visibility_tracks_readability_without_text_assertions() {
        let mut hit = hint();
        check(&hit, true, None).unwrap();
        assert_eq!(
            check(&hit, false, None).unwrap_err().to_string(),
            "unexpected_visible_widget"
        );
        for (field, value, reason) in [
            ("obscured", json!(true), "widget_occluded"),
            ("caption", Value::Null, "widget_not_visible"),
            ("caption", json!("   "), "widget_not_visible"),
            ("rect", json!([795, 12, 100, 24]), "widget_clipped"),
        ] {
            hit = hint();
            hit[field] = value;
            assert_eq!(check(&hit, true, None).unwrap_err().to_string(), reason);
            check(&hit, false, None).unwrap();
        }
    }

    #[test]
    fn scripted_textless_decorations_and_pointer_targets_keep_geometry_checks() {
        let mut hit = hint();
        hit["text"] = Value::Null;
        hit["caption"] = Value::Null;
        check(&hit, true, None).unwrap();
        hit["interactive"] = json!(true);
        check(&hit, true, None).unwrap();
        assert!(check(&hit, false, None).is_err());
    }
}
