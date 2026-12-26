//! A content identity covers everything published, plus editor metadata and
//! acceptance tests. It's intentionally stronger than the Studio text revision.
use super::*;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use std::sync::Arc;
type Blob = Arc<[u8]>;
pub(super) const TOTAL: usize = 512 << 20;
pub(super) const SINGLE: usize = 128 << 20;
#[derive(Clone, Default)]
pub(in super::super) struct Image {
    pub files: BTreeMap<String, Blob>,
    pub roles: BTreeMap<String, BTreeMap<String, String>>,
}

pub(super) fn name(s: &str) -> Result<&str> {
    let base = s.split('.').next().unwrap().trim_end().to_ascii_uppercase();
    ensure!(
        safe_component(s)
            && !s.contains("..")
            && !s.contains('~')
            && !matches!(
                base.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONOUT$" | "CONIN$"
            )
            && !["COM", "LPT"]
                .iter()
                .any(|p| base
                    .strip_prefix(p)
                    .is_some_and(|n| n.chars().count() == 1 && n.chars().all(char::is_numeric))),
        "invalid name {s:?}"
    );
    Ok(s)
}
pub(super) fn safe(key: &str) -> Result<()> {
    ensure!(
        key.len() <= 512 && key.split('/').count() <= 6,
        "path length exceeded"
    );
    for piece in key.split('/') {
        name(piece)?;
    }
    Ok(())
}
fn path_key(p: &Path) -> Result<String> {
    let key = p
        .to_str()
        .context("non-UTF8 project path")?
        .replace('\\', "/");
    safe(&key)?;
    Ok(key)
}
fn ident(s: &str) -> Result<&str> {
    ensure!(
        s.len() <= 48
            && s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)),
        "bad identifier {s}"
    );
    Ok(s)
}
pub(super) fn digest(parts: impl IntoIterator<Item = impl AsRef<[u8]>>) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        let bytes = part.as_ref();
        hash.update(&(bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    digest_hex(hash.finalize())
}
impl Image {
    pub fn read(ws: &Workspace) -> Result<Self> {
        let doc = Document::read(&ws.root)?;
        let mut files = Self::default();
        for plugin in &doc.plugins {
            let folder = field(plugin, "folder")?;
            let id = field(plugin, "id")?;
            let mut roles = BTreeMap::new();
            for ((f, r), p) in &doc.roles {
                if f == folder {
                    roles.insert(r.clone(), path_key(p)?);
                }
            }
            roles.insert("manifest".into(), format!("Plugins/{folder}/plugin.toml"));
            ensure!(
                files.roles.insert(id.into(), roles).is_none(),
                "duplicate plugin id {id}"
            );
        }
        for (k, v) in &doc.files {
            files.put(path_key(k)?, v.as_slice().into())?;
        }
        for rel in ws.extra(&doc, true)? {
            let key = path_key(&rel)?;
            if !files.files.contains_key(&key) {
                let path = ws.root.join(rel);
                ensure!(
                    plain(&path)?.len() <= files.remaining() as u64,
                    "content exceeds budget"
                );
                files.put(key, read_bounded(&path, SINGLE)?.into())?;
            }
        }
        for (f, p) in ws.plans()? {
            files.put(
                format!("Scenarios/{}", name(&f)?),
                read_bounded(&p, 128 << 10)?.into(),
            )?;
        }
        Ok(files)
    }
    fn remaining(&self) -> usize {
        TOTAL.saturating_sub(self.files.values().map(|v| v.len()).sum::<usize>())
    }
    fn put(&mut self, key: String, data: Blob) -> Result<()> {
        safe(&key)?;
        let existing = self.files.get(&key);
        ensure!(
            data.len() <= SINGLE
                && data.len() <= self.remaining() + existing.map_or(0, |b| b.len()),
            "project size exceeded"
        );
        ensure!(
            existing.is_some()
                || (self.files.len() < 2048
                    && !self.files.keys().any(|k| k.eq_ignore_ascii_case(&key))),
            "ambiguous path or file limit: {key}"
        );
        self.files.insert(key, data);
        Ok(())
    }
    pub fn capture(&self, filter: impl Fn(&str) -> bool) -> String {
        let mut hash = Sha256::new();
        for (k, v) in &self.files {
            if !filter(k) {
                continue;
            }
            hash.update(&(k.len() as u64).to_le_bytes());
            hash.update(k.as_bytes());
            hash.update(&(v.len() as u64).to_le_bytes());
            hash.update(v);
        }
        digest_hex(hash.finalize())
    }
    pub fn revision(&self) -> String {
        self.capture(|_| true)
    }
    pub fn acceptance(&self) -> String {
        self.capture(|key| key.starts_with("Scenarios/"))
    }
    pub fn text(&self, k: &str) -> Result<String> {
        normalized(
            self.files
                .get(k)
                .with_context(|| format!("unknown file {k}"))?,
        )
    }
    pub fn role(&self, id: &str, role: &str) -> Result<&str> {
        self.roles
            .get(id)
            .and_then(|v| v.get(role))
            .map(String::as_str)
            .with_context(|| format!("{id} has no role {role}"))
    }
    pub fn json(&self, id: &str, role: &str) -> Result<Value> {
        let path = self.role(id, role)?;
        serde_json::from_str(&self.text(path)?).with_context(|| format!("parse {path}"))
    }
    pub fn write_json(&mut self, path: String, v: &Value) -> Result<()> {
        let mut bytes = serde_json::to_vec_pretty(v)?;
        bytes.push(b'\n');
        ensure!(bytes.len() <= LIMIT, "JSON role exceeds 256 KiB");
        self.put(path, bytes.into())
    }
    pub fn stage(&self, root: &Path) -> Result<()> {
        for (path, bytes) in &self.files {
            safe(path)?;
            put_file(root, Path::new(path), bytes)?;
        }
        Ok(())
    }
    /// Only the verified executable and the original output directory carry
    /// over. No method can supply a different binary or output path.
    pub fn isolated(&self, ws: &Workspace) -> Result<(tempfile::TempDir, Workspace)> {
        let tmp = ws.validation_dir(&std::env::temp_dir())?;
        let root = tmp.path().join("Mods").join(&ws.name);
        self.stage(&root)?;
        let mut staged = Workspace::open(&root, None, false)?;
        staged.game = ws.game.clone();
        staged.report_root = Some(ws.output()?);
        let image = Self::read(&staged)?;
        ensure!(
            image.files == self.files && image.roles == self.roles,
            "incomplete isolated image"
        );
        Ok((tmp, staged))
    }
    pub fn check(&self, ws: &Workspace) -> Result<String> {
        let tmp = ws.validation_dir(&std::env::temp_dir())?;
        let path = tmp.path().join("Candidate");
        self.stage(&path)?;
        let candidate = Workspace::open(&path, None, false)?;
        let result = validate_directory(&path).map_err(anyhow::Error::msg)?;
        let after = Self::read(&candidate)?;
        ensure!(
            after.files == self.files && after.roles == self.roles,
            "transaction would leave missing, untracked or remapped files. Declare all assets and keep runtime paths"
        );
        let mut maps = BTreeSet::new();
        let definitions = Document::read(&candidate.root)?;
        for (f, body) in &self.files {
            if !f.starts_with("Scenarios/") {
                continue;
            }
            let plan = scenario::Trial::parse(body).with_context(|| format!("scenario {f}"))?;
            plan.validate_names(&definitions)
                .with_context(|| format!("scenario {f}"))?;
            self.role(&plan.plugin, "simulation")
                .with_context(|| format!("scenario {f}"))?;
            if maps.insert(plan.map.clone()) {
                let from = if plan.map.starts_with("game/") {
                    ws
                } else {
                    &candidate
                };
                let raw = from
                    .map_bytes(&plan.map)
                    .with_context(|| format!("scenario {f}: unavailable map {}", plan.map))?;
                let loaded = vera20k_core::map::map_file::MapFile::from_bytes(&raw)
                    .context("bad scenario map")?;
                ensure!(
                    loaded.waypoints.contains_key(&0) && loaded.waypoints.contains_key(&1),
                    "scenario {f} requires waypoints 0 and 1"
                );
            }
        }
        Ok(result)
    }
    pub fn diffs(&self, next: &Image) -> BTreeSet<String> {
        self.files
            .keys()
            .chain(next.files.keys())
            .filter(|k| self.files.get(*k) != next.files.get(*k))
            .cloned()
            .collect()
    }
    fn plugin(&mut self, v: &Value) -> Result<()> {
        object(
            v,
            "op id folder version? dependencies? settings? critical? budget? data? layout? simulation? presentation?",
        )?;
        let folder = name(field(v, "folder")?)?;
        let id = ident(field(v, "id")?)?;
        ensure!(
            !self.roles.contains_key(id)
                && !self.files.keys().any(|k| k
                    .to_lowercase()
                    .starts_with(&format!("plugins/{}/", folder.to_lowercase()))),
            "plugin exists"
        );
        let version = v.get("version").cloned().unwrap_or(json!("1.0.0"));
        ensure!(version.is_string(), "version must be a string");
        let mut meta = format!(
            "[plugin]\nid={}\nversion={version}\napi=\"{}\"\n",
            json!(id),
            vera20k_core::sim::gameplay_sdk::API
        );
        if let Some(c) = v.get("critical") {
            ensure!(c.is_boolean(), "critical must be boolean");
            meta += &format!("critical={c}\n");
        }
        meta += &format!("budget={}\n", number(v, "budget", 1000, 500000, 250000)?);
        for group in ["dependencies", "settings"] {
            if let Some(section) = v.get(group) {
                meta += &format!("\n[{group}]\n");
                for (k, x) in section.as_object().context("expected object")? {
                    ensure!(
                        x.is_string() || (group == "settings" && (x.is_i64() || x.is_boolean())),
                        "invalid {group}"
                    );
                    meta += &format!("\"{}\"={x}\n", ident(k)?);
                }
            }
        }
        let mut roles = BTreeMap::new();
        meta += "\n[runtime]\n";
        for (role, file) in [
            ("simulation", "logic.lua"),
            ("presentation", "ui.lua"),
            ("data", "game.json"),
            ("layout", "ui.json"),
        ] {
            let path = format!("Plugins/{folder}/{file}");
            meta += &format!("{role}=\"{file}\"\n");
            if file.ends_with("lua") {
                let source = if v.get(role).is_some() {
                    field(v, role)?
                } else {
                    "-- empty\n"
                };
                self.put(path.clone(), source.as_bytes().into())?;
            } else {
                let fallback = if role == "data" { json!({}) } else { json!([]) };
                self.write_json(path.clone(), v.get(role).unwrap_or(&fallback))?;
            }
            roles.insert(role.to_string(), path);
        }
        let path = format!("Plugins/{folder}/plugin.toml");
        self.put(path.clone(), meta.into_bytes().into())?;
        roles.insert("manifest".into(), path);
        roles.insert("editor".into(), format!("Plugins/{folder}/{AUTHORING}"));
        self.roles.insert(id.to_string(), roles);
        Ok(())
    }
    pub fn import(
        &mut self,
        id: &str,
        k: &str,
        bytes: Vec<u8>,
        expected: Option<&str>,
    ) -> Result<()> {
        name(k)?;
        let ext = k
            .rsplit_once('.')
            .context("expected asset extension")?
            .1
            .to_ascii_lowercase();
        ensure!(
            matches!(
                ext.as_str(),
                "shp"
                    | "vxl"
                    | "hva"
                    | "glb"
                    | "png"
                    | "webp"
                    | "dds"
                    | "pcx"
                    | "pal"
                    | "wav"
                    | "ogg"
                    | "opus"
                    | "tmp"
                    | "csf"
            ),
            "unsupported import format"
        );
        ensure!(!bytes.is_empty(), "empty asset");
        if let Some(prior) = self.files.get(k) {
            let expected =
                expected.context("conflict: supply the existing asset sha256 to replace it")?;
            ensure!(
                sha256_hex(prior) == expected && role_kind(self, k) == "resource",
                "conflict: asset content changed"
            );
            let data = self.json(id, "data")?;
            ensure!(
                data["files"]
                    .as_array()
                    .is_some_and(|xs| xs.iter().any(|v| v == k)),
                "plugin does not declare this asset"
            );
            return self.put(k.into(), bytes.into());
        }
        ensure!(expected.is_none(), "conflict: asset missing");
        self.put(k.into(), bytes.into())?;
        let mut data = self.json(id, "data")?;
        ensure!(
            data.is_object(),
            "data must be an object before asset import"
        );
        if data.get("files").is_none() {
            data["files"] = json!([]);
        }
        let list = data["files"]
            .as_array_mut()
            .context("invalid files array")?;
        if !list.contains(&json!(k)) {
            list.push(json!(k));
        }
        self.write_json(self.role(id, "data")?.to_owned(), &data)
    }
    pub fn add_map(&mut self, v: &Value, data: Option<&Path>) -> Result<()> {
        object(v, "op name spec expected?")?;
        let k = format!("Maps/{}.map", name(field(v, "name")?)?);
        if let Some(prior) = self.files.get(&k) {
            ensure!(
                field(v, "expected")? == sha256_hex(prior),
                "conflict: different map on disk"
            );
        } else {
            ensure!(v.get("expected").is_none(), "conflict: map missing");
        }
        let (bytes, report) = maps::generate_with_data(&v["spec"], data)?;
        ensure!(report["ok"] == true, "map constraints failed");
        self.put(k, bytes.into())
    }
    pub fn edit(&mut self, v: &Value) -> Result<()> {
        let op = field(v, "op")?;
        match op {
            "plugin" => return self.plugin(v),
            "source" => {
                object(v, "op plugin role text")?;
                let role = field(v, "role")?;
                ensure!(
                    matches!(role, "simulation" | "presentation"),
                    "only plugin Lua roles are text"
                );
                let path = self.role(field(v, "plugin")?, role)?.to_string();
                return self.put(path, field(v, "text")?.as_bytes().into());
            }
            "ini" => {
                object(v, "op name text")?;
                let key = field(v, "name")?;
                ensure!(
                    matches!(key, "rulesmd.ini" | "artmd.ini" | "aimd.ini" | "mod.ini"),
                    "unknown ini"
                );
                return self.put(key.into(), field(v, "text")?.as_bytes().into());
            }
            "asset" => {
                object(v, "op plugin name base64 expected?")?;
                let bytes = STANDARD.decode(field(v, "base64")?)?;
                return self.import(
                    field(v, "plugin")?,
                    field(v, "name")?,
                    bytes,
                    v.get("expected")
                        .map(|_| field(v, "expected"))
                        .transpose()?,
                );
            }
            "scenario" => {
                object(v, "op name scenario")?;
                let key = format!("Scenarios/{}.json", ident(field(v, "name")?)?);
                ensure!(
                    !self.files.contains_key(&key),
                    "existing acceptance tests are immutable"
                );
                let raw = serde_json::to_vec_pretty(&v["scenario"])?;
                scenario::Trial::parse(&raw)?;
                return self.put(key, raw.into());
            }
            "set" | "create" | "append" | "remove" | "bind_effect" | "add_component" => {}
            _ => bail!("unknown edit operation {op}"),
        }
        object(v, "op target path? expected? value? component?")?;
        let target = field(v, "target")?;
        let mut parts = target.split('/');
        let id = parts.next().unwrap_or("");
        let root = parts.next().context("expected plugin/group[/id]")?;
        let role = if root == "$layout" { "layout" } else { "data" };
        let mut json = self.json(id, role)?;
        let mut path = Vec::new();
        if role == "data" && root != "$data" {
            path.push(ident(root)?);
        }
        path.extend(parts);
        if let Some(value) = v.get("path") {
            let tail = value
                .as_str()
                .context("path must be a string")?
                .strip_prefix('/')
                .context("use /field/subfield")?;
            path.extend(tail.split('/'));
        }
        let operation = match op {
            "bind_effect" => {
                path.push("effects");
                "append"
            }
            "add_component" => {
                path.extend(["components", ident(field(v, "component")?)?]);
                "create"
            }
            _ => op,
        };
        ensure!(
            path.len() <= 24
                && path
                    .iter()
                    .all(|v| !v.is_empty() && v.len() <= 128 && !v.contains(['~', '\0'])),
            "invalid field path"
        );
        let value = if op == "add_component" {
            v.get("value").cloned().unwrap_or(json!({}))
        } else if op == "remove" {
            Value::Null
        } else {
            v.get("value").context("missing value")?.clone()
        };
        modify(&mut json, &path, operation, v.get("expected"), value)?;
        self.write_json(self.role(id, role)?.to_owned(), &json)
    }
}

fn modify(
    root: &mut Value,
    path: &[&str],
    op: &str,
    expected: Option<&Value>,
    v: Value,
) -> Result<()> {
    let create = op == "create";
    let index = |key: &str| -> Result<usize> {
        let i = key.parse::<usize>().context("expected nonnegative index")?;
        ensure!(i.to_string() == key, "invalid array index");
        Ok(i)
    };
    let compare = |old: &Value| -> Result<()> {
        ensure!(
            expected.is_none_or(|e| e == old),
            "conflict: expected value changed at /{}",
            path.join("/")
        );
        Ok(())
    };
    if create {
        ensure!(expected.is_none(), "create checks absence");
        let (key, parents) = path.split_last().context("missing create key")?;
        let mut current = root;
        for part in parents {
            current = match current {
                Value::Array(a) => a
                    .get_mut(index(part)?)
                    .context("array index out of bounds")?,
                Value::Object(o) => o.entry(*part).or_insert_with(|| json!({})),
                _ => bail!("parent must be a collection"),
            }
        }
        let o = current
            .as_object_mut()
            .context("create needs an object parent")?;
        ensure!(
            !o.contains_key(*key),
            "conflict: {} already exists",
            path.join("/")
        );
        o.insert((*key).into(), v);
    } else if op == "remove" {
        let (key, parents) = path.split_last().context("cannot remove a root")?;
        let mut parent = root;
        for part in parents {
            parent = lookup(parent, part)?;
        }
        match parent {
            Value::Array(a) => {
                let i = index(key)?;
                compare(a.get(i).context("missing array index")?)?;
                a.remove(i);
            }
            Value::Object(o) => {
                compare(o.get(*key).context("missing key")?)?;
                o.remove(*key);
            }
            _ => bail!("cannot remove from a scalar"),
        }
    } else {
        let mut target = root;
        for p in path {
            target = lookup(target, p)?;
        }
        compare(target)?;
        if op == "append" {
            target
                .as_array_mut()
                .context("append needs an array")?
                .push(v);
        } else {
            ensure!(op == "set", "expected set");
            *target = v;
        }
    }
    Ok(())
}
fn lookup<'a>(v: &'a mut Value, part: &str) -> Result<&'a mut Value> {
    if v.is_array() {
        let items = v.as_array_mut().unwrap();
        let index: usize = part.parse().context("array index")?;
        ensure!(index.to_string() == part, "invalid index");
        return items.get_mut(index).context("missing index");
    }
    v.get_mut(part)
        .with_context(|| format!("missing field {part}"))
}

