//! Validate the ability graph when the project is opened, including all
//! cross-references and multiplicative limits on work per activation.
use super::{
    Plugin,
    components::{unique, unit_attr},
    key,
};
use serde_json::Value;
use std::collections::BTreeSet;

type Check = Result<(), String>;
fn fields(v: &Value, allowed: &str) -> Check {
    for name in v.as_object().ok_or("expected an object")?.keys() {
        if !allowed.split_whitespace().any(|field| name == field) {
            return Err(format!("unknown field {name}"));
        }
    }
    Ok(())
}
fn number(v: &Value, name: &str, min: i64, max: i64, default: Option<i64>) -> Result<i64, String> {
    if v.get(name).is_none()
        && let Some(n) = default
    {
        return Ok(n);
    }
    v[name]
        .as_i64()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("expected {name} in {min}..{max}"))
}
fn ident<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v[k].as_str()
        .filter(|s| key(s))
        .ok_or_else(|| format!("expected {k} identifier"))
}
fn one<'a>(v: &'a Value, k: &str, allowed: &str, default: &'a str) -> Result<&'a str, String> {
    if v.get(k).is_none() && !default.is_empty() {
        return Ok(default);
    }
    let value = ident(v, k)?;
    allowed
        .split_whitespace()
        .any(|s| s == value)
        .then_some(value)
        .ok_or_else(|| format!("invalid {k} {value}, expected {allowed}"))
}
fn has(p: &Plugin, group: &str, name: &str) -> Check {
    if !p.data[group][name].is_object() {
        return Err(format!("unknown {group}.{name}"));
    }
    Ok(())
}
fn names(v: &Value, k: &str, n: usize, required: bool) -> Result<Vec<String>, String> {
    if !required && v.get(k).is_none() {
        return Ok(vec![]);
    }
    let list: Vec<String> =
        serde_json::from_value(v[k].clone()).map_err(|_| format!("expected list of {k}"))?;
    if required && list.is_empty() {
        return Err(format!("{k} cannot be empty"));
    }
    unique(&list, n, k)?;
    Ok(list)
}
fn timeline(p: &Plugin, v: &Value, k: &str) -> Check {
    if v.get(k).is_some() {
        has(p, "timelines", ident(v, k)?)?;
    }
    Ok(())
}
fn effect(p: &Plugin, v: &Value) -> Check {
    let kind = ident(v, "kind")?;
    let extra = match kind {
        "damage" | "heal" => {
            number(v, "value", 0, 1_000_000_000, None)?;
            if let Some(s) = v.get("scale") {
                fields(s, "attribute factor")?;
                unit_attr(p, ident(s, "attribute")?)?;
                number(s, "factor", -100_000, 100_000, None)?;
            }
            if kind == "damage" {
                ident(v, "warhead")?;
                "value scale warhead"
            } else {
                "value scale"
            }
        }
        "attribute" => {
            unit_attr(p, ident(v, "attribute")?)?;
            number(v, "value", -1_000_000_000, 1_000_000_000, None)?;
            "value attribute"
        }
        "dispel" => {
            let name = ident(v, "effect")?;
            has(p, "effects", name)?;
            if !matches!(
                p.data["effects"][name]["kind"].as_str(),
                Some("periodic" | "modifier" | "tag")
            ) {
                return Err("dispel needs a timed effect".into());
            }
            "effect"
        }
        "modifier" | "tag" | "periodic" => {
            let duration = number(v, "duration", 1, 1_000_000, None)?;
            let policy = one(v, "policy", "refresh stack ignore", "refresh")?;
            number(
                v,
                "maxStacks",
                1,
                if policy == "stack" { 16 } else { 1 },
                Some(1),
            )?;
            names(v, "tags", 8, kind == "tag")?;
            match kind {
                "modifier" => {
                    unit_attr(p, ident(v, "attribute")?)?;
                    one(v, "operation", "flat percent final", "")?;
                    number(v, "value", -1_000_000, 1_000_000, None)?;
                    "attribute operation value duration policy maxStacks tags"
                }
                "periodic" => {
                    let period = number(v, "period", 1, duration, None)?;
                    if duration / period > 4096 {
                        return Err("too many periodic ticks".into());
                    }
                    for name in names(v, "effects", 4, true)? {
                        has(p, "effects", &name)?;
                        if !matches!(
                            p.data["effects"][&name]["kind"].as_str(),
                            Some("damage" | "heal" | "attribute")
                        ) {
                            return Err("periodic effects require immediate children".into());
                        }
                    }
                    "effects duration period policy maxStacks tags"
                }
                _ => "duration policy maxStacks tags",
            }
        }
        "cue" => {
            ident(v, "cue")?;
            " "
        }
        _ => return Err(format!("unknown effect kind {kind}")),
    };
    fields(v, &format!("kind cue {extra}"))?;
    timeline(p, v, "cue")
}
fn cost(p: &Plugin, v: &Value) -> Check {
    fields(v, "resources attributes ammo money")?;
    number(v, "ammo", 0, 32767, Some(0))?;
    number(v, "money", 0, 1_000_000_000, Some(0))?;
    for group in ["resources", "attributes"] {
        if let Some(d) = v.get(group) {
            let entries = d.as_object().ok_or("expected cost object")?;
            if entries.len() > 8 {
                return Err("too many costs".into());
            }
            for name in entries.keys() {
                has(p, group, name)?;
                if group == "attributes" {
                    unit_attr(p, name)?;
                }
                number(d, name, 1, 1_000_000_000, None)?;
            }
        }
    }
    Ok(())
}
fn ability(p: &Plugin, v: &Value, commands: &mut BTreeSet<String>) -> Check {
    fields(
        v,
        "mode event command target relation shape range radius width angle limit falloff required blocked targetRequired targetBlocked effects cost cooldown charges recharge castTime duration period cue linkCue endCue",
    )?;
    let mode = one(v, "mode", "active passive channel", "active")?;
    let target = one(v, "target", "self unit cell", "self")?;
    let shape = one(v, "shape", "single circle chain cone line", "single")?;
    one(
        v,
        "relation",
        "own friendly ally enemy any neutral",
        "enemy",
    )?;
    let limit = number(
        v,
        "limit",
        1,
        if shape == "single" {
            1
        } else if shape == "chain" {
            12
        } else {
            32
        },
        Some(if shape == "single" { 1 } else { 8 }),
    )?;
    match shape {
        "chain" if target == "unit" => {
            number(v, "radius", 1, 64, None)?;
        }
        "circle" => {
            number(v, "radius", 1, 64, None)?;
        }
        "single" if target != "cell" => {}
        "line" if target != "self" => {
            number(v, "width", 1, 32, None)?;
        }
        "cone" if target != "self" => {
            let angle = number(v, "angle", 1, 180, None)?;
            if vera20k_wasm_ext::geometry::cone_threshold(angle as i32).is_none() {
                return Err("cone angle must be 30/45/60/90/120/180 degrees".into());
            }
        }
        _ => return Err("target and shape do not match".into()),
    }
    for (k, allowed) in [
        ("angle", shape == "cone"),
        ("width", shape == "line"),
        ("radius", matches!(shape, "circle" | "chain")),
        ("falloff", shape == "chain"),
        ("event", mode == "passive"),
        ("duration", mode == "channel"),
        ("period", mode == "channel"),
        ("range", target != "self"),
    ] {
        if v.get(k).is_some() && !allowed {
            return Err(format!("unexpected {k} for {mode}/{target}/{shape}"));
        }
    }
    if target != "self" {
        number(v, "range", 1, 128, None)?;
    }
    if mode == "passive" {
        one(v, "event", "AfterFire AfterDamage OnOrder", "")?;
        if target != "self" || v.get("command").is_some() {
            return Err("passives require self and no command".into());
        }
    }
    if mode == "channel" {
        let duration = number(v, "duration", 2, 36_000, None)?;
        let period = number(v, "period", 1, duration - 1, None)?;
        // The first pulse fires immediately and the end is exclusive.
        if (duration - 1) / period + 1 > 1024 {
            return Err("too many channel ticks".into());
        }
    }
    if v.get("command").is_some() && !commands.insert(ident(v, "command")?.to_owned()) {
        return Err("duplicate command".into());
    }
    number(v, "falloff", 0, 10000, Some(10000))?;
    number(v, "cooldown", 0, 1_000_000, Some(0))?;
    number(v, "castTime", 0, 36_000, Some(0))?;
    let charges = number(v, "charges", 1, 32, Some(1))?;
    if charges > 1 || v.get("recharge").is_some() {
        number(v, "recharge", 1, 1_000_000, None)?;
    }
    for (a, b) in [("required", "blocked"), ("targetRequired", "targetBlocked")] {
        let req = names(v, a, 8, false)?;
        let ban = names(v, b, 8, false)?;
        if req.iter().any(|k| ban.contains(k)) {
            return Err(format!("conflicting {a} and {b}"));
        }
    }
    let effects = names(v, "effects", 8, true)?;
    if effects.len() as i64 * limit > 64 {
        return Err("more than 64 applications per pulse".into());
    }
    for name in effects {
        has(p, "effects", &name)?;
    }
    if let Some(c) = v.get("cost") {
        cost(p, c)?;
    }
    timeline(p, v, "cue")?;
    timeline(p, v, "linkCue")?;
    timeline(p, v, "endCue")
}
pub(super) fn validate(p: &Plugin) -> Check {
    let mut commands = BTreeSet::new();
    let mut cooldowns = BTreeSet::new();
    for group in ["effects", "abilities"] {
        let Some(data) = p.data.get(group) else {
            continue;
        };
        let defs = data
            .as_object()
            .ok_or_else(|| format!("{group}: expected object"))?;
        if defs.len() > 128 {
            return Err(format!("{group}: at most 128 definitions"));
        }
        for (name, v) in defs {
            if !key(name) {
                return Err(format!("invalid {group} id {name}"));
            }
            let check = if group == "effects" {
                effect(p, v)
            } else {
                if !cooldowns.insert(v.get("command").and_then(Value::as_str).unwrap_or(name)) {
                    return Err(format!("abilities.{name}: duplicate cooldown binding"));
                }
                ability(p, v, &mut commands)
            };
            check.map_err(|e| format!("{group}.{name}: {e}"))?;
        }
    }
    Ok(())
}
