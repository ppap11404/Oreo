//! Typed, plugin-qualified references. Keep the full-suite fallback for
//! arbitrary Lua expressions and computed names.
use super::*;
use content::Image;
const GROUPS: &[&str] = &[
    "components",
    "attributes",
    "resources",
    "archetypes",
    "effects",
    "abilities",
    "behaviors",
    "timelines",
    "statBindings",
];

#[derive(Default)]
pub(super) struct Graph {
    definitions: BTreeMap<String, Value>,
    users: BTreeMap<String, BTreeSet<String>>,
    paths: BTreeMap<(String, String), BTreeSet<String>>,
    lua: BTreeSet<String>,
}

fn reference(v: &Value, k: &str) -> Option<&'static str> {
    Some(match k {
        "effects" | "effect" => "effects",
        "cue" | "linkCue" | "endCue" => "timelines",
        "ability" | "abilities" => "abilities",
        "behavior" => "behaviors",
        "archetype" => "archetypes",
        "attribute" => "attributes",
        "tags" | "tag" | "required" | "blocked" | "targetRequired" | "targetBlocked" => "tags",
        "name" => match v["kind"]
            .as_str()
            .or_else(|| v["metric"].as_str())
            .or_else(|| v["op"].as_str())?
        {
            "cast" | "canCast" | "grant" | "granted" | "casting" | "cancel" | "revoke"
            | "cooldown" | "charges" | "capacity" | "recharge" => "abilities",
            "hasTag" | "tag" | "untag" => "tags",
            "play" => "timelines",
            "attribute" | "attributeBase" => "attributes",
            "resource" => "resources",
            "component" => "components",
            "effect" | "dispel" => "effects",
            "ai" if v.get("metric").is_none() => "behaviors",
            _ => return None,
        },
        _ => return None,
    })
}
impl Graph {
    fn link(&mut self, target: String, from: &str, path: &str) {
        self.users
            .entry(target.clone())
            .or_default()
            .insert(from.into());
        self.paths
            .entry((target, from.into()))
            .or_default()
            .insert(path.into());
    }
    fn refs(&mut self, id: &str, from: &str, v: &Value, path: &str) {
        let record = |name: &str| format!("{path}/{name}");
        match v {
            Value::Object(o) => {
                for (k, x) in o {
                    if k == "name"
                        && v["metric"] == "event"
                        && let Some((kind, key)) = x.as_str().and_then(|n| n.split_once('.'))
                    {
                        let group = if kind.starts_with("OnAbility") || kind == "OnChargeRestored" {
                            Some("abilities")
                        } else if kind.starts_with("OnEffect") {
                            Some("effects")
                        } else {
                            None
                        };
                        if let Some(group) = group {
                            self.link(format!("{id}/{group}/{key}"), from, &record(k));
                        }
                    }
                    if let Some(group) = reference(v, k) {
                        for n in x
                            .as_str()
                            .into_iter()
                            .chain(x.as_array().into_iter().flatten().filter_map(Value::as_str))
                        {
                            self.link(format!("{id}/{group}/{n}"), from, &record(k));
                        }
                    }
                    if matches!(k.as_str(), "attributes" | "resources" | "components")
                        && let Some(m) = x.as_object()
                    {
                        for n in m.keys() {
                            self.link(format!("{id}/{k}/{n}"), from, &format!("{path}/{k}/{n}"));
                        }
                    }
                    if k == "command"
                        && let Some(n) = x.as_str()
                    {
                        let cmd = format!("{id}/commands/{n}");
                        if from.starts_with(&format!("{id}/abilities/")) {
                            self.link(from.into(), &cmd, &record(k));
                        } else {
                            self.link(cmd, from, &record(k));
                        }
                    }
                    if matches!(k.as_str(), "image" | "asset" | "warhead" | "type")
                        && let Some(n) = x.as_str()
                    {
                        self.link(format!("@{k}/{n}"), from, &record(k));
                    }
                    self.refs(id, from, x, &record(k));
                }
            }
            Value::Array(items) => {
                for (i, x) in items.iter().enumerate() {
                    self.refs(id, from, x, &format!("{path}/{i}"));
                }
            }
            _ => (),
        }
    }
    pub fn new(image: &Image) -> Result<Self> {
        let mut g = Self::default();
        for (id, roles) in &image.roles {
            for (role, file) in roles {
                if !image.files.contains_key(file) {
                    continue;
                }
                let from = format!("{id}/@{role}");
                match role.as_str() {
                    "manifest" => {
                        let manifest =
                            Manifest::parse(&image.text(file)?).map_err(anyhow::Error::msg)?;
                        ensure!(
                            manifest.id == *id,
                            "manifest id changed while reading {file}"
                        );
                        let mut requirements = BTreeMap::new();
                        for (required, version) in manifest.dependencies {
                            g.link(
                                format!("{required}/@manifest"),
                                &from,
                                &format!("/dependencies/{required}"),
                            );
                            requirements.insert(required, version.to_string());
                        }
                        for name in manifest.runtime.keys() {
                            g.link(format!("{id}/@{name}"), &from, &format!("/runtime/{name}"));
                        }
                        g.definitions.insert(from,json!({"sha256":sha256_hex(&image.files[file]),
                            "version":manifest.version.to_string(),"dependencies":requirements,
                            "conflicts":manifest.conflicts,"runtime":manifest.runtime,"settings":manifest.settings,
                            "budget":manifest.budget,"critical":manifest.critical}));
                    }
                    "data" => {
                        g.definitions
                            .insert(from, json!(sha256_hex(&image.files[file])));
                        let data = image.json(id, role)?;
                        for (group, values) in data.as_object().context("data must be an object")? {
                            let group_key = format!("{id}/{group}");
                            if GROUPS.contains(&group.as_str())
                                && let Some(items) = values.as_object()
                            {
                                for (n, v) in items {
                                    let key = format!("{group_key}/{n}");
                                    if group == "statBindings" {
                                        g.link(format!("{id}/attributes/{n}"), &key, "");
                                    }
                                    g.refs(id, &key, v, "");
                                    g.definitions.insert(key, v.clone());
                                }
                            } else {
                                if group == "tags"
                                    && let Some(items) = values.as_array()
                                {
                                    for t in items.iter().filter_map(Value::as_str) {
                                        g.definitions.insert(format!("{id}/tags/{t}"), json!(true));
                                    }
                                }
                                g.definitions.insert(group_key, values.clone());
                            }
                        }
                    }
                    "layout" => {
                        let layout = image.json(id, role)?;
                        g.refs(id, &from, &layout, "");
                        g.definitions.insert(from, layout);
                    }
                    "simulation" | "presentation" => {
                        g.lua.insert(from.clone());
                        g.definitions
                            .insert(from, json!(sha256_hex(&image.files[file])));
                    }
                    _ => {
                        g.definitions
                            .insert(from, json!(sha256_hex(&image.files[file])));
                    }
                }
            }
        }
        for (path, v) in &image.files {
            if path.starts_with("Scenarios/") {
                let data: Value = serde_json::from_str(&normalized(v)?)?;
                let owner = field(&data, "plugin")?;
                g.link(format!("{owner}/@manifest"), path, "/plugin");
                g.refs(owner, path, &data, "");
                g.definitions.insert(path.clone(), json!(sha256_hex(v)));
                if let Some(map) = data["map"]
                    .as_str()
                    .and_then(|s| s.strip_prefix("project/"))
                {
                    g.link(format!("Maps/{map}"), path, "/map");
                }
            } else if !path.starts_with("Plugins/") {
                g.definitions.insert(path.clone(), json!(sha256_hex(v)));
                if !path.contains('/') {
                    g.link(path.clone(), &format!("@image/{path}"), "");
                }
            }
        }
        ensure!(
            g.definitions.len() <= 32768 && g.paths.len() <= 65536,
            "dependency graph too large"
        );
        Ok(g)
    }
    pub fn inspect(&self, p: &Value) -> Result<Value> {
        if p.get("target").is_none() {
            return Ok(
                json!({"objects":self.definitions.keys().collect::<Vec<_>>(),"edges":self.paths.len(),
                "dynamicLua":self.lua,"precision":"structured references only. Dynamic callbacks require regression tests."}),
            );
        }
        let target = field(p, "target")?;
        let edge = |other: &str, paths: &BTreeSet<String>| json!({"object":other,"paths":paths});
        let mut uses = Vec::new();
        let mut used_by = Vec::new();
        for ((to, from), paths) in &self.paths {
            if from == target {
                uses.push(edge(to, paths));
            }
            if to == target {
                used_by.push(edge(from, paths));
            }
        }
        ensure!(
            !uses.is_empty() || !used_by.is_empty() || self.definitions.contains_key(target),
            "unknown object"
        );
        Ok(
            json!({"target":target,"value":self.definitions.get(target),"uses":uses,"usedBy":used_by,
            "impact":self.impact(self,BTreeSet::from([target.to_owned()]))}),
        )
    }
    pub fn changes(&self, next: &Graph) -> Value {
        let delta = self
            .definitions
            .keys()
            .chain(next.definitions.keys())
            .filter(|k| self.definitions.get(*k) != next.definitions.get(*k))
            .cloned()
            .collect();
        self.impact(next, delta)
    }
    fn impact(&self, next: &Graph, changes: BTreeSet<String>) -> Value {
        let mut visited = changes.clone();
        let mut stack: Vec<_> = changes.iter().cloned().collect();
        while let Some(key) = stack.pop() {
            for graph in [self, next] {
                if let Some(users) = graph.users.get(&key) {
                    for name in users {
                        if visited.insert(name.clone()) {
                            stack.push(name.clone());
                        }
                    }
                }
            }
        }
        let tests = visited
            .iter()
            .filter(|k| k.starts_with("Scenarios/"))
            .collect::<Vec<_>>();
        json!({"changed":changes,"affected":visited,"scenarios":tests,
            "dynamicLua":self.lua.union(&next.lua).collect::<Vec<_>>(),"requireFullSuite":true})
    }
}
