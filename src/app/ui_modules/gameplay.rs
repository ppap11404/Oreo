//! Local gameplay widgets. All mutations travel through LocalState::send_message.
//! The HUD keeps no simulation borrow, even across a lent simulation tick.
pub(crate) mod developer;
mod identity;
#[cfg(all(test, tests_app))]
mod identity_tests;
mod observed;
pub(crate) mod rehearsal;
#[cfg(all(test, tests_app))]
mod tests;
use identity::Subject;
use super::{ClientView, LocalState};
use crate::app::presentation::layout_parts::HudShape as Shape;
use crate::sim::gameplay_sdk::{
    Project,
    presentation::{Hud, Intent, Kind, Widget, packet},
};
use std::{collections::BTreeMap, path::PathBuf};
use vera20k_wasm_ext::GameplayView;

type Rect = [i32; 4];
type Color = [u8; 4];
const INK: Color = [233, 240, 234, 255];
const DIM: Color = [152, 172, 177, 255];
const BASE: Color = [11, 22, 30, 242];
const RIM: Color = [52, 75, 84, 255];
const MINT: Color = [95, 228, 190, 255];
const AMBER: Color = [255, 191, 95, 255];

pub(super) fn color(s: &str, default: Color) -> Color {
    let Some(hex) = s.strip_prefix('#') else {
        return default;
    };
    let Ok(n) = u32::from_str_radix(hex, 16) else {
        return default;
    };
    if hex.len() == 8 {
        n.to_be_bytes()
    } else {
        [(n >> 16) as u8, (n >> 8) as u8, n as u8, 255]
    }
}
fn inside([x, y, w, h]: Rect, [px, py]: [i32; 2]) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}
fn inset([x, y, w, h]: Rect, by: i32) -> Rect {
    [x + by, y + by, (w - 2 * by).max(1), (h - 2 * by).max(1)]
}
fn locate(w: &Widget, [x, y, width, height]: Rect) -> Rect {
    let scale = (width * 1000 / 1096)
        .min(height * 1000 / 720)
        .clamp(780, 1500);
    let s = |v: i32| v * scale / 1000;
    let (ww, hh) = (s(w.w).max(1), s(w.h).max(1));
    let left = match w.anchor.as_str() {
        "top-right" | "bottom-right" => width - ww - s(w.x),
        "center" | "top" | "bottom" => (width - ww) / 2 + s(w.x),
        _ => s(w.x),
    };
    let top = match w.anchor.as_str() {
        "bottom" | "bottom-left" | "bottom-right" => height - hh - s(w.y),
        "center" => (height - hh) / 2 + s(w.y),
        _ => s(w.y),
    };
    [x + left, y + top, ww, hh]
}

