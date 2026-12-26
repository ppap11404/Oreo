//! Local gameplay widgets. All mutations travel through LocalState::send_message.
//! The HUD keeps no simulation borrow, even across a lent simulation tick.
pub(crate) mod developer;
#[cfg(all(test, tests_app))]
mod tests;
use super::ClientView;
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

fn color(s: &str, default: Color) -> Color {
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
    pub shapes: Vec<Shape>,
    pub world: Vec<(u64, String, Color, i32, i32)>,
    pub art: Vec<String>,
    pub revision: u64,
    hits: Vec<Hit>,
    offsets: BTreeMap<(usize, usize), i32>,
    drag: Option<Hit>,
    armed: Option<Targeting>,
    packets: Vec<Vec<u8>>,
    cursor: [i32; 2],
    canvas: Rect,
    tick: u32,
    selected: i64,
    viewer: i64,
    feedback: Option<(String, u64)>,
    ms: u64,
    dirty: bool,
    pub(super) pressed: u8,
    routes: BTreeMap<(usize, String), Route>,
    stamp: Option<(u32, u64, Rect, i64, i64, [i32; 2])>,
}
impl Gameplay {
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
    pub(super) fn mirror_pause(&mut self, paused: bool) {
        self.dirty |= self.dev.paused != paused;
        self.dev.paused = paused;
    }
    fn feedback(&mut self, text: impl Into<String>) {
        self.feedback = Some((text.into(), self.ms + 1800));
        self.dirty = true;
    }
    pub fn take_packets(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.packets)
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
        if let Some(bytes) = packet(
            armed.route.slot,
            &armed.action.command,
            armed.actor,
            armed.kind,
            target,
            armed.action.arg,
        ) {
            self.packets.push(bytes);
        }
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
                arg: (h.item << 16) | to,
            })
        } else if w.callback {
            let id = w.id.clone();
            let args = [
                i64::from(h.item),
                h.value,
                self.selected,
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
                arg: if h.item > 0 { h.item } else { w.arg },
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
        let actor = if schema & 4 != 0 { self.selected } else { 0 };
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
    pub fn shortcut(&mut self, key: &str) -> bool {
        if let Some(hit) =
            self.hits
                .iter()
                .find(|h| {
                    !h.disabled
                        && self.huds[h.hud].widgets.get(h.node).is_some_and(|w| {
                            !w.hotkey.is_empty() && w.hotkey.eq_ignore_ascii_case(key)
                        })
                })
                .cloned()
        {
            self.activate(hit, None);
            return true;
        }
        false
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

struct Bindings<'a> {
    frame: u32,
    selected: i64,
    viewer: i64,
    hp: i64,
    strength: i64,
    values: &'a GameplayView,
}
impl Bindings<'_> {
    fn read(&self, id: &str, binding: &str, default: i64) -> i64 {
        match binding {
            "" => return default,
            "frame" => return i64::from(self.frame),
            "selection" => return self.selected,
            "health" => return self.hp,
            "strength" => return self.strength,
            _ => {}
        }
        let Some((scope, suffix)) = binding.split_once('.') else {
            return default;
        };
        let scope = match scope {
            "house" if self.viewer != 0 => self.viewer,
            "unit" if self.selected != 0 => self.selected,
            "global" => 0,
            _ => return default,
        };
        self.values
            .get(scope, &format!("{id}:{suffix}"))
            .unwrap_or(default)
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
    label(out, inset(h.rect, 3), text, ink, true);
}

impl Gameplay {
    pub fn update(
        &mut self,
        view: &ClientView<'_>,
        viewport: (u32, u32, u32, u32),
        at: [i32; 2],
        ms: u64,
    ) {
        let sim = &view.runtime.simulation;
        self.viewer = view.viewer.house;
        self.selected = view.local.selected.first().copied().unwrap_or(0) as i64;
        self.tick = sim.session().binary_frame();
        self.cursor = at;
        self.ms = ms;
        let canvas = [
            viewport.0 as i32,
            viewport.1 as i32,
            viewport.2 as i32,
            viewport.3 as i32,
        ];
        self.canvas = canvas;
        let stamp = (self.tick, ms / 100, canvas, self.selected, self.viewer, at);
        if self.stamp == Some(stamp) && !self.dirty {
            return;
        }
        self.stamp = Some(stamp);
        self.dirty = false;
        let started = crate::util::time::Instant::now();
        let Some(values) = sim.ext_modules().gameplay_view() else {
            self.shapes.clear();
            self.hits.clear();
            self.routes.clear();
            self.world.clear();
            self.armed = None;
            self.dev.draw(
                &mut self.shapes,
                view,
                canvas,
                &self.huds,
                self.selected,
                self.tick,
            );
            self.revision = self.revision.wrapping_add(1);
            return;
        };
        let prop = |name: &str| {
            if self.selected == 0 {
                return 0;
            }
            vera20k_wasm_ext::property_id(name)
                .and_then(|k| {
                    crate::sim::ext_modules::client_reads::get(view, self.selected, k).ok()
                })
                .map_or(0, |r| r.0)
        };
        let read = Bindings {
            frame: self.tick,
            selected: self.selected,
            viewer: self.viewer,
            hp: prop("Health"),
            strength: prop("Strength"),
            values,
        };
        let mut shapes = Vec::with_capacity(self.shapes.len());
        let mut world = Vec::new();
        let mut tooltip = None;
        self.hits.clear();
        self.routes.clear();
        for (i, hud) in self.huds.iter().enumerate() {
            let id = &hud.id;
            if values.get(-1, &format!("{id}:disabled")).is_some() {
                continue;
            }
            for (name, route) in routes(id, values.fields(-1)) {
                self.routes.insert((i, name.to_owned()), route);
            }
            for (j, w) in hud.widgets.iter().enumerate() {
                if w.hidden || !w.show_if.is_empty() && read.read(id, &w.show_if, 0) == 0 {
                    continue;
                }
                let rect = locate(w, canvas);
                let [x, y, width, height] = rect;
                let mut v = read.read(id, &w.bind, w.value);
                let mut max = read.read(id, &w.maximum, w.max);
                let mut disabled =
                    w.disabled || !w.enable_if.is_empty() && read.read(id, &w.enable_if, 0) == 0;
                let schema = self.routes.get(&(i, w.command.clone())).map(|r| r.schema);
                if !w.command.is_empty() {
                    let actor = schema.is_some_and(|s| s & 4 != 0);
                    let scope = if actor { self.selected } else { self.viewer };
                    let due = values
                        .get(scope, &format!("{id}:cooldown.{}", w.command))
                        .unwrap_or(0);
                    let remaining = (due - i64::from(self.tick)).max(0);
                    disabled |=
                        schema.is_none() || scope == 0 || remaining > 0 || view.viewer.spectator;
                    if w.kind == Kind::Cooldown {
                        v = remaining;
                        let key = format!("{id}:duration.{}", w.command);
                        max = values.get(scope, &key).or_else(|| values.get(-1, &key)).unwrap_or(1).max(1);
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
                let text = expand_text(&w.text, v, max, self.selected, self.tick);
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
                match w.kind {
                    Kind::World => {
                        if self.selected > 0 {
                            world.push((self.selected as u64, text, accent, w.x, w.y));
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
                    Kind::Button => {
                        action_button(
                            &mut shapes,
                            &hit,
                            text,
                            accent,
                            bg,
                            inside(rect, at),
                            held(&hit),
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
                canvas,
                &self.huds,
                self.selected,
                self.tick,
            );
        }
        if shapes != self.shapes || world != self.world {
            self.shapes = shapes;
            self.world = world;
            self.revision = self.revision.wrapping_add(1);
        }
    }
}

impl Gameplay {
    pub(super) fn visual_hud(&self) -> serde_json::Value {
        use serde_json::json;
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
        // Pixel labels themselves and filesystem image names stay private.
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
            "canvas":self.canvas, "hits":hits, "paint":paint,
            "truncated":self.hits.len()>2048 || self.shapes.len()>4096,
            "basis":"gameplay paint and interaction rectangles in logical UI pixels, in draw order"
        })
    }
}
