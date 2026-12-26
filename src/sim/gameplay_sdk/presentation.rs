//! The client is free to reload presentation. It never shares the match VM.
use super::{Plugin, key, lua_value};
use serde::Deserialize;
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
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Intent {
    pub command: String,
    pub arg: i32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    nodes: Vec<Widget>,
    intent: Option<Intent>,
}

fn parsed(text: &str) -> Result<Output, String> {
    let result: Output = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if result.nodes.len() > 128 {
        return Err("more than 128 widgets".into());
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
            let valid = b.split_once('.').is_some_and(|(prefix, k)| {
                matches!(prefix, "unit" | "house" | "global")
                    && k.len() <= 112
                    && k.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            });
            if !valid && !matches!(b.as_str(), "frame" | "selection" | "health" | "strength") {
                return Err(error(&format!("invalid binding {b}")));
            }
        }
    }
    if result.intent.as_ref().is_some_and(|i| !key(&i.command)) {
        return Err("invalid UI intent".into());
    }
    Ok(result)
}

pub struct Hud {
    pub widgets: Vec<Widget>,
    pub id: String,
    vm: Option<PresentationLua>,
}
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
            script.push_str("\nlocal function build()\n");
            script.push_str(src);
            script.push_str("\nend\nbuild()\n");
        }
        script.push_str("\nreturn snapshot()");
        script
    }
    pub(super) fn load_source(id: &str, script: &str) -> Result<Self, String> {
        let (vm, output) = PresentationLua::load(script)?;
        let output = parsed(&output)?;
        let active = output.nodes.iter().any(|w| w.callback);
        Ok(Self {
            widgets: output.nodes,
            id: id.to_owned(),
            vm: active.then_some(vm),
        })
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
        Ok(output.intent)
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