#[derive(Clone, Debug)]
struct Hit {
    rect: Rect,
    hud: usize,
    node: usize,
    item: i32,
    value: i64,
    disabled: bool,
}
// A plugin's local HUD index need not equal its synchronized VM slot.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Route {
    slot: u8,
    schema: u8,
}
fn routes<'a>(
    id: &str,
    fields: impl Iterator<Item = (&'a str, i64)>,
) -> impl Iterator<Item = (&'a str, Route)> {
    fields.filter_map(move |(key, value)| {
        let name = key.strip_prefix(id)?.strip_prefix(":cmd.")?;
        let [schema, slot] = u16::try_from(value).ok()?.to_le_bytes();
        (slot != 0 && matches!(schema, 0..=2 | 4..=6)).then_some((name, Route { slot, schema }))
    })
}
#[derive(Clone)]
struct Targeting {
    hud: usize,
    route: Route,
    action: Intent,
    actor: i64,
    kind: u8,
}
#[derive(Default)]
pub(super) struct Gameplay {
    pub root: PathBuf,
    dev: developer::Inspector,
    huds: Vec<Hud>,
    speaking: Option<usize>,
    pub shapes: Vec<Shape>,
    pub world: Vec<(u64, String, Color, i32, i32)>,
    // Keep the world anchor and the public identity together for callouts.
    active_notes: Vec<(usize, usize, Subject)>,
    active_guides: Vec<(usize, usize)>,
    pub(super) ground_probe: Vec<serde_json::Value>,
    pub(super) note_probe: Vec<serde_json::Value>,
    pub art: Vec<String>,
    pub(super) submitted: Option<std::collections::BTreeSet<String>>,
    pub revision: u64,
    hits: Vec<Hit>,
    paint: Option<Vec<observed::Paint>>,
    offsets: BTreeMap<(usize, usize), i32>,
    drag: Option<Hit>,
    armed: Option<Targeting>,
    packets: Vec<(Targeting, i64)>,
    cursor: [i32; 2],
    canvas: Rect,
    tick: u32,
    selected: Subject,
    viewer: i64,
    feedback: Option<(String, u64)>,
    ms: u64,
    dirty: bool,
    pub(super) pressed: u8,
    routes: BTreeMap<(usize, String), Route>,
    stamp: Option<(u32, u64, Rect, i64, i64, [i32; 2])>,
}
impl Gameplay {
    /// Record only a command admitted by the normal client outbox. Resolve the
    /// slot through the same live table the widget used, never the requested ID.
    pub(super) fn command_origin(&self, bytes: &[u8], arg: i64) -> Option<(String, String, i64)> {
        if bytes.get(..3) != Some(b"OG\x01".as_slice())
            || bytes.len() != 26 + usize::from(*bytes.get(5)?)
        {
            return None;
        }
        let name = std::str::from_utf8(bytes.get(26..)?).ok()?;
        let ((index, _), _) = self
            .routes
            .iter()
            .find(|((_, key), route)| route.slot == bytes[3] && key == name)?;
        Some((self.huds.get(*index)?.id.clone(), name.to_owned(), arg))
    }
    pub fn read(root: &std::path::Path) -> Result<Self, String> {
        use crate::sim::gameplay_sdk::compiled;
        let mut state = Self {
            root: root.to_owned(),
            dirty: true,
            ..Self::default()
        };
        let mut total = 0;
        let huds = if root
            .join(compiled::GAME)
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            compiled::read_hud(root)?
        } else {
            Project::read(root)?
                .plugins
                .iter()
                .map(|p| Hud::load(p).map_err(|e| format!("{} UI: {e}", p.id)))
                .collect::<Result<Vec<_>, _>>()?
        };
        for hud in huds {
            total += hud.widgets.len();
            if total > 512 {
                return Err("project exceeds 512 controls".into());
            }
            state.art.extend(
                hud.widgets
                    .iter()
                    .filter(|w| !w.image.is_empty())
                    .map(|w| w.image.clone()),
            );
            state.huds.push(hud);
        }
        Ok(state)
    }
    pub(super) fn voice(&mut self, mut player: Option<&mut crate::audio::sfx::SfxPlayer>) {
        for (index, hud) in self.huds.iter_mut().enumerate() {
            let Some(name) = hud.take_voice() else {
                continue;
            };
            let Some(sfx) = player.as_deref_mut() else {
                continue;
            };
            if name.is_empty() {
                if self.speaking == Some(index) {
                    sfx.stop_hud_voice();
                    self.speaking = None;
                }
                continue;
            }
            sfx.stop_hud_voice();
            self.speaking = None;
            if sfx.voice_volume() <= 0.0 {
                continue;
            }
            match crate::sim::gameplay_sdk::check::voice_bytes(&self.root, &name) {
                Ok(data) => {
                    if sfx.play_hud_voice(&name, &data) {
                        self.speaking = Some(index);
                    }
                }
                Err(err) => log::warn!(target:"gameplay","{} voice: {err}",hud.id),
            }
        }
    }
    pub(super) fn mirror_pause(&mut self, paused: bool, full_trace: bool) {
        self.dirty |= self.dev.paused != paused || self.dev.full_trace != full_trace;
        self.dev.full_trace = full_trace;
        self.dev.paused = paused;
    }
    fn feedback(&mut self, text: impl Into<String>) {
        self.feedback = Some((text.into(), self.ms + 1800));
        self.dirty = true;
    }
    pub(super) fn take_packets(
        &mut self,
        view: &ClientView<'_>,
        local: &LocalState,
    ) -> Vec<(Vec<u8>, i64)> {
        self.packets
            .drain(..)
            .filter_map(|(request, target)| identity::encode(view, local, request, target))
            .collect()
    }

    pub(super) fn reset_view(&mut self) {
        self.viewer = 0;
        self.selected = Subject::default();
        self.armed = None;
        self.drag = None;
        self.pressed = 0;
        self.packets.clear();
        self.hits.clear();
        self.routes.clear();
        self.world.clear();
        self.active_notes.clear();
        self.active_guides.clear();
        self.note_probe.clear();
        self.ground_probe.clear();
        self.shapes.clear();
        self.feedback = None;
        if let Some(paint) = &mut self.paint {
            paint.clear();
        }
        for hud in &mut self.huds {
            drop(hud.take_fx());
            drop(hud.take_scene());
        }
        self.stamp = None;
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn cancel(&mut self) -> bool {
        let any = self.armed.take().is_some() | self.drag.take().is_some();
        self.dirty |= any;
        any
    }
    pub fn wheel(&mut self, lines: f32) -> bool {
        if self.dev.open && inside(self.dev.rect, self.cursor) {
            self.dev.scroll(-3 * lines.signum() as i32);
            self.dirty = true;
            return true;
        }
        let Some(hit) = self.hits.iter().rev().find(|h| inside(h.rect, self.cursor)) else {
            return false;
        };
        let Some(w) = self.huds[hit.hud].widgets.get(hit.node) else {
            return false;
        };
        if !matches!(w.kind, Kind::Grid | Kind::List) {
            return false;
        }
        let columns = if w.kind == Kind::Grid {
            w.columns.max(1)
        } else {
            1
        };
        let max = ((w.items.len() as i32 + columns - 1) / columns - w.rows.max(1)).max(0);
        let row = self.offsets.entry((hit.hud, hit.node)).or_default();
        *row = (*row - lines.signum() as i32).clamp(0, max);
        self.dirty = true;
        true
    }
    fn queue(&mut self, armed: &Targeting, target: i64) {
        if self.routes.get(&(armed.hud, armed.action.command.clone())) != Some(&armed.route) {
            self.feedback("指令已更改，请重新选择");
            return;
        }
        if self.packets.len() >= 8 {
            self.feedback("指令队列已满，请稍后重试");
            return;
        }
        // The view may change between input and delivery. Translate a HUD
        // handle only after validating the current observer at dispatch.
        self.packets.push((armed.clone(), target));
    }
    fn activate(&mut self, h: Hit, drop: Option<i32>) {
        self.dirty = true;
        if h.disabled {
            return;
        }
        let hud = &mut self.huds[h.hud];
        let Some(w) = hud.widgets.get(h.node) else {
            return;
        };
        let intent = if let Some(to) = drop {
            if w.drop.is_empty() {
                if let Err(e) = hud.swap_items(h.node, h.item, to) {
                    self.feedback(e);
                }
                return;
            }
            Some(Intent {
                command: w.drop.clone(),
                arg: i64::from((h.item << 16) | to),
            })
        } else if w.callback {
            let id = w.id.clone();
            let args = [
                i64::from(h.item),
                h.value,
                self.selected.handle,
                self.viewer,
                i64::from(self.tick),
            ];
            match hud.interact(&id, args) {
                Ok(action) => action,
                Err(e) => {
                    log::error!(target:"gameplay","{} UI: {e}",hud.id);
                    self.feedback(e);
                    return;
                }
            }
        } else if !w.command.is_empty() {
            Some(Intent {
                command: w.command.clone(),
                arg: i64::from(if h.item > 0 { h.item } else { w.arg }),
            })
        } else {
            None
        };
        let Some(action) = intent else { return };
        let Some(&route) = self.routes.get(&(h.hud, action.command.clone())) else {
            self.feedback(format!("未注册的指令  {}", action.command));
            return;
        };
        let schema = route.schema;
        let actor = if schema & 4 != 0 {
            self.selected.raw
        } else {
            0
        };
        if schema & 4 != 0 && actor == 0 {
            self.feedback("请先选中一个己方单位");
            return;
        }
        let pending = Targeting {
            hud: h.hud,
            route,
            action,
            actor,
            kind: schema & 3,
        };
        self.armed = None;
        if pending.kind == 0 {
            self.queue(&pending, 0)
        } else {
            self.armed = Some(pending)
        }
    }
    // Both input dispatch and player diagnostics must resolve duplicates in
    // the same order, including a captured key that is still on cooldown.
    fn key_target(&self, key: &str, capture: bool) -> Option<usize> {
        if key.is_empty() {
            return None;
        }
        self.hits.iter().position(|h| {
            self.huds[h.hud].widgets.get(h.node).is_some_and(|w| {
                w.hotkey.eq_ignore_ascii_case(key)
                    && (if capture {
                        w.capture_hotkey
                    } else {
                        !h.disabled
                    })
            })
        })
    }
    pub(super) fn claimed_shortcut(&mut self, key: &str, repeat: bool) -> bool {
        let Some(i) = self.key_target(key, true) else {
            return false;
        };
        if !repeat && !self.hits[i].disabled {
            self.activate(self.hits[i].clone(), None);
        }
        true
    }
    pub fn shortcut(&mut self, key: &str) -> bool {
        let Some(i) = self.key_target(key, false) else {
            return false;
        };
        self.activate(self.hits[i].clone(), None);
        true
    }
    pub fn pointer(
        &mut self,
        index: u8,
        down: bool,
        at: [i32; 2],
        cell: Option<(u16, u16)>,
        object: Option<u64>,
    ) -> bool {
        self.cursor = at;
        let bit = 1 << index;
        let on_panel = self.dev.open && inside(self.dev.rect, at);
        if on_panel && down {
            self.pressed |= bit;
            self.drag = None;
            return true;
        }
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|h| !on_panel && inside(h.rect, at))
            .cloned();
        if !down {
            if self.pressed & bit == 0 {
                return false;
            }
            self.pressed &= !bit;
            self.dirty = true;
            if index == 0
                && let Some(held) = self.drag.take()
                && let Some(to) = hit
                && held.hud == to.hud
                && held.node == to.node
            {
                if held.item == to.item {
                    self.activate(held, None);
                } else if !held.disabled
                    && self.huds[held.hud]
                        .widgets
                        .get(held.node)
                        .is_some_and(|w| w.drag)
                {
                    self.activate(held, Some(to.item));
                }
            }
            return true;
        }
        if index == 1 && self.cancel() {
            self.pressed |= bit;
            return true;
        }
        if let Some(hit) = hit {
            if index == 0 {
                self.drag = Some(hit);
            }
            self.pressed |= bit;
            self.dirty = true;
            return true;
        }
        if index == 0
            && let Some(armed) = self.armed.clone()
        {
            let target = match armed.kind {
                1 => cell.map(|(x, y)| crate::sim::ext_modules::client_cell_ref(x, y)),
                2 => object.map(|id| id as i64),
                _ => None,
            };
            if let Some(target) = target {
                self.queue(&armed, target);
                self.armed = None;
            } else {
                self.feedback("请选择有效目标");
            }
            self.pressed |= bit;
            self.dirty = true;
            return true;
        }
        false
    }
}

