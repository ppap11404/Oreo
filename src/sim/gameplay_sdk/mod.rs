//! Desktop gameplay packages. The match receives a canonical, self-contained
//! Lua source bundle. No file I/O, clock, UI or directory lookup during play.
//! Replays and saves use exactly those bytes, even if the mod changes.
mod abilities;
#[cfg(not(target_arch = "wasm32"))]
pub mod authoring;
#[cfg(not(target_arch = "wasm32"))]
pub mod callouts;
#[cfg(not(target_arch = "wasm32"))]
pub mod check;
#[cfg(not(target_arch = "wasm32"))]
pub mod compiled;
mod components;
mod graphs;
#[cfg(not(target_arch = "wasm32"))]
pub mod ground;
mod manifest;
pub(crate) mod mode;
pub mod notifications;
#[cfg(not(target_arch = "wasm32"))]
pub mod presentation;
pub mod scene;
#[cfg(not(target_arch = "wasm32"))]
pub mod story_check;
pub use manifest::Manifest;
use serde_json::Value;
use std::{collections::BTreeMap, fmt::Write as _, fs, io::Read as _, path::Path};

pub const API: &str = "1.0";
const MAX_PLUGINS: usize = 32;
const MAX_FILE: usize = 256 * 1024;
const MAX_PROJECT: usize = 1024 * 1024;
const FRAMEWORK: &str = concat!(
    include_str!("runtime.lua"),
    "\n",
    include_str!("events.lua"),
    "\n",
    include_str!("timers.lua"),
    "\n",
    include_str!("attributes.lua"),
    "\n",
    include_str!("commands.lua"),
    "\n",
    include_str!("modes.lua"),
    "\n",
    include_str!("timeline.lua"),
    "\n",
    include_str!("behavior.lua"),
    "\n",
    include_str!("entities.lua"),
    "\n",
    include_str!("targets.lua"),
    "\n",
    include_str!("effects.lua"),
    "\n",
    include_str!("abilities.lua"),
    "\n",
);

fn key(s: &str) -> bool {
    s.len() <= 48
        && s.starts_with(|c: char| c.is_ascii_alphabetic())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn plain(path: &Path) -> Result<fs::Metadata, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(format!("reparse point forbidden: {}", path.display()));
        }
    }
    if meta.file_type().is_symlink() {
        return Err(format!("symlink forbidden: {}", path.display()));
    }
    Ok(meta)
}

