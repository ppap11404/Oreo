//! The manifest is deliberately small. TOML handles names and requirements,
//! JSON handles structured game data that the visual tools also edit.
use super::{key, read_text};
use semver::{Version, VersionReq};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, path::Path};
use toml_edit::{Document, Item, Table};

#[derive(Debug)]
pub struct Manifest {
    pub id: String,
    pub version: Version,
    pub dependencies: BTreeMap<String, VersionReq>,
    pub conflicts: Vec<String>,
    pub settings: Value,
    pub runtime: BTreeMap<String, String>,
    pub enabled: bool,
    pub budget: i64,
    pub critical: bool,
}

fn check_keys(table: &Table, allowed: &[&str]) -> Result<(), String> {
    for (name, _) in table {
        if !allowed.contains(&name) {
            return Err(format!("unknown manifest key {name:?}"));
        }
    }
    Ok(())
}

fn ident(id: &str) -> Result<String, String> {
    if !key(id)
        || id.bytes().any(|b| b.is_ascii_uppercase())
        || id.contains("..")
        || id.ends_with('.')
    {
        return Err(format!(
            "invalid plugin id {id:?} (expected lowercase ASCII identifier)"
        ));
    }
    Ok(id.to_owned())
}

fn string(name: &str, item: &Item) -> Result<String, String> {
    item.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map(str::to_owned)
        .ok_or_else(|| format!("expected a short string for {name}"))
}

impl Manifest {
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = read_text(path, "plugin.toml", 16384)?;
        Self::parse(&text)
    }

    /// Parse the same normalized input from a frozen editor snapshot.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > 16384 || text.contains('\0') {
            return Err("invalid plugin.toml".into());
        }
        let doc = Document::parse(text).map_err(|e| e.to_string())?;
        let root = doc.as_table();
        check_keys(root, &["plugin", "dependencies", "runtime", "settings"])?;
        let table = |k: &str| {
            root.get(k)
                .map(|item| item.as_table().ok_or_else(|| format!("expected [{k}]")))
                .transpose()
        };
        let meta = table("plugin")?.ok_or("missing [plugin]")?;
        check_keys(
            meta,
            &[
                "id",
                "version",
                "api",
                "conflicts",
                "enabled",
                "budget",
                "critical",
            ],
        )?;
        let field = |k: &str| string(k, meta.get(k).ok_or_else(|| format!("missing plugin.{k}"))?);
        let id = ident(&field("id")?)?;
        let version =
            Version::parse(&field("version")?).map_err(|e| format!("{id} version: {e}"))?;
        let api = field("api")?;
        if api != super::API {
            return Err(format!(
                "{id} requires SDK {api}, supported API is {}",
                super::API
            ));
        }
        let enabled = meta
            .get("enabled")
            .map(|i| i.as_bool().ok_or("enabled must be boolean"))
            .transpose()?
            .unwrap_or(true);
        let critical = meta
            .get("critical")
            .map(|i| i.as_bool().ok_or("critical must be boolean"))
            .transpose()?
            .unwrap_or(false);
        let budget = meta
            .get("budget")
            .map(|i| {
                i.as_integer()
                    .filter(|v| (1000..=500000).contains(v))
                    .ok_or("budget must be 1000..500000")
            })
            .transpose()?
            .unwrap_or(250000);
        let mut conflicts = vec![];
        if let Some(item) = meta.get("conflicts") {
            for name in item.as_array().ok_or("expected an array of conflicts")? {
                conflicts.push(ident(name.as_str().ok_or("expected a conflict name")?)?);
            }
        }
        let mut dependencies = BTreeMap::new();
        if let Some(deps) = table("dependencies")? {
            for (k, item) in deps {
                let req = VersionReq::parse(&string(k, item)?)
                    .map_err(|e| format!("{id} needs {k}: {e}"))?;
                dependencies.insert(ident(k)?, req);
            }
        }
        let mut settings = Map::new();
        if let Some(values) = table("settings")? {
            for (k, v) in values {
                if !key(k) {
                    return Err(format!("invalid setting {k:?}"));
                }
                let value = if let Some(value) = v.as_integer() {
                    Value::from(value)
                } else if let Some(value) = v.as_bool() {
                    Value::from(value)
                } else {
                    Value::from(string(k, v)?)
                };
                settings.insert(k.to_owned(), value);
            }
        }
        let mut runtime = BTreeMap::new();
        if let Some(files) = table("runtime")? {
            check_keys(files, &["simulation", "presentation", "data", "layout"])?;
            for (k, v) in files {
                let file = string(k, v)?;
                let ext = if matches!(k, "simulation" | "presentation") {
                    ".lua"
                } else {
                    ".json"
                };
                if !file.ends_with(ext) {
                    return Err(format!("{k} requires a {ext} file"));
                }
                if file.eq_ignore_ascii_case("studio.json")
                    || runtime
                        .values()
                        .any(|name: &String| name.eq_ignore_ascii_case(&file))
                {
                    return Err(format!(
                        "{id}: use distinct runtime filenames and reserve studio.json for the editor"
                    ));
                }
                runtime.insert(k.to_owned(), file);
            }
        }
        if enabled && runtime.is_empty() {
            return Err("empty [runtime]".into());
        }
        Ok(Self {
            id,
            version,
            dependencies,
            conflicts,
            settings: Value::Object(settings),
            runtime,
            enabled,
            budget,
            critical,
        })
    }
}

/// Kahn, with the lexicographically smallest ready id first. Never depend
/// on directory enumeration, file timestamps, host locale or hash order.
pub(super) fn resolve<T>(
    mut pending: BTreeMap<String, (Manifest, T)>,
) -> Result<Vec<(Manifest, T)>, String> {
    for (m, _) in pending.values() {
        for (name, req) in &m.dependencies {
            let (dep, _) = pending
                .get(name)
                .ok_or_else(|| format!("{} needs missing or disabled {name} {req}", m.id))?;
            if !req.matches(&dep.version) {
                return Err(format!(
                    "{} needs {name} {req}, found {}",
                    m.id, dep.version
                ));
            }
        }
        if let Some(k) = m.conflicts.iter().find(|k| pending.contains_key(*k)) {
            return Err(format!("{} conflicts with {k}", m.id));
        }
    }
    let mut ordered = Vec::with_capacity(pending.len());
    while !pending.is_empty() {
        let id = pending
            .iter()
            .find(|(_, (m, _))| m.dependencies.keys().all(|id| !pending.contains_key(id)))
            .map(|(id, _)| id.clone())
            .ok_or_else(|| {
                format!(
                    "dependency cycle involving {}",
                    pending.keys().cloned().collect::<Vec<_>>().join(", ")
                )
            })?;
        ordered.push(pending.remove(&id).expect("ready id came from pending"));
    }
    Ok(ordered)
}