struct Bindings<'a, 'v> {
    frame: u32,
    selected: Subject,
    viewer: i64,
    hp: i64,
    strength: i64,
    values: &'a GameplayView,
    view: &'a ClientView<'v>,
}
impl Bindings<'_, '_> {
    fn read(&self, local: &mut LocalState, id: &str, binding: &str, default: i64) -> i64 {
        match binding {
            "" => return default,
            "frame" => return i64::from(self.frame),
            "selection" => return self.selected.handle,
            "health" => return self.hp,
            "strength" => return self.strength,
            _ => {}
        }
        let Some((scope, suffix)) = binding.split_once('.') else {
            return default;
        };
        let missing = if suffix.starts_with('@')
            || matches!(binding, "unit.ai.target" | "house.hero")
            || binding.starts_with("unit.casting.")
        {
            0
        } else {
            default
        };
        let scope = match scope {
            "house" if self.viewer != 0 => self.viewer,
            "unit" if self.selected.raw != 0 => self.selected.raw,
            "global" => 0,
            _ => return missing,
        };
        let key = format!("{id}:{suffix}");
        let Some(value) = self.values.get(scope, &key) else {
            return missing;
        };
        identity::projection(self.view, local, self.selected, scope, &key, value, false)
    }
}

// HUD deadlines stay in simulation frames. A countdown does not need to
// cross the script boundary on every frame.
fn expand_text(text: &str, value: i64, max: i64, unit: i64, frame: u32) -> String {
    let mut out = text.to_owned();
    if text.as_bytes().contains(&b'{') {
        for (field, n) in [
            ("{value}", value),
            ("{max}", max),
            ("{unit}", unit),
            ("{frame}", i64::from(frame)),
            ("{remaining}", value.saturating_sub(i64::from(frame)).max(0)),
        ] {
            if out.contains(field) {
                out = out.replace(field, &n.to_string());
            }
        }
    }
    out
}