pub(super) fn published(key: &str) -> bool {
    !key.starts_with("Scenarios/")
        && !(key.starts_with("Plugins/")
            && key.ends_with("/studio.json")
            && key.split('/').count() == 3)
}
pub(super) fn role_kind(image: &Image, path: &str) -> &'static str {
    if path.starts_with("Scenarios/") {
        return "test";
    }
    for roles in image.roles.values() {
        for (role, file) in roles {
            if file == path {
                return match role.as_str() {
                    "editor" => "editor",
                    "presentation" | "layout" => "presentation",
                    _ => "simulation",
                };
            }
        }
    }
    if path.starts_with("Maps/") {
        "map"
    } else if INIS.contains(&path) {
        "simulation"
    } else {
        "resource"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guarded_paths_and_values() {
        let mut v = json!({"a":[{"n":1}],"b":false});
        assert!(modify(&mut v, &["a", "0", "n"], "set", Some(&json!(2)), json!(3)).is_err());
        assert_eq!(v["a"][0]["n"], 1);
        modify(&mut v, &["a", "0", "n"], "set", Some(&json!(1)), json!(2)).unwrap();
        modify(&mut v, &["a"], "append", None, json!(3)).unwrap();
        assert_eq!(v["a"], json!([{"n":2},3]));
        modify(&mut v, &["a", "0"], "remove", None, Value::Null).unwrap();
        modify(&mut v, &["c", "A"], "create", None, json!({"b":true})).unwrap();
        assert_eq!(v, json!({"a":[3],"b":false,"c":{"A":{"b":true}}}));
        assert!(modify(&mut v, &["b", "x"], "create", None, json!(4)).is_err());
        for path in [
            "..",
            "a/..",
            "CON.exe",
            "LPT1",
            "/escape",
            "z:/test",
            "f:ads",
            "b~1",
            "a\\..\\bad",
            "a//b",
            "dir/.",
        ] {
            assert!(safe(path).is_err(), "{path}");
        }
    }
}
