//! Compile-time limits apply equally to hand-written and editor-authored
//! data. IDs, not positions or JSON key order, bind the graph edges.
use super::{Plugin, key};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

type Record = Map<String, Value>;
fn obj(v: &Value) -> Result<&Record, String> {
    v.as_object().ok_or_else(|| "expected object".into())
}
fn text<'a>(m: &'a Record, k: &str) -> Result<&'a str, String> {
    m.get(k)
        .and_then(Value::as_str)
        .filter(|v| key(v))
        .ok_or_else(|| format!("expected {k} identifier"))
}
fn int(m: &Record, k: &str, lo: i64, hi: i64) -> Result<i64, String> {
    m.get(k)
        .and_then(Value::as_i64)
        .filter(|v| (lo..=hi).contains(v))
        .ok_or_else(|| format!("expected {k} in {lo}..{hi}"))
}
fn fields(m: &Record, names: &str) -> Result<(), String> {
    for k in m.keys() {
        if !names.split_whitespace().any(|v| k == v) {
            return Err(format!("unknown field {k}"));
        }
    }
    Ok(())
}
fn list<'a>(m: &'a Record, k: &str, max: usize) -> Result<&'a [Value], String> {
    m.get(k)
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty() && a.len() <= max)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("expected 1..{max} {k}"))
}

pub(super) fn validate(p: &Plugin) -> Result<(), String> {
    if let Some(v) = p.data.get("aiScheduler") {
        let limits = obj(v)?;
        fields(limits, "steps maxAgents operations")?;
        for (k, lo, hi) in [
            ("steps", 1, 256),
            ("maxAgents", 1, 4096),
            ("operations", 1000, 250000),
        ] {
            if limits.contains_key(k) {
                int(limits, k, lo, hi)?;
            }
        }
    }
    let mut timelines = BTreeSet::new();
    if let Some(v) = p.data.get("timelines") {
        let defs = obj(v)?;
        if defs.len() > 64 {
            return Err("at most 64 timelines".into());
        }
        for (name, t) in defs {
            if !key(name) {
                return Err("bad timeline name".into());
            }
            timeline(t).map_err(|e| format!("timeline {name}: {e}"))?;
            timelines.insert(name.as_str());
        }
    }
    if let Some(v) = p.data.get("behaviors") {
        let defs = obj(v)?;
        if defs.len() > 32 {
            return Err("at most 32 behaviors".into());
        }
        for (name, t) in defs {
            if !key(name) {
                return Err("bad behavior name".into());
            }
            tree(t, &timelines, p).map_err(|e| format!("behavior {name}: {e}"))?;
        }
    }
    Ok(())
}