fn label(out: &mut Vec<Shape>, rect: Rect, text: String, color: Color, center: bool) {
    if !text.is_empty() {
        out.push(Shape::Text(rect, text, color, center));
    }
}
fn panel(out: &mut Vec<Shape>, r: Rect, rim: Color, fill: Color) {
    out.push(Shape::Fill(r, rim));
    out.push(Shape::Fill(inset(r, 1), fill));
}
fn action_button(
    out: &mut Vec<Shape>,
    h: &Hit,
    text: String,
    accent: Color,
    bg: Color,
    hovered: bool,
    pressed: bool,
    icon: &str,
) {
    let (rim, fill, ink) = if h.disabled {
        (RIM, [21, 32, 40, 255], DIM)
    } else if pressed {
        (accent, accent, BASE)
    } else if hovered {
        (accent, [37, 67, 73, 255], INK)
    } else {
        (RIM, bg, accent)
    };
    panel(out, h.rect, rim, fill);
    let [x, y, w, height] = h.rect;
    if !h.disabled {
        out.push(Shape::Fill([x + 1, y + height - 3, w - 2, 2], accent));
    }
    let mut caption = inset(h.rect, 3);
    if !icon.is_empty() {
        let side = (height - 10)
            .min(if text.is_empty() { w - 8 } else { w / 3 })
            .min(24);
        if side > 0 {
            let left = if text.is_empty() { (w - side) / 2 } else { 6 };
            out.push(Shape::Image(
                [x + left, y + (height - side) / 2, side, side],
                icon.to_owned(),
            ));
            caption[0] += side + 5;
            caption[2] -= side + 5;
        }
    }
    label(out, caption, text, ink, true);
}