fn read_text(dir: &Path, name: &str, limit: usize) -> Result<String, String> {
    let mut path = dir.to_path_buf();
    if name.len() > 128 || name.split('/').count() > 3 {
        return Err(format!("invalid path {name:?}"));
    }
    for part in name.split('/') {
        if !key(part) || part.ends_with('.') || part.contains("..") {
            return Err(format!("invalid path {name:?}"));
        }
        path.push(part);
        plain(&path)?;
    }
    let meta = plain(&path)?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(format!(
            "{name} is not a regular file of at most {limit} bytes"
        ));
    }
    let mut s = String::new();
    fs::File::open(&path)
        .and_then(|file| file.take(limit as u64 + 1).read_to_string(&mut s))
        .map_err(|e| format!("{name}: {e}"))?;
    if s.len() > limit || s.trim().is_empty() || s.contains('\0') {
        return Err(format!("invalid {name}"));
    }
    Ok(s.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

#[derive(Debug)]
pub struct Plugin {
    pub id: String,
    pub version: String,
    pub settings: Value,
    pub data: Value,
    pub layout: Value,
    pub simulation: Option<String>,
    pub presentation: Option<String>,
    dependencies: Vec<String>,
    budget: i64,
    critical: bool,
}

#[derive(Debug, Default)]
pub struct Project {
    pub plugins: Vec<Plugin>,
    /// Relative paths below the mod with ASCII case folded to uppercase.
    /// Only declared HUD files and editor coordinates qualify.
    pub local_files: std::collections::BTreeSet<String>,
}

impl Project {
    /// Filter only files belonging to a validated loose SDK project. A
    /// candidate must still match what the original file scan observed.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn is_local_file(&self, root: &Path, path: &str, digest: &[u8; 32]) -> bool {
        if self.local_files.contains(&path.to_ascii_uppercase()) {
            return true;
        }
        let Some(case) = authoring::Case::path(path) else {
            return false;
        };
        let at = root.join(path);
        if self.plugins.is_empty()
            || !at
                .parent()
                .is_some_and(|p| plain(p).is_ok_and(|m| m.is_dir()))
            || !plain(&at).is_ok_and(|m| m.is_file() && m.len() <= authoring::LIMIT as u64)
        {
            return false;
        }
        let mut bytes = Vec::new();
        fs::File::open(&at)
            .and_then(|f| f.take(authoring::LIMIT as u64 + 1).read_to_end(&mut bytes))
            .is_ok()
            && crate::util::sha256::sha256_bytes(&bytes) == *digest
            && case.recognizes(&bytes, |id| self.plugins.iter().any(|p| p.id == id))
    }

    pub fn read(root: &Path) -> Result<Self, String> {
        let dir = root.join("Plugins");
        if !dir.try_exists().map_err(|e| e.to_string())? {
            return Ok(Self::default());
        }
        plain(&dir)?;
        let mut discovered = BTreeMap::new();
        let mut folders = fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .take(257)
            .map(|e| e.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        if folders.len() > 256 {
            return Err("too many entries in Plugins".into());
        }
        folders.sort();
        for path in folders {
            if !plain(&path)?.is_dir() {
                continue;
            }
            if !path
                .join("plugin.toml")
                .try_exists()
                .map_err(|e| e.to_string())?
            {
                continue;
            }
            let m = Manifest::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if !m.enabled {
                continue;
            }
            let id = m.id.clone();
            if id == "oreo.legacy" || discovered.insert(id.clone(), (m, path)).is_some() {
                return Err(format!("duplicate or reserved id {id}"));
            }
            if discovered.len() > MAX_PLUGINS {
                return Err(format!("at most {MAX_PLUGINS} active plugins"));
            }
        }
        let mut project = Project::default();
        let mut size = 0;
        for (m, path) in manifest::resolve(discovered)? {
            let folder = path
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or("expected UTF-8 plugin folder")?;
            for name in ["presentation", "layout"]
                .into_iter()
                .filter_map(|role| m.runtime.get(role).map(String::as_str))
                .chain(["studio.json"])
            {
                project
                    .local_files
                    .insert(format!("Plugins/{folder}/{name}").to_ascii_uppercase());
            }
            let mut text = |kind: &str| -> Result<Option<String>, String> {
                let Some(file) = m.runtime.get(kind) else {
                    return Ok(None);
                };
                let value = read_text(&path, file, MAX_FILE)
                    .map_err(|e| format!("{} {kind}: {e}", m.id))?;
                size += value.len();
                if size > MAX_PROJECT {
                    return Err("gameplay project exceeds 1 MiB".into());
                }
                if file.ends_with(".lua") {
                    #[cfg(not(target_arch = "wasm32"))]
                    vera20k_wasm_ext::check_lua(&value)
                        .map_err(|e| format!("{}/{file}: {e}", m.id))?;
                }
                Ok(Some(value))
            };
            let simulation = text("simulation")?;
            let presentation = text("presentation")?;
            let mut json = |kind: &str, default: Value| -> Result<Value, String> {
                let Some(src) = text(kind)? else {
                    return Ok(default);
                };
                let value: Value =
                    serde_json::from_str(&src).map_err(|e| format!("{} {kind}: {e}", m.id))?;
                check_value(&value, 0).map_err(|e| format!("{} {kind}: {e}", m.id))?;
                Ok(value)
            };
            let data = json("data", serde_json::json!({}))?;
            let layout = json("layout", serde_json::json!([]))?;
            if !data.is_object() || !layout.is_array() {
                return Err(format!("{} expects data object and layout array", m.id));
            }
            project.plugins.push(Plugin {
                id: m.id,
                version: m.version.to_string(),
                settings: m.settings,
                data,
                layout,
                simulation,
                presentation,
                dependencies: m.dependencies.into_keys().collect(),
                budget: m.budget,
                critical: m.critical,
            });
        }
        mode::validate(&project.plugins)?;
        for p in &project.plugins {
            graphs::validate(p).map_err(|e| format!("{}: {e}", p.id))?;
            components::validate(p).map_err(|e| format!("{}: {e}", p.id))?;
            abilities::validate(p).map_err(|e| format!("{}: {e}", p.id))?;
        }
        Ok(project)
    }

    /// A project without plugins still uses the original standalone mod path.
    pub fn bundle(&self, legacy: Option<&[u8]>) -> Result<Option<Vec<u8>>, String> {
        self.bundle_for(legacy, None)
    }

    fn bundle_for(
        &self,
        legacy: Option<&[u8]>,
        campaign: Option<&str>,
    ) -> Result<Option<Vec<u8>>, String> {
        use crate::map::ext_module_pack::lua;
        if self.plugins.is_empty() {
            return legacy.map(lua::mod_source).transpose();
        }
        #[cfg(target_arch = "wasm32")]
        return Err("Gameplay SDK requires desktop Oreo".into());
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut source = String::from_utf8(vera20k_wasm_ext::GAMEPLAY_HEADER.to_vec()).unwrap();
            source.push_str(&mode::validate(&self.plugins)?.line());
            if let Some(owner) = campaign {
                source.push_str(&compiled::flow_slot(owner)?);
            }
            // Reserve before any top-level plugin code can queue work. The
            // distribution is independent of load order and runtime failures.
            let slots = self.plugins.len() + usize::from(legacy.is_some());
            writeln!(source, "local sdk_plugin_slots={slots}").unwrap();
            source.push_str(&FRAMEWORK.replace("\r\n", "\n"));
            source.push('\n');
            for p in &self.plugins {
                let spec = serde_json::json!({
                    "id":p.id, "version":p.version, "settings":p.settings, "data":p.data,
                    "dependencies":p.dependencies, "budget":p.budget, "critical":p.critical
                });
                let bound = campaign == Some(p.id.as_str());
                source.push_str(if bound {
                    "do local owner="
                } else {
                    "register("
                });
                lua_value(&spec, &mut source);
                source.push_str(if bound {
                    "\nowner.data.flow=sdk_flow_data\nregister(owner,"
                } else {
                    ","
                });
                quote(p.simulation.as_deref().unwrap_or(""), &mut source);
                source.push_str(if bound { ") end\n" } else { ")\n" });
            }
            if let Some(bytes) = legacy {
                let text = std::str::from_utf8(bytes)
                    .map_err(|_| "rules.lua must be UTF-8")?
                    .trim_start_matches('\u{feff}');
                vera20k_wasm_ext::check_lua(text)?;
                source.push_str("register({id='oreo.legacy',version='1.0.0',settings={},data={},dependencies={},budget=500000},");
                quote(&text.replace("\r\n", "\n"), &mut source);
                source.push_str(")\n");
            }
            source.push_str("ready()\n");
            if source.len() > lua::MAX_MOD_BYTES {
                return Err("compiled gameplay rules exceed 1 MiB".into());
            }
            vera20k_wasm_ext::check_lua(&source)?;
            Ok(Some(
                [vera20k_wasm_ext::NATIVE_LUA_TAG, source.as_bytes()].concat(),
            ))
        }
    }
}

