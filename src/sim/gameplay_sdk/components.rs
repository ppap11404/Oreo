//! Synchronous, deterministic authoring contracts. The editor and game both
//! use Project::read. Invalid field names and references fail before Lua runs.
use super::{Plugin, key};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const ENGINE_COLUMNS: &[&str] = &[
    "Health",
    "Transform",
    "Controller",
    "Movement",
    "Targeting",
    "Armor",
    "Veterancy",
];

#[derive(Deserialize)]
#[serde(untagged)]
enum Field {
    Fixed(i64),
    Detailed(Bounds),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bounds {
    min: Option<i64>,
    max: Option<i64>,
    initial: Option<i64>,
}
impl Field {
    fn range(&self) -> (i64, i64, i64) {
        match self {
            Self::Fixed(n) => (-1_000_000_000, 1_000_000_000, *n),
            Self::Detailed(b) => (
                b.min.unwrap_or(-1_000_000_000),
                b.max.unwrap_or(1_000_000_000),
                b.initial.unwrap_or(0),
            ),
        }
    }
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Archetype {
    #[serde(rename = "type")]
    kind: Option<String>,
    auto: bool,
    components: BTreeMap<String, BTreeMap<String, i64>>,
    attributes: BTreeMap<String, i64>,
    tags: Vec<String>,
    behavior: Option<String>,
    abilities: Vec<String>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Definitions {
    components: BTreeMap<String, BTreeMap<String, Field>>,
    archetypes: BTreeMap<String, Archetype>,
    tags: Vec<String>,
    #[serde(rename = "statBindings")]
    stat_bindings: BTreeMap<String, String>,
}

pub(super) fn unique(values: &[String], limit: usize, what: &str) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    if values.len() > limit || values.iter().any(|v| !key(v) || !seen.insert(v)) {
        return Err(format!("{what}: expected <= {limit} unique identifiers"));
    }
    Ok(())
}
pub(super) fn unit_attr<'a>(p: &'a Plugin, name: &str) -> Result<&'a Value, String> {
    let attr = &p.data["attributes"][name];
    if !attr.is_object() || attr["scope"].as_str().is_some_and(|s| s != "unit") {
        return Err(format!("expected unit attribute {name}"));
    }
    Ok(attr)
}
pub(super) fn validate(p: &Plugin) -> Result<(), String> {
    let defs: Definitions = serde_json::from_value(p.data.clone())
        .map_err(|e| format!("components/archetypes: {e}"))?;
    if defs.components.len() > 128 || defs.archetypes.len() > 64 || defs.stat_bindings.len() > 6 {
        return Err("too many component types, archetypes or stat bindings".into());
    }
    unique(&defs.tags, 256, "tags")?;
    for (ty, fields) in &defs.components {
        if !key(ty) || ENGINE_COLUMNS.contains(&ty.as_str()) || !(1..=16).contains(&fields.len()) {
            return Err(format!(
                "components.{ty}: expected a non-reserved name and 1..16 fields"
            ));
        }
        for (name, field) in fields {
            let (lo, hi, v) = field.range();
            if !key(name) || lo < -1_000_000_000 || hi > 1_000_000_000 || !(lo..=hi).contains(&v) {
                return Err(format!(
                    "components.{ty}.{name}: invalid name, initial value or bounds"
                ));
            }
        }
    }
    let mut properties = BTreeSet::new();
    for (name, prop) in &defs.stat_bindings {
        let d = unit_attr(p, name)?;
        let (min, max) = match prop.as_str() {
            "SpeedMultiplier"
            | "ArmorMultiplier"
            | "ROFMultiplier"
            | "FirepowerMultiplier"
            | "WeaponRangeMultiplier" => (1, 100_000),
            "WeaponRangeExtra" => (-131_072, 131_072),
            _ => {
                return Err(format!(
                    "statBindings.{name}: unsupported engine property {prop}"
                ));
            }
        };
        if !properties.insert(prop)
            || d["min"].as_i64().unwrap_or(0) < min
            || d["max"].as_i64().unwrap_or(100) > max
        {
            return Err(format!(
                "statBindings.{name}: expected unique {prop} with bounds in {min}..{max}"
            ));
        }
    }
    let mut auto = BTreeSet::new();
    for (id, a) in &defs.archetypes {
        let err = |why: &str| format!("archetypes.{id}: {why}");
        if !key(id) || a.kind.as_deref().is_some_and(|s| !key(s)) || a.auto && a.kind.is_none() {
            return Err(err("invalid id or type"));
        }
        if a.auto
            && (!auto.insert(a.kind.as_ref().unwrap().to_ascii_uppercase()) || auto.len() > 16)
        {
            return Err(err("auto requires a distinct type, at most 16"));
        }
        if a.components.len() > 32 || a.attributes.len() > 16 {
            return Err(err("too many starting fields"));
        }
        unique(&a.tags, 32, "tags").map_err(|s| err(&s))?;
        unique(&a.abilities, 32, "abilities").map_err(|s| err(&s))?;
        for name in &a.abilities {
            if !p.data["abilities"][name].is_object() {
                return Err(err(&format!("unknown ability {name}")));
            }
        }
        if let Some(tree) = &a.behavior {
            if !p.data["behaviors"][tree].is_object() {
                return Err(err("unknown behavior"));
            }
        }
        for (ty, values) in &a.components {
            let Some(fields) = defs.components.get(ty) else {
                return Err(err(&format!("unknown component {ty}")));
            };
            for (name, v) in values {
                let Some(field) = fields.get(name) else {
                    return Err(err(&format!("unknown field {ty}.{name}")));
                };
                let (lo, hi, _) = field.range();
                if !(lo..=hi).contains(v) {
                    return Err(err(&format!("{ty}.{name} out of bounds")));
                }
            }
        }
        for (name, value) in &a.attributes {
            let attr = unit_attr(p, name).map_err(|s| err(&s))?;
            let range = attr["min"].as_i64().unwrap_or(0)..=attr["max"].as_i64().unwrap_or(100);
            if !range.contains(value) {
                return Err(err(&format!("{name} out of bounds")));
            }
        }
    }
    Ok(())
}