impl Gameplay {
    pub(super) fn queue_fx(
        &mut self,
        fx: &mut crate::app::presentation::battle_fx::BattleFx,
        view: &ClientView<'_>,
        local: &LocalState,
    ) {
        for (plugin, hud) in self.huds.iter_mut().enumerate() {
            let mut commands = hud.take_fx();
            commands.retain_mut(|command| identity::resolve_fx(view, local, command));
            if !commands.is_empty() {
                fx.enqueue(plugin, commands);
            }
        }
    }
    pub fn update(
        &mut self,
        view: &ClientView<'_>,
        local: &mut LocalState,
        viewport: (u32, u32, u32, u32),
        at: [i32; 2],
        ms: u64,
        screen: (u32, u32),
        allow_scene: bool,
        story: &mut crate::app::presentation::story::Director,
    ) {
        let sim = &view.frame.runtime.simulation;
        if !allow_scene || self.viewer != view.frame.viewer.house {
            story.clear_view();
        }
        self.viewer = view.frame.viewer.house;
        self.selected = Subject::selected(view, local);
        self.tick = sim.session().binary_frame();
        self.cursor = at;
        self.ms = ms;
        let mut canvas = [
            viewport.0 as i32,
            viewport.1 as i32,
            viewport.2 as i32,
            viewport.3 as i32,
        ];
        let stamp = (
            self.tick,
            ms / 100,
            canvas,
            self.selected.handle,
            self.viewer,
            at,
        );
        if self.stamp == Some(stamp)
            && !self.dirty
            && story.progress().is_none()
            && !self.huds.iter().any(|h| h.due(ms))
            && self.active_notes.iter().all(|&(_, _, subject)| {
                subject.raw == 0
                    || identity::visible_anchor(view, local, subject.handle) == Some(subject.raw)
            })
        {
            identity::camera(view, local, story);
            return;
        }
        self.stamp = Some(stamp);
        self.dirty = false;
        let started = crate::util::time::Instant::now();
        if let Some(paint) = &mut self.paint {
            paint.clear();
        }
        let Some(values) = sim.ext_modules().gameplay_view() else {
            story.clear_view();
            self.shapes.clear();
            self.hits.clear();
            self.routes.clear();
            self.world.clear();
            self.active_notes.clear();
            self.active_guides.clear();
            self.armed = None;
            self.dev.draw(
                &mut self.shapes,
                view,
                local,
                canvas,
                &self.huds,
                self.selected,
                self.tick,
            );
            self.revision = self.revision.wrapping_add(1);
            return;
        };
        let prop = |name: &str| {
            if self.selected.raw == 0 {
                return 0;
            }
            vera20k_wasm_ext::property_id(name)
                .and_then(|k| {
                    crate::sim::ext_modules::client_reads::get(view, self.selected.raw, k).ok()
                })
                .map_or(0, |r| r.0)
        };
        let read = Bindings {
            view,
            frame: self.tick,
            selected: self.selected,
            viewer: self.viewer,
            hp: prop("Health"),
            strength: prop("Strength"),
            values,
        };
        // Refresh every subscription before laying anything out. A movie can
        // start or end on this frame, including from the very last plugin.
        for (i, hud) in self.huds.iter_mut().enumerate() {
            if values.get(-1, &format!("{}:disabled", hud.id)).is_some() {
                if story.owns(i) {
                    story.stop()
                }
                continue;
            }
            if let Err(err) =
                hud.refresh(ms, self.tick, self.viewer, self.selected.handle, |id, b| {
                    read.read(local, id, b, 0)
                })
            {
                log::error!(target:"gameplay","{} UI subscription: {err}",hud.id);
                if story.owns(i) {
                    story.stop()
                }
                self.feedback = Some((err, ms + 1800));
            }
            // Do not retain a guessed future handle until it happens to be
            // issued. Issued references are rechecked when drawing below.
            hud.callouts
                .retain(|note| note.object == 0 || local.handles.resolve(note.object).is_some());
            if let Some(scene) = hud.take_scene().filter(|_| allow_scene) {
                story.accept(i, scene, self.tick, |wp| {
                    let (x, y) = sim.session().waypoint_cell(wp)?;
                    let (x, y) = (u16::try_from(x).ok()?, u16::try_from(y).ok()?);
                    let z = sim.resolved_terrain()?.cell(x, y)?.level;
                    Some(crate::app::input::camera::cell_centre_world_point(x, y, z))
                });
            }
        }
        story.step(self.tick);
        identity::camera(view, local, story);
        let mut shapes = Vec::with_capacity(self.shapes.len());
        if story.movie() {
            canvas = [0, 0, screen.0 as i32, screen.1 as i32];
            let band = (canvas[3] as f32 * story.look().unwrap_or_default().bars).round() as i32;
            for top in [0, canvas[3] - band] {
                if band > 0 {
                    shapes.push(Shape::Fill([0, top, canvas[2], band], [0, 0, 0, 255]));
                }
            }
            if let Some(fraction) = story.progress() {
                let left = (canvas[2] - 180) / 2;
                shapes.push(Shape::Fill([left, 14, 180, 3], RIM));
                shapes.push(Shape::Fill([left, 14, (180.0 * fraction) as i32, 3], MINT));
            }
            self.armed = None;
        }
        self.canvas = canvas;
        let mut world = Vec::new();
        let mut notes = Vec::new();
        let mut guides = Vec::new();
        let mut tooltip = None;
        self.hits.clear();
        self.routes.clear();
        for (i, hud) in self.huds.iter_mut().enumerate() {
            if values.get(-1, &format!("{}:disabled", hud.id)).is_some() {
                continue;
            }
            if story.movie() && !story.owns(i) {
                continue;
            }
            let id = &hud.id;
            if !story.movie() {
                if !hud.ground.is_empty() && guides.len() < 48 {
                    guides.extend((0..hud.ground.len().min(48-guides.len())).map(|j| (i,j)));
                }
                for (j, note) in hud.callouts.iter().enumerate() {
                    if notes.len() >= 48 {
                        break;
                    }
                    if note.age(self.tick).is_none() {
                        continue;
                    }
                    let reference = if note.bind.is_empty() {
                        note.object as i64
                    } else {
                        // Only the issuing plugin's typed slot may name a subject.
                        // A lost subject suppresses the mark even with a fallback.
                        let Some(name) = note.bind.strip_prefix("global.@") else {
                            continue;
                        };
                        let raw = values.get(0, &format!("{id}:@{name}")).unwrap_or(0);
                        let handle = identity::field(view, local, raw);
                        if raw != 0 && handle == 0 {
                            continue;
                        }
                        handle
                    };
                    if let Some(anchor) =
                        Subject::callout(view, local, reference, note.waypoint.is_some())
                    {
                        notes.push((i, j, anchor));
                    }
                }
            }
            for (name, route) in routes(id, values.fields(-1)) {
                self.routes.insert((i, name.to_owned()), route);
            }
            for (j, w) in hud.widgets.iter().enumerate() {
                if w.hidden || !w.show_if.is_empty() && read.read(local, id, &w.show_if, 0) == 0 {
                    continue;
                }
                let rect = locate(w, canvas);
                let [x, y, width, height] = rect;
                let mut v = read.read(local, id, &w.bind, w.value);
                let mut max = read.read(local, id, &w.maximum, w.max);
                let mut disabled = w.disabled
                    || !w.enable_if.is_empty() && read.read(local, id, &w.enable_if, 0) == 0;
                let schema = self.routes.get(&(i, w.command.clone())).map(|r| r.schema);
                if !w.command.is_empty() {
                    let actor = schema.is_some_and(|s| s & 4 != 0);
                    let scope = if actor {
                        self.selected.raw
                    } else {
                        self.viewer
                    };
                    let due = values
                        .get(scope, &format!("{id}:cooldown.{}", w.command))
                        .unwrap_or(0);
                    let remaining = (due - i64::from(self.tick)).max(0);
                    disabled |= schema.is_none()
                        || scope == 0
                        || remaining > 0
                        || view.frame.viewer.spectator;
                    if w.kind == Kind::Cooldown {
                        v = remaining;
                        let key = format!("{id}:duration.{}", w.command);
                        max = values
                            .get(scope, &key)
                            .or_else(|| values.get(-1, &key))
                            .unwrap_or(1)
                            .max(1);
                    }
                }
                let accent = color(&w.color, if w.kind == Kind::Label { INK } else { MINT });
                let mut bg = color(&w.background, BASE);
                if w.pulse > 0 {
                    let t = (ms % (w.pulse as u64 * 2)) as i32;
                    let light = (t - w.pulse).unsigned_abs() * 18 / w.pulse as u32;
                    for c in &mut bg[..3] {
                        *c = c.saturating_add(light as u8);
                    }
                }
                let text = expand_text(&w.text, v, max, self.selected.handle, self.tick);
                if !w.tooltip.is_empty() && inside(rect, at) {
                    tooltip = Some(w.tooltip.clone())
                }
                let mut hit = Hit {
                    rect,
                    hud: i,
                    node: j,
                    item: 0,
                    value: v,
                    disabled,
                };
                let held = |h: &Hit| {
                    self.drag
                        .as_ref()
                        .is_some_and(|d| d.hud == i && d.node == j && d.item == h.item)
                };
                let (s0, h0, w0) = (shapes.len(), self.hits.len(), world.len());
                match w.kind {
                    Kind::World => {
                        if self.selected.raw > 0 {
                            world.push((self.selected.raw as u64, text, accent, w.x, w.y));
                        }
                    }
                    Kind::Panel => {
                        panel(&mut shapes, rect, color(&w.color, RIM), bg);
                        label(&mut shapes, inset(rect, 8), text, INK, false);
                        // Aiming through an opaque panel should never issue an order.
                        if !w.pass_through {
                            hit.disabled = true;
                            self.hits.push(hit);
                        }
                    }
                    Kind::Label => {
                        if !w.background.is_empty() {
                            shapes.push(Shape::Fill(rect, bg));
                        }
                        label(&mut shapes, rect, text, accent, false);
                    }
                    Kind::Image => shapes.push(Shape::Image(rect, w.image.clone())),
                    Kind::Bar | Kind::Cooldown => {
                        panel(&mut shapes, rect, RIM, bg);
                        let max = max.max(1);
                        let f = ((width - 4).max(0) as i64).saturating_mul(v.clamp(0, max)) / max;
                        if f > 0 {
                            shapes.push(Shape::Fill(
                                [x + 2, y + 2, f as i32, (height - 4).max(1)],
                                accent,
                            ))
                        }
                        label(&mut shapes, rect, text, INK, true);
                    }
                    Kind::Button
                        if story.movie()
                            && !inside(rect, at)
                            && !held(&hit)
                            && w.image.is_empty() =>
                    {
                        label(
                            &mut shapes,
                            rect,
                            text,
                            if disabled { DIM } else { accent },
                            true,
                        );
                        self.hits.push(hit);
                    }
                    Kind::Button => {
                        action_button(
                            &mut shapes,
                            &hit,
                            text,
                            accent,
                            bg,
                            inside(rect, at),
                            held(&hit),
                            &w.image,
                        );
                        self.hits.push(hit);
                    }
                    Kind::Grid | Kind::List => {
                        let cols = if w.kind == Kind::Grid {
                            w.columns.max(1)
                        } else {
                            1
                        };
                        let rows = w.rows.max(1);
                        // A callback can shrink the list while it is scrolled.
                        let count = (w.items.len() as i32 + cols - 1) / cols;
                        let offset = self.offsets.entry((i, j)).or_default();
                        *offset = (*offset).clamp(0, (count - rows).max(0));
                        let top = *offset;
                        let scroll = count > rows;
                        let cw = (width - if scroll { 6 } else { 0 }) / cols;
                        let ch = height / rows;
                        for k in 0..rows * cols {
                            let item = top * cols + k;
                            let Some(name) = w.items.get(item as usize) else {
                                break;
                            };
                            hit.rect = [x + k % cols * cw, y + k / cols * ch, cw - 2, ch - 2];
                            hit.item = item + 1;
                            action_button(
                                &mut shapes,
                                &hit,
                                name.clone(),
                                accent,
                                bg,
                                inside(hit.rect, at),
                                held(&hit),
                                "",
                            );
                            self.hits.push(hit.clone());
                        }
                        if scroll {
                            shapes.push(Shape::Fill([x + width - 4, y, 3, height], RIM));
                            shapes.push(Shape::Fill(
                                [
                                    x + width - 4,
                                    y + top * height / count,
                                    3,
                                    rows * height / count,
                                ],
                                accent,
                            ));
                        }
                    }
                }
                if let Some(paint) = &mut self.paint
                    && (shapes.len() > s0 || world.len() > w0 || self.hits.len() > h0)
                {
                    paint.push(observed::Paint {
                        hud: i,
                        node: j,
                        rect,
                        disabled,
                        shapes: s0..shapes.len(),
                        hits: h0..self.hits.len(),
                        world: (world.len() > w0).then_some(w0),
                    });
                }
            }
        }
        if let Some(held) = self
            .drag
            .as_ref()
            .filter(|h| h.item > 0 && !inside(h.rect, at))
            && let Some(w) = self.huds[held.hud]
                .widgets
                .get(held.node)
                .filter(|w| w.drag)
            && let Some(item) = w.items.get(held.item as usize - 1)
        {
            tooltip = Some(format!(">  {item}"));
        }
        if let Some(t) = tooltip {
            let r = [
                (at[0] + 14).min(canvas[0] + canvas[2] - 256),
                (at[1] + 20).min(canvas[1] + canvas[3] - 36),
                248,
                29,
            ];
            panel(&mut shapes, r, MINT, BASE);
            label(&mut shapes, inset(r, 5), t, INK, false);
        }
        let message =
            if let Some((line, _)) = self.feedback.as_ref().filter(|(_, until)| *until > ms) {
                Some(line.clone())
            } else {
                self.armed.as_ref().map(|a| {
                    format!(
                        "{}  /  {}    [Esc] 取消",
                        a.action.command,
                        if a.kind == 1 {
                            "选择地面"
                        } else {
                            "选择单位"
                        }
                    )
                })
            };
        if let Some(msg) = message {
            let r = [canvas[0] + (canvas[2] - 348) / 2, canvas[1] + 50, 348, 30];
            panel(&mut shapes, r, AMBER, BASE);
            label(&mut shapes, r, msg, AMBER, true);
        }
        if self.dev.open {
            if self.tick % 10 == 0 || self.dev.micros == 0 {
                self.dev.micros = started.elapsed().as_micros() as u64;
            }
            self.dev.draw(
                &mut shapes,
                view,
                local,
                canvas,
                &self.huds,
                self.selected,
                self.tick,
            );
        }
        if let Some((index, id)) = story.take_skip()
            && let Some(hit) = self
                .hits
                .iter()
                .find(|h| {
                    h.hud == index && !h.disabled && self.huds[index].widgets[h.node].id == id
                })
                .cloned()
        {
            self.activate(hit, None);
        }
        if shapes != self.shapes
            || world != self.world
            || !notes.is_empty()
            || !self.active_notes.is_empty()
            || !guides.is_empty()
            || !self.active_guides.is_empty()
        {
            self.active_notes = notes;
            self.active_guides = guides;
            self.shapes = shapes;
            self.world = world;
            self.revision = self.revision.wrapping_add(1);
        }
    }
}