fn check_value(v: &Value, depth: u8) -> Result<(), String> {
    if depth > 24 {
        return Err("too many nested objects".into());
    }
    match v {
        Value::Null => return Err("use omitted fields instead of null".into()),
        Value::Number(n) if !n.is_i64() => return Err("only signed integers are supported".into()),
        Value::String(s) if s.len() > 4096 || s.contains('\0') => {
            return Err("invalid string".into());
        }
        Value::Object(m) => {
            for (k, v) in m {
                if k.len() > 96 || k.contains('\0') {
                    return Err("invalid field".into());
                }
                check_value(v, depth + 1)?;
            }
        }
        Value::Array(a) => {
            for v in a {
                check_value(v, depth + 1)?;
            }
        }
        _ => (),
    }
    Ok(())
}

// No executable interpolations. Escaped text is parsed as a string first,
// then compiled as a separate text-only chunk with a private environment.
pub fn quote(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => {
                let _ = write!(out, "\\{:03}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn lua_value(v: &Value, out: &mut String) {
    match v {
        Value::String(s) => quote(s, out),
        Value::Array(a) => {
            out.push('{');
            for value in a {
                lua_value(value, out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Object(m) => {
            out.push('{');
            for (key, v) in m.iter().collect::<BTreeMap<_, _>>() {
                out.push('[');
                quote(key, out);
                out.push_str("]=");
                lua_value(v, out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Number(n) if n.as_i64() == Some(i64::MIN) => {
            out.push_str("(-9223372036854775807-1)")
        }
        Value::Null => out.push_str("nil"),
        _ => out.push_str(&v.to_string()),
    }
}

#[cfg(all(test, tests_sim_c_g, not(target_arch = "wasm32")))]
mod kit_tests;
#[cfg(all(test, tests_sim_c_g, not(target_arch = "wasm32")))]
mod tests;
