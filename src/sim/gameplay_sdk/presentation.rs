//! The client is free to reload presentation. It never shares the match VM.
use super::{Plugin, key, lua_value};
use serde::Deserialize;
use serde_json::Value;
use vera20k_wasm_ext::PresentationLua;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Panel,
    #[default]
    Label,
    Button,
    Bar,
    Grid,
    List,
    Cooldown,
    World,
    Image,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Widget {
    pub id: String,
    pub kind: Kind,
    pub anchor: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub text: String,
    pub tooltip: String,
    pub bind: String,
    pub maximum: String,
    pub max: i64,
    pub value: i64,
    pub command: String,
    pub arg: i32,
    pub callback: bool,
    pub hidden: bool,
    pub disabled: bool,
    pub pass_through: bool,
    pub show_if: String,
    pub enable_if: String,
    pub drag: bool,
    pub drop: String,
    pub columns: i32,
    pub rows: i32,
    pub items: Vec<String>,
    pub color: String,
    pub background: String,
    pub image: String,
    pub pulse: i32,
    pub hotkey: String,
    /// Optional ownership of a plain letter/digit in an active custom HUD.
    /// Normal widgets defer to the user's existing game bindings.
    pub capture_hotkey: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Intent {
    pub command: String,
    /// Lua can return an observer handle. The client resolves it at
    /// dispatch, before building the unchanged signed 32-bit packet.
    pub arg: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    nodes: Vec<Widget>,
    intent: Option<Intent>,
    ground: Option<Vec<super::ground::Guide>>,
    callouts: Option<Vec<super::callouts::Callout>>,
    scene: Option<super::scene::Scene>,
    voice: Option<String>,
    #[serde(default)]
    fx: Vec<Value>,
    #[serde(default)]
    watch: Vec<String>,
    #[serde(default)]
    interval: u64,
}

fn binding_name(b: &str) -> bool {
    matches!(b, "frame" | "selection" | "health" | "strength")
        || b.split_once('.').is_some_and(|(prefix, k)| {
            matches!(prefix, "unit" | "house" | "global")
                && (k.strip_prefix('@').is_some_and(key)
                    || k.len() <= 112
                        && k.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)))
        })
}

fn parsed(text: &str) -> Result<Output, String> {
    let result: Output = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if let Some(list) = &result.ground {
        super::ground::validate(list)?;
    }
    if let Some(list) = &result.callouts {
        super::callouts::validate(list)?;
    }
    if let Some(scene) = &result.scene {
        scene.validate()?;
    }
    if result.fx.len() > 64 || result.fx.iter().any(|v| !v.is_object()) {
        return Err("expected up to 64 FX commands".into());
    }
    if result.nodes.len() > 128 {
        return Err("more than 128 widgets".into());
    }
    if result.watch.len() > 24
        || result.watch.iter().any(|b| !binding_name(b))
        || (result.interval != 0 && !(20..=60000).contains(&result.interval))
    {
        return Err("invalid UI subscription".into());
    }
    let mut known = std::collections::BTreeSet::new();
    for w in &result.nodes {
        let error = |msg: &str| format!("widget {}: {msg}", w.id);
        if !key(&w.id) || !known.insert(w.id.as_str()) {
            return Err(error("duplicate or invalid id"));
        }
        if !(-4096..=4096).contains(&w.x)
            || !(-4096..=4096).contains(&w.y)
            || !(1..=4096).contains(&w.w)
            || !(1..=4096).contains(&w.h)
        {
            return Err(error("invalid bounds"));
        }
        if !matches!(
            w.anchor.as_str(),
            "" | "top-left"
                | "bottom-left"
                | "top-right"
                | "bottom-right"
                | "center"
                | "bottom"
                | "top"
        ) {
            return Err(error("unknown anchor"));
        }
        if !w.command.is_empty() && !key(&w.command) || !w.drop.is_empty() && !key(&w.drop) {
            return Err(error("invalid command"));
        }
        if w.capture_hotkey
            && (w.hotkey.is_empty() || !matches!(w.kind, Kind::Button | Kind::Grid | Kind::List))
        {
            return Err(error(
                "capture_hotkey requires a button, grid or list with a hotkey",
            ));
        }
        if !w.hotkey.is_empty()
            && (w.hotkey.len() != 1 || !w.hotkey.as_bytes()[0].is_ascii_alphanumeric())
        {
            return Err(error("expected a single letter or digit shortcut"));
        }
        if !(0..=12).contains(&w.columns)
            || !(0..=16).contains(&w.rows)
            || w.items.len() > 256
            || w.items.iter().any(|s| s.len() > 128)
            || w.text.len() > 512
            || w.tooltip.len() > 512
            || !(0..=100000).contains(&w.pulse)
        {
            return Err(error("widget limits exceeded"));
        }
        for c in [&w.color, &w.background] {
            if !c.is_empty()
                && (!c.starts_with('#')
                    || !matches!(c.len(), 7 | 9)
                    || !c.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit))
            {
                return Err(error("expected #RRGGBB or #RRGGBBAA"));
            }
        }
        if !w.image.is_empty()
            && (w.image.len() > 96
                || w.image.contains("..")
                || !w
                    .image
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)))
        {
            return Err(error("use an image filename in the mod root"));
        }
        for b in [&w.bind, &w.maximum, &w.enable_if, &w.show_if] {
            if b.is_empty() {
                continue;
            }
            if !binding_name(b) {
                return Err(error(&format!("invalid binding {b}")));
            }
        }
    }
    if result.intent.as_ref().is_some_and(|i| !key(&i.command)) {
        return Err("invalid UI intent".into());
    }
    if result
        .voice
        .as_deref()
        .is_some_and(|s| !s.is_empty() && !voice_name(s))
    {
        return Err("expected a local WAV basename".into());
    }
    Ok(result)
}