impl Gameplay {
    pub(super) fn guides(&self) -> impl Iterator<Item = (&str, &crate::sim::gameplay_sdk::ground::Guide)> {
        self.active_guides.iter().filter_map(|&(i,j)| {
            let hud = self.huds.get(i)?;
            Some((hud.id.as_str(), hud.ground.get(j)?))
        })
    }
    pub(super) fn notes(
        &self,
    ) -> impl Iterator<Item = (&str, &crate::sim::gameplay_sdk::callouts::Callout, u64, u64)> {
        self.active_notes.iter().filter_map(|&(i, j, subject)| {
            let hud = self.huds.get(i)?;
            Some((
                hud.id.as_str(),
                hud.callouts.get(j)?,
                subject.raw as u64,
                subject.handle as u64,
            ))
        })
    }
    pub(super) fn canvas(&self) -> Rect {
        self.canvas
    }
    pub(super) fn visual_hud(
        &self,
        pictures: &crate::render::ui_pictures::UiPictures,
    ) -> serde_json::Value {
        use serde_json::json;
        // The paint range, not a rectangle or a filename search, assigns
        // this submission to the originating plugin and widget.
        let mut images = Vec::new();
        for node in self.paint.iter().flatten() {
            let hud = &self.huds[node.hud];
            let w = &hud.widgets[node.node];
            for shape in &self.shapes[node.shapes.clone()] {
                if let Shape::Image(rect, name) = shape {
                    let source = pictures.uploaded(name);
                    let submitted = self.submitted.as_ref().map(|set| set.contains(name));
                    images.push(
                        json!({"plugin":hud.id,"widget":w.id,"file":name,"rect":rect,
                        "resolved":source.map(|(path,_)|path),"sha256":source.map(|(_,hash)|hash),
                        "submitted":submitted,"size":pictures.size(name)}),
                    );
                }
            }
        }
        let hits = self
            .hits
            .iter()
            .take(2048)
            .filter_map(|h| {
                let hud = self.huds.get(h.hud)?;
                let w = hud.widgets.get(h.node)?;
                Some(json!({
                    "plugin":hud.id, "id":w.id, "kind":format!("{:?}",w.kind),
                    "rect":h.rect, "item":h.item, "disabled":h.disabled, "command":w.command,
                    "value":h.value
                }))
            })
            .collect::<Vec<_>>();
        // Include the evaluated layout for labels, bars and images too.
        // Pixel labels and absolute filesystem paths stay private.
        let paint = self
            .shapes
            .iter()
            .take(4096)
            .map(|shape| {
                let (kind, rect) = match shape {
                    Shape::Image(r, _) => ("image", r),
                    Shape::Text(r, ..) => ("text", r),
                    Shape::Fill(r, _) => ("fill", r),
                };
                json!({"kind":kind,"rect":rect})
            })
            .collect::<Vec<_>>();
        json!({
            "canvas":self.canvas, "hits":hits, "paint":paint, "images":images,
            "callouts":self.note_probe, "ground":self.ground_probe,
            "imageProbe":self.paint.is_some() && self.submitted.is_some(),
            "truncated":self.hits.len()>2048 || self.shapes.len()>4096,
            "basis":"gameplay paint and interaction rectangles in logical UI pixels, in draw order"
        })
    }
}