fn tree(t: &Value, timelines: &BTreeSet<&str>, p: &Plugin) -> Result<(), String> {
    let tree = obj(t)?;
    fields(tree, "root interval nodes")?;
    let root = text(tree, "root")?;
    if tree.contains_key("interval") {
        int(tree, "interval", 1, 3600)?;
    }
    let mut adjacency = BTreeMap::new();
    for node in list(tree, "nodes", 128)? {
        let m = obj(node)?;
        let id = text(m, "id")?;
        let kind = text(m, "kind")?;
        let mut edges = Vec::new();
        let options = match kind {
            "sequence" | "selector" | "not" | "cooldown" => {
                let max = if matches!(kind, "not" | "cooldown") {
                    1
                } else {
                    24
                };
                for child in list(m, "children", max)? {
                    edges.push(
                        child
                            .as_str()
                            .filter(|s| key(s))
                            .ok_or("invalid child id")?,
                    );
                }
                if kind == "cooldown" {
                    int(m, "frames", 1, 1000000)?;
                    "children frames"
                } else {
                    "children"
                }
            }
            "wait" => {
                int(m, "frames", 1, 1000000)?;
                "frames"
            }
            "healthBelow" => {
                int(m, "percent", 0, 100)?;
                "percent"
            }
            "findEnemy" | "inRange" => {
                int(m, "radius", 1, 128)?;
                if kind == "findEnemy" && m.contains_key("tag") {
                    text(m, "tag")?;
                    "radius tag"
                } else {
                    "radius"
                }
            }
            "cast" | "canCast" => {
                let name = text(m, "name")?;
                let ability = &p.data["abilities"][name];
                if !ability.is_object() || ability["mode"] == "passive" {
                    return Err(format!(
                        "{id} requires an active or channel ability, got {name}"
                    ));
                }
                "name"
            }
            "hasTag" => {
                text(m, "name")?;
                "name"
            }
            "move" | "attackMove" => {
                if let Some(v) = m.get("point") {
                    if !matches!(v.as_str(), Some("home" | "goal" | "target")) {
                        return Err(format!("{id} point must be home, goal or target"));
                    }
                }
                "point"
            }
            "play" => {
                if !timelines.contains(text(m, "name")?) {
                    return Err(format!("{id} unknown timeline"));
                }
                "name"
            }
            "condition" | "action" => {
                text(m, "name")?;
                "name"
            }
            "hasTarget" | "attack" | "guard" | "hunt" => "",
            _ => return Err(format!("{id} unexpected node kind {kind}")),
        };
        fields(m, &format!("id kind {options}")).map_err(|e| format!("{id}: {e}"))?;
        if adjacency.insert(id, edges).is_some() {
            return Err(format!("duplicate node {id}"));
        }
    }
    let mut seen = BTreeSet::new();
    let mut todo = vec![(root, 1)];
    while let Some((id, depth)) = todo.pop() {
        if depth > 24 {
            return Err(format!("too deep at {id}"));
        }
        if !seen.insert(id) {
            return Err(format!("cycle or repeated child {id}"));
        }
        let branches = adjacency
            .get(id)
            .ok_or_else(|| format!("missing node {id}"))?;
        todo.extend(branches.iter().map(|&c| (c, depth + 1)));
    }
    if let Some(k) = adjacency.keys().find(|k| !seen.contains(**k)) {
        return Err(format!("unreachable node {k}"));
    }
    Ok(())
}

fn timeline(v: &Value) -> Result<(), String> {
    let t = obj(v)?;
    fields(t, "duration keys")?;
    let duration = int(t, "duration", 1, 36000)?;
    let mut per_frame = BTreeMap::new();
    for (i, raw) in list(t, "keys", 256)?.iter().enumerate() {
        let m = obj(raw)?;
        let at = int(m, "at", 0, duration)?;
        let count = per_frame.entry(at).or_insert(0);
        *count += 1;
        if *count > 32 {
            return Err(format!("more than 32 keys at frame {at}"));
        }
        let kind = text(m, "kind")?;
        let anchor = m.get("anchor").and_then(Value::as_str).unwrap_or("cell");
        if m.contains_key("anchor") && !matches!(text(m, "anchor")?, "actor" | "target" | "cell") {
            return Err("anchor must be actor, target or cell".into());
        }
        let opts = match kind {
            "anim" | "particle" | "voxel" => {
                text(m, "asset")?;
                "asset"
            }
            "bolt" => {
                if anchor == "actor" {
                    return Err("bolt expects a target or cell anchor".into());
                }
                ""
            }
            "light" => {
                if !matches!(text(m, "size")?, "small" | "medium" | "large") {
                    return Err("unknown flash size".into());
                }
                "size"
            }
            "event" => {
                text(m, "name")?;
                if m.contains_key("value") {
                    int(m, "value", i32::MIN.into(), i32::MAX.into())?;
                }
                "name value"
            }
            "scale" | "rotate" | "alpha" | "afterimage" => {
                if anchor == "cell" {
                    return Err(format!("{kind} requires an actor or target"));
                }
                let frames = int(m, "frames", 1, 3600)?;
                if frames + at > duration {
                    return Err(format!("{kind} extends beyond duration"));
                }
                let (lo, hi) = match kind {
                    "scale" => (1, 400),
                    "rotate" => (-36000, 36000),
                    _ => (0, 100),
                };
                int(m, "from", lo, hi)?;
                if kind != "afterimage" {
                    int(m, "to", lo, hi)?;
                    "frames from to"
                } else {
                    "frames from"
                }
            }
            _ => return Err(format!("unknown key kind {kind}")),
        };
        fields(m, &format!("at kind anchor {opts}")).map_err(|e| format!("key {}: {e}", i + 1))?;
    }
    Ok(())
}