pub(super) fn voice_name(name: &str) -> bool {
    name.len() <= 96
        && name.len() > 4
        && name.to_ascii_lowercase().ends_with(".wav")
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"._-".contains(&ch))
}

pub struct Hud {
    pub widgets: Vec<Widget>,
    pub ground: Vec<super::ground::Guide>,
    pub callouts: Vec<super::callouts::Callout>,
    pub id: String,
    vm: Option<PresentationLua>,
    signals: Signals,
    scene: Option<super::scene::Scene>,
    voice: Option<String>,
    fx: Vec<Value>,
}

#[derive(Default)]
struct Signals {
    fields: Vec<(String, Option<i64>)>,
    interval: u64,
    next: u64,
}

pub(super) const SIGNALS: &str = include_str!("signals.lua");

impl Hud {
    pub fn load(p: &Plugin) -> Result<Self, String> {
        Self::load_source(&p.id, &Self::source(p))
    }
    pub(super) fn source(p: &Plugin) -> String {
        let mut script = include_str!("presentation.lua").replace("\r\n", "\n");
        script.push_str("\nUI.settings=");
        lua_value(&p.settings, &mut script);
        if let Some(rows) = p.layout.as_array() {
            for row in rows {
                script.push_str("\nUI.create(");
                lua_value(row, &mut script);
                script.push(')');
            }
        }
        if let Some(src) = &p.presentation {
            script.push_str("\nlocal voice_files={");
            if let Some(files) = p.data.get("files").and_then(|f| f.as_array()) {
                for name in files
                    .iter()
                    .filter_map(|v| v.as_str())
                    .filter(|s| voice_name(s))
                {
                    script.push('"');
                    script.push_str(name);
                    script.push_str("\",");
                }
            }
            script.push_str("}\n");
            script.push_str(&SIGNALS.replace("\r\n", "\n"));
            if let Some(data) = p.data.get("hud") {
                script.push_str("\nUI.content=");
                lua_value(data, &mut script);
            }
            script.push_str("\nlocal function build()\n");
            script.push_str(src);
            script.push_str("\nend\nbuild()\nreturn begin_ui()");
        } else {
            script.push_str("\nreturn snapshot()");
        }
        script
    }
    pub(super) fn load_source(id: &str, script: &str) -> Result<Self, String> {
        let (vm, output) = PresentationLua::load(script)?;
        let output = parsed(&output)?;
        let active = output.nodes.iter().any(|w| w.callback)
            || output.interval != 0
            || !output.watch.is_empty();
        Ok(Self {
            widgets: output.nodes,
            ground: Vec::new(),
            callouts: Vec::new(),
            id: id.to_owned(),
            vm: active.then_some(vm),
            voice: None,
            fx: Vec::new(),
            scene: None,
            signals: Signals {
                fields: output.watch.into_iter().map(|name| (name, None)).collect(),
                interval: output.interval,
                next: 0,
            },
        })
    }
    pub fn due(&self, ms: u64) -> bool {
        self.signals.interval != 0 && ms >= self.signals.next
    }
    /// None means no change. An empty string stops this HUD's previous line.
    pub fn take_voice(&mut self) -> Option<String> {
        self.voice.take()
    }
    /// Drained by the local presenter. This queue is not part of rules state.
    pub fn take_fx(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.fx)
    }
    pub fn take_scene(&mut self) -> Option<super::scene::Scene> {
        self.scene.take()
    }
    /// Presentation-only updates have no path to the command outbox. Errors
    /// quarantine the subscription and keep the last valid layout clickable.
    pub fn refresh(
        &mut self,
        ms: u64,
        frame: u32,
        house: i64,
        selection: i64,
        mut read: impl FnMut(&str, &str) -> i64,
    ) -> Result<(), String> {
        let pulse = self.due(ms);
        if !pulse && self.signals.fields.is_empty() {
            return Ok(());
        }
        let mut signals = std::mem::take(&mut self.signals);
        let vm = self.vm.as_mut().ok_or("missing UI observer")?;
        let mut changed = false;
        for (i, (field, old)) in signals.fields.iter_mut().enumerate() {
            let value = read(&self.id, field);
            if *old != Some(value) {
                vm.event("@value", [i as i64 + 1, value, 0, 0, 0])?;
                *old = Some(value);
                changed = true;
            }
        }
        if pulse {
            signals.next = ms.saturating_add(signals.interval);
        }
        if changed || pulse {
            let update = vm
                .event(
                    "@refresh",
                    [ms as i64, frame.into(), house, selection, pulse.into()],
                )
                .and_then(|raw| {
                    if raw.is_empty() {
                        return Ok(());
                    }
                    let output = parsed(&raw)?;
                    if output.intent.is_some()
                        || output.nodes.iter().any(|edit| {
                            !self
                                .widgets
                                .iter()
                                .any(|w| w.id == edit.id && w.kind == edit.kind)
                        })
                    {
                        return Err("UI observers may only update existing widgets".into());
                    }
                    for edit in output.nodes {
                        let index = self
                            .widgets
                            .iter()
                            .position(|w| w.id == edit.id)
                            .expect("checked above");
                        self.widgets[index] = edit;
                    }
                    if let Some(list) = output.ground {
                        self.ground = list;
                    }
                    if let Some(mut list) = output.callouts {
                        for v in &mut list {
                            v.start.get_or_insert(frame.saturating_sub(1));
                            if v.kind == super::callouts::Kind::Bubble {
                                v.frames.get_or_insert(100);
                            }
                        }
                        self.callouts = list;
                    }
                    self.fx.extend(
                        output
                            .fx
                            .into_iter()
                            .take(128usize.saturating_sub(self.fx.len())),
                    );
                    if let Some(shot) = output.scene {
                        self.scene = Some(shot);
                    }
                    if let Some(line) = output.voice {
                        self.voice = Some(line)
                    }
                    Ok(())
                });
            if let Err(reason) = update {
                self.ground.clear();
                self.callouts.clear();
                let _ = vm.event("@rollback", [0; 5]);
                return Err(reason);
            }
        }
        self.signals = signals;
        Ok(())
    }
    /// Reorder local entries in the owning model. A later UI callback
    /// rebuilds the whole snapshot and must preserve this order.
    pub fn swap_items(&mut self, node: usize, from: i32, to: i32) -> Result<(), String> {
        let widget = self.widgets.get_mut(node).ok_or("missing list")?;
        let valid = |item: i32| (1..=widget.items.len() as i32).contains(&item);
        if !valid(from) || !valid(to) {
            return Err("列表已经变化，请重新拖动".into());
        }
        if let Some(vm) = &mut self.vm {
            // '@' is reserved and cannot start a user widget identifier.
            let args = [node as i64 + 1, from.into(), to.into(), 0, 0];
            let out = parsed(&vm.event("@swap", args)?)?;
            self.widgets = out.nodes;
        } else {
            widget.items.swap((from - 1) as usize, (to - 1) as usize);
        }
        Ok(())
    }
    pub fn interact(&mut self, id: &str, args: [i64; 5]) -> Result<Option<Intent>, String> {
        let vm = self.vm.as_mut().ok_or("inactive presentation callback")?;
        let output = parsed(&vm.event(id, args)?)?;
        self.widgets = output.nodes;
        self.fx.extend(
            output
                .fx
                .into_iter()
                .take(128usize.saturating_sub(self.fx.len())),
        );
        if let Some(line) = output.voice {
            self.voice = Some(line)
        }
        Ok(output.intent)
    }
}

/// Published by Commands.register, consumed by both the HUD and player RPC.
/// The top byte selects the plugin. Low bits 0..1 specify the target type,
/// bit 2 requires an actor, and bit 3 permits an object as the argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandRoute {
    pub slot: u8,
    pub schema: u8,
}

impl CommandRoute {
    const OBJECT_ARGUMENT: u8 = 8;

    pub fn decode(value: i64) -> Option<Self> {
        let [schema, slot] = u16::try_from(value).ok()?.to_le_bytes();
        (slot != 0 && matches!(schema & !Self::OBJECT_ARGUMENT, 0..=2 | 4..=6))
            .then_some(Self { slot, schema })
    }

    pub fn accepts_object(self) -> bool {
        self.schema & Self::OBJECT_ARGUMENT != 0
    }
}

pub fn packet(
    slot: u8,
    name: &str,
    actor: i64,
    kind: u8,
    target: i64,
    arg: i32,
) -> Option<Vec<u8>> {
    if !key(name) || kind > 2 || slot == 0 {
        return None;
    }
    let mut bytes = b"OG\x01".to_vec();
    bytes.extend([slot, kind, name.len() as u8]);
    bytes.extend(actor.to_le_bytes());
    bytes.extend(target.to_le_bytes());
    bytes.extend(arg.to_le_bytes());
    bytes.extend(name.as_bytes());
    Some(bytes)
}
