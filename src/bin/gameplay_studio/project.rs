use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};
use vera20k_core::sim::gameplay_sdk::{Manifest, check::validate_directory};

#[path = "forge/mod.rs"]
pub(super) mod forge;
#[path = "preview.rs"]
mod preview;
#[path = "scenario.rs"]
mod scenario;

const LIMIT: usize = 256 * 1024;
const AUTHORING: &str = "studio.json";
const INIS: &[&str] = &[
    "mod.ini",
    "rulesmd.ini",
    "artmd.ini",
    "aimd.ini",
    "rules.lua",
];
type Files = BTreeMap<PathBuf, Vec<u8>>;
struct Document {
    files: Files,
    roles: BTreeMap<(String, String), PathBuf>,
    plugins: Vec<Value>,
    revision: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    revision: String,
    #[serde(default)]
    edits: Vec<Edit>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    folder: String,
    role: String,
    text: String,
}

pub struct Workspace {
    root: PathBuf,
    name: String,
    game: Option<PathBuf>,
    // A temporary read-only snapshot can outlive neither its source project
    // nor its caller. Keep reports beside the source so their IDs remain valid.
    report_root: Option<PathBuf>,
    child: Option<preview::Preview>,
    trial: Option<std::thread::JoinHandle<Result<Value>>>,
}

fn pretty(p: &Path) -> String {
    let text = p.to_string_lossy();
    if let Some(remote) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{remote}");
    }
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}
fn time_id() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
fn plain(p: &Path) -> Result<fs::Metadata> {
    let m = fs::symlink_metadata(p).with_context(|| p.display().to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            m.file_attributes() & 0x400 == 0,
            "不允许目录联接或重解析点 {}",
            p.display()
        );
    }
    ensure!(
        !m.file_type().is_symlink(),
        "不允许符号链接 {}",
        p.display()
    );
    Ok(m)
}
pub(super) fn safe_component(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 155
        && !v.starts_with('.')
        && !v.ends_with(['.', ' '])
        && !v.contains(['/', '\\', ':', '|', '*', '<', '>', '"', '?'])
        && !v.chars().any(char::is_control)
}
fn source_path(file: &str) -> Result<PathBuf> {
    ensure!(
        file.len() <= 128 && file.split('/').count() <= 3,
        "文件路径过长"
    );
    let mut p = PathBuf::new();
    for part in file.split('/') {
        ensure!(
            safe_component(part)
                && part.len() <= 48
                && part.as_bytes()[0].is_ascii_alphabetic()
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
                && !part.contains(".."),
            "无效的模块路径 {file}"
        );
        p.push(part);
    }
    Ok(p)
}
fn check_path(root: &Path, rel: &Path, optional: bool) -> Result<bool> {
    let mut file = root.to_owned();
    for c in rel.iter() {
        file.push(c);
        if optional
            && file == root.join(rel)
            && fs::symlink_metadata(&file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(false);
        }
        plain(&file)?;
    }
    Ok(true)
}
fn read_bounded(p: &Path, limit: usize) -> Result<Vec<u8>> {
    let meta = plain(p)?;
    ensure!(
        meta.is_file() && meta.len() <= limit as u64,
        "文件过大或格式错误 {}",
        p.display()
    );
    let mut v = Vec::new();
    File::open(p)?.take(limit as u64 + 1).read_to_end(&mut v)?;
    ensure!(v.len() <= limit, "文件过大 {}", p.display());
    Ok(v)
}
fn normalized(b: &[u8]) -> Result<String> {
    Ok(std::str::from_utf8(b)?
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n"))
}
fn put_file(root: &Path, p: &Path, bytes: &[u8]) -> Result<()> {
    let target = root.join(p);
    fs::create_dir_all(target.parent().unwrap())?;
    let mut out = File::create_new(target)?;
    out.write_all(bytes)?;
    Ok(())
}
fn replace_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    staged.persist(path).map_err(|e| e.error)?;
    Ok(())
}

impl Document {
    fn read(root: &Path) -> Result<Self> {
        ensure!(plain(root)?.is_dir(), "模组目录无效");
        let base = root.join("Plugins");
        ensure!(plain(&base)?.is_dir(), "缺少 Plugins 目录");
        let mut dirs: Vec<_> = fs::read_dir(&base)?
            .take(257)
            .collect::<std::io::Result<_>>()?;
        ensure!(dirs.len() <= 256, "Plugins 目录项过多");
        dirs.sort_by_key(|d| d.file_name());
        let mut files = Files::new();
        let mut roles = BTreeMap::new();
        let mut plugins = Vec::new();
        for name in INIS {
            let p = Path::new(name);
            if check_path(root, p, true)? {
                files.insert(p.to_owned(), read_bounded(&root.join(p), 8 << 20)?);
            }
        }
        let mut total = 0;
        for d in dirs {
            if !plain(&d.path())?.is_dir() {
                continue;
            }
            let folder = d
                .file_name()
                .into_string()
                .map_err(|_| anyhow!("请用 UTF-8 文件夹名"))?;
            let dir = Path::new("Plugins").join(&folder);
            let mf = dir.join("plugin.toml");
            if !check_path(root, &mf, true)? {
                continue;
            }
            ensure!(safe_component(&folder), "不支持的插件目录名");
            let m = Manifest::read(&d.path()).map_err(|e| anyhow!("{folder}: {e}"))?;
            let raw = read_bounded(&root.join(&mf), 16384)?;
            let manifest = normalized(&raw)?;
            files.insert(mf, raw);
            let mut sources = BTreeMap::new();
            let mut names = BTreeSet::new();
            if !m.enabled {
                continue;
            }
            ensure!(plugins.len() < 32, "插件过多");
            for (role, name) in m
                .runtime
                .iter()
                .map(|(a, b)| (a.as_str(), b.as_str()))
                .chain([("editor", AUTHORING)])
            {
                let path = dir.join(source_path(name)?);
                ensure!(
                    names.insert(name.to_ascii_lowercase()),
                    "请给每个运行入口指定不同文件"
                );
                let mut text = String::from("{}");
                if check_path(root, &path, role == "editor")? {
                    let buf = read_bounded(&root.join(&path), LIMIT)?;
                    total += buf.len();
                    ensure!(total <= 6 * 1024 * 1024, "编辑器项目过大");
                    text = normalized(&buf)?;
                    files.insert(path.clone(), buf);
                }
                if m.enabled {
                    sources.insert(role, text);
                    roles.insert((folder.clone(), role.to_owned()), path);
                }
            }
            if m.enabled {
                plugins.push(json!({"folder":folder,"id":m.id,"version":m.version.to_string(),"manifest":manifest,
                    "names":m.runtime,"settings":m.settings,"sources":sources}));
            }
        }
        ensure!(!plugins.is_empty(), "没有启用的玩法插件");
        let mut hash = DefaultHasher::new();
        files.hash(&mut hash);
        Ok(Self {
            files,
            roles,
            plugins,
            revision: format!("{:016x}", hash.finish()),
        })
    }
    fn apply(&mut self, draft: Draft) -> Result<BTreeSet<PathBuf>> {
        ensure!(
            self.revision == draft.revision,
            "磁盘文件已变更。请先将编辑内容复制出来，再重新打开项目。"
        );
        ensure!(draft.edits.len() <= 160, "修改数量超出限制");
        let mut changed = BTreeSet::new();
        for edit in draft.edits {
            let file = self
                .roles
                .get(&(edit.folder, edit.role.clone()))
                .ok_or_else(|| anyhow!("未知写入目标"))?;
            ensure!(
                edit.text.len() <= LIMIT && !edit.text.contains('\0'),
                "单文件应小于 256 KiB 且不含 NUL"
            );
            if edit.role == "editor" {
                let value: Value = serde_json::from_str(&edit.text)?;
                ensure!(value.is_object(), "布局元数据应为对象");
            }
            if let Some(prev) = self.files.get(file)
                && normalized(prev)? == edit.text
            {
                continue;
            }
            ensure!(changed.insert(file.clone()), "同一文件出现两次");
            self.files.insert(file.clone(), edit.text.into_bytes());
        }
        Ok(changed)
    }
}

impl Workspace {
    pub fn open(path: &Path, game: Option<&Path>, demo: bool) -> Result<Self> {
        ensure!(plain(path)?.is_dir(), "模组目录不存在");
        let root = fs::canonicalize(path)?;
        let name = root
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| anyhow!("无效的模组名称"))?
            .to_owned();
        ensure!(safe_component(&name), "无效的模组名称");
        Document::read(&root)?;
        let game = game.map(fs::canonicalize).transpose()?;
        if let Some(exe) = &game {
            ensure!(
                plain(exe)?.is_file()
                    && root.parent().and_then(Path::parent) == exe.parent()
                    && root
                        .parent()
                        .and_then(Path::file_name)
                        .is_some_and(|v| v.eq_ignore_ascii_case("Mods")),
                "试玩程序必须与 Mods 在同一个游戏目录"
            );
        }
        ensure!(!demo || game.is_some(), "--demo requires --game");
        Ok(Self {
            root,
            name,
            game,
            report_root: None,
            child: None,
            trial: None,
        })
    }

    fn response(&self, doc: Document) -> Value {
        json!({"name":self.name,"plugins":doc.plugins,"revision":doc.revision,"playable":self.game.is_some()})
    }

    // Collect only declared, bounded mod material. Never package game binaries,
    // personal saves, logs, unrelated loose files or editor backups.
    fn extra(&self, doc: &Document, export: bool) -> Result<BTreeSet<PathBuf>> {
        let mut names = BTreeSet::new();
        for ((_, role), rel) in &doc.roles {
            if !matches!(role.as_str(), "data" | "layout") {
                continue;
            }
            let parsed: Value = serde_json::from_str(&normalized(&doc.files[rel])?)
                .with_context(|| rel.display().to_string())?;
            let mut add = |name: &str| -> Result<()> {
                if !name.is_empty() {
                    ensure!(
                        safe_component(name) && !name.contains(".."),
                        "无效的资源名 {name}"
                    );
                    let ext = Path::new(name)
                        .extension()
                        .and_then(|v| v.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    ensure!(
                        matches!(
                            ext.as_str(),
                            "shp"
                                | "pal"
                                | "hva"
                                | "vxl"
                                | "mix"
                                | "glb"
                                | "png"
                                | "dds"
                                | "webp"
                                | "wav"
                                | "ogg"
                                | "opus"
                                | "ini"
                                | "pcx"
                                | "csf"
                                | "tmp"
                                | "wsa"
                                | "vqa"
                                | "ts"
                                | "map"
                                | "mpr"
                                | "yrm"
                                | "wgsl"
                        ),
                        "不支持的资源扩展名 {name}"
                    );
                    names.insert(PathBuf::from(name));
                }
                Ok(())
            };
            if role == "data" {
                for f in parsed
                    .get("files")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    add(f.as_str().unwrap_or(""))?;
                }
            } else {
                for w in parsed.as_array().into_iter().flatten() {
                    add(w.get("image").and_then(Value::as_str).unwrap_or(""))?;
                }
            }
        }
        // Lua can also declare non-JSON image controls. Only their image
        // types are considered for diagnostics; exports list these in files.
        if !export {
            for d in fs::read_dir(&self.root)?.take(4096) {
                let d = d?;
                let p = d.path();
                if p.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "png" | "shp" | "pcx" | "webp"
                    )
                }) {
                    names.insert(PathBuf::from(d.file_name()));
                }
            }
        }
        if export && check_path(&self.root, Path::new("Maps"), true)? {
            names.extend(preview::project_maps(&self.root)?);
        }
        ensure!(names.len() <= 1024, "资源过多");
        for f in &names {
            check_path(&self.root, f, false)?;
            let m = plain(&self.root.join(f))?;
            ensure!(m.is_file() && m.len() > 0, "无效资源 {}", f.display());
        }
        Ok(names)
    }
    fn validation_dir(&self, preferred: &Path) -> Result<tempfile::TempDir> {
        // Some client installs can write only inside the client directory.
        // Use the same checked location as exports, outside the mod tree.
        match tempfile::tempdir_in(preferred) {
            Ok(dir) => Ok(dir),
            Err(system_error) => {
                let out = self.output()?;
                ensure!(
                    fs::canonicalize(&out)? != self.root,
                    "校验目录不能与模组目录重合"
                );
                tempfile::Builder::new()
                    .prefix(".oreo-check-")
                    .tempdir_in(&out)
                    .with_context(|| {
                        format!(
                            "系统临时目录不可用（{system_error}），也无法在 {} 创建校验目录",
                            pretty(&out)
                        )
                    })
            }
        }
    }
    fn staged_check(&self, doc: &Document) -> Result<String> {
        let staging = self.validation_dir(&std::env::temp_dir())?;
        for (p, v) in &doc.files {
            put_file(staging.path(), p, v)?;
        }
        for p in self.extra(doc, false)? {
            // The engine's loose asset preflight checks presence and size.
            // Staging an existence marker avoids copying large graphics.
            if !doc.files.contains_key(&p) {
                put_file(staging.path(), &p, b"+")?;
            }
        }
        validate_directory(staging.path()).map_err(anyhow::Error::msg)
    }
    fn output(&self) -> Result<PathBuf> {
        let parent = self.root.parent().unwrap();
        let parent = if parent
            .file_name()
            .is_some_and(|v| v.eq_ignore_ascii_case("Mods"))
        {
            parent.parent().unwrap_or(parent)
        } else {
            parent
        };
        let dir = self
            .report_root
            .clone()
            .unwrap_or_else(|| parent.join("StudioOutput"));
        fs::create_dir_all(&dir)?;
        ensure!(plain(&dir)?.is_dir(), "输出目录无效");
        Ok(dir)
    }
    fn commit(
        &self,
        prev: &Document,
        next: &Document,
        modified: &BTreeSet<PathBuf>,
    ) -> Result<Option<String>> {
        if modified.is_empty() {
            return Ok(None);
        }
        let _lease = forge::write_lock(self)?;
        let backup = self
            .output()?
            .join(format!("{}-backup-{}", self.name, time_id()));
        fs::create_dir(&backup)?;
        for p in modified {
            if let Some(v) = prev.files.get(p) {
                put_file(&backup, p, v)?;
            }
        }
        ensure!(
            Document::read(&self.root)?.revision == prev.revision,
            "校验时项目发生变化，拒绝覆盖"
        );
        let mut written: Vec<PathBuf> = vec![];
        for p in modified {
            let path = self.root.join(p);
            let write = || -> Result<()> {
                let exists = check_path(&self.root, p, true)?;
                if let Some(v) = prev.files.get(p) {
                    ensure!(
                        exists && read_bounded(&path, LIMIT)? == *v,
                        "保存期间文件发生变化"
                    );
                } else {
                    ensure!(!exists, "新文件与磁盘文件冲突")
                }
                replace_file(&path, &next.files[p])
            };
            if let Err(error) = write() {
                let mut partial = false;
                for old in written.iter().rev() {
                    let dst = self.root.join(old);
                    if !matches!(read_bounded(&dst,LIMIT),Ok(v) if v==next.files[old]) {
                        partial = true;
                        continue;
                    }
                    partial |= if let Some(v) = prev.files.get(old) {
                        replace_file(&dst, v).is_err()
                    } else {
                        fs::remove_file(dst).is_err()
                    };
                }
                bail!(
                    "{}。{}。备份 {}",
                    error,
                    if partial {
                        "请从备份恢复"
                    } else {
                        "已回退写入"
                    },
                    backup.display()
                );
            }
            written.push(p.clone());
        }
        Ok(Some(pretty(&backup)))
    }

    pub fn export(&self) -> Result<PathBuf> {
        let doc = Document::read(&self.root)?;
        self.staged_check(&doc)?;
        self.export_checked(&doc)
    }

    fn export_checked(&self, doc: &Document) -> Result<PathBuf> {
        self.export_into(doc, self.output()?)
    }

    fn export_into(&self, doc: &Document, out: PathBuf) -> Result<PathBuf> {
        let archive = out.join(format!("{}-{}.zip", self.name, time_id()));
        let temp = tempfile::NamedTempFile::new_in(&out)?;
        let mut z = zip::ZipWriter::new(temp);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut append = |p: &Path, data: &[u8]| -> Result<()> {
            let key = p
                .to_str()
                .ok_or_else(|| anyhow!("路径不是 UTF-8"))?
                .replace('\\', "/");
            z.start_file(key, options)?;
            z.write_all(data)?;
            Ok(())
        };
        for (p, b) in &doc.files {
            if p.file_name().is_some_and(|s| s == AUTHORING) {
                continue;
            }
            append(p, b)?;
        }
        let mut total = 0;
        for rel in self.extra(doc, true)? {
            if doc.files.contains_key(&rel) {
                continue;
            }
            let bytes = read_bounded(&self.root.join(&rel), 128 << 20)?;
            total += bytes.len();
            ensure!(total <= 512 << 20, "玩法包超过 512 MiB");
            append(&rel, &bytes)?;
        }
        let temp = z.finish()?;
        ensure!(
            Document::read(&self.root)?.revision == doc.revision,
            "导出期间文件有变更"
        );
        temp.persist_noclobber(&archive).map_err(|e| e.error)?;
        Ok(archive)
    }
    pub fn dispatch(&mut self, path: &str, body: &[u8]) -> Result<Value> {
        if path == "/api/scenarios" {
            return self.list_scenarios();
        }
        if path == "/api/run-scenario" {
            return self.start_scenario(body);
        }
        if path == "/api/status" {
            if let Some(job) = &self.trial {
                if !job.is_finished() {
                    return Ok(json!({"running":true}));
                }
                return self
                    .trial
                    .take()
                    .unwrap()
                    .join()
                    .map_err(|_| anyhow!("场景测试线程终止"))?;
            }
            return self.status();
        }
        if path == "/api/maps" {
            return self.map_list();
        }
        let mut doc = Document::read(&self.root)?;
        if path == "/api/play" {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Play {
                revision: String,
                map: String,
            }
            let req: Play = serde_json::from_slice(body)?;
            ensure!(req.revision == doc.revision, "项目已更新，请重新读取后试玩");
            self.staged_check(&doc)?;
            return self.launch(&doc, &req.map, None);
        }
        if path == "/api/open" {
            return Ok(self.response(doc));
        }
        let draft: Draft = serde_json::from_slice(body)?;
        match path {
            "/api/check" => {
                doc.apply(draft)?;
                Ok(json!({"report":self.staged_check(&doc)?}))
            }
            "/api/save" => {
                let mut next = Document::read(&self.root)?;
                let changes = next.apply(draft)?;
                let report = self.staged_check(&next)?;
                let backup = self.commit(&doc, &next, &changes)?;
                let warning = self
                    .refresh_preview(&next)
                    .err()
                    .map(|e| format!("已保存，但同步试玩失败，请重新启动对局。{e:#}"));
                Ok(
                    json!({"report":report,"backup":backup,"warning":warning,"project":self.response(Document::read(&self.root)?)}),
                )
            }
            "/api/export" => {
                ensure!(
                    draft.revision == doc.revision && draft.edits.is_empty(),
                    "请先保存或重新读取磁盘项目"
                );
                Ok(json!({"archive":pretty(&self.export()?)}))
            }
            _ => bail!("未知操作"),
        }
    }
}

pub fn create_project(root: &Path) -> Result<()> {
    ensure!(!root.try_exists()?, "目标目录已存在，未覆盖");
    let name = root
        .file_name()
        .and_then(|x| x.to_str())
        .filter(|s| safe_component(s))
        .ok_or_else(|| anyhow!("无效名称"))?;
    fs::create_dir_all(root.parent().unwrap_or_else(|| Path::new(".")))?;
    fs::create_dir(root)?;
    let inputs=[
        ("mod.ini",format!("[Mod]\nName={name}\nVersion=1.0.0\n")),
        ("Plugins/Main/plugin.toml","[plugin]\nid=\"user.main\"\nversion=\"1.0.0\"\napi=\"1.0\"\n\n[runtime]\nsimulation=\"logic.lua\"\npresentation=\"ui.lua\"\ndata=\"game.json\"\nlayout=\"ui.json\"\n".to_owned()),
        ("Plugins/Main/logic.lua",r#"-- Click the button to start a house-local timer.
Commands.register("pulse",{cooldown=90},function(e)
    if not Resources.pay(e.sender,{energy=10}) then return false end
    Timeline.play("pulse",{owner=e.sender})
end)
Events.on("OnTimelineKey",function(e)
    if e.name=="restore" then Resources.add(e.context.owner,"energy",e.value) end
end)
"#.to_owned()),
        ("Plugins/Main/ui.lua","-- Local presentation only. UI.on and UI.set can extend ui.json here.\n".to_owned()),
        ("Plugins/Main/game.json",r#"{
  "mode":{"id":"training","victory":"engine"},
  "resources":{"energy":{"initial":100,"max":100,"income":1,"period":30}},
  "behaviors":{"sentry":{"root":"root","nodes":[
    {"id":"root","kind":"selector","children":["engage","idle"]},
    {"id":"engage","kind":"sequence","children":["scan","fire"]},
    {"id":"scan","kind":"findEnemy","radius":8},
    {"id":"fire","kind":"attack"},
    {"id":"idle","kind":"guard"}
  ]}},
  "timelines":{"pulse":{"duration":45,"keys":[{"at":30,"kind":"event","name":"restore","value":5}]}}
}
"#.to_owned()),
        ("Plugins/Main/ui.json",r##"[
  {"kind":"panel","id":"deck","x":16,"y":24,"w":245,"h":104},
  {"kind":"bar","id":"charge","x":26,"y":36,"w":224,"h":18,"bind":"house.resource.energy","maximum":"house.limit.energy","color":"#62e6d0"},
  {"kind":"button","id":"pulse","x":26,"y":64,"w":224,"h":46,"command":"pulse","text":"释放脉冲    {value}","bind":"house.resource.energy"}
]
"##.to_owned())
    ];
    for (file, content) in inputs {
        put_file(root, Path::new(file), content.as_bytes())?;
    }
    validate_directory(root).map_err(anyhow::Error::msg)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(w: &mut Workspace, path: &str, rev: &str, edits: Value) -> Result<Value> {
        w.dispatch(
            path,
            &serde_json::to_vec(&json!({"revision":rev,"edits":edits})).unwrap(),
        )
    }

    #[test]
    fn studio_writes_share_distinct_locks_for_valid_non_archive_names() {
        let base = tempfile::tempdir().unwrap();
        let mut leases = Vec::new();
        let digest = vera20k_core::util::sha256::sha256_hex(b"Demo~1");
        for name in ["Demo~1", "Demo..old", &digest] {
            let root = base.path().join("Mods").join(name);
            create_project(&root).unwrap();
            let mut ws = Workspace::open(&root, None, false).unwrap();
            let rev = Document::read(&root).unwrap().revision;
            let edits = json!([{"folder":"Main","role":"editor","text":"{\"zoom\":2}"}]);
            let lease = forge::write_lock(&ws).unwrap();
            assert!(request(&mut ws, "/api/save", &rev, edits.clone()).is_err());
            assert_eq!(Document::read(&root).unwrap().revision, rev);
            drop(lease);
            request(&mut ws, "/api/save", &rev, edits).unwrap();
            assert_ne!(Document::read(&root).unwrap().revision, rev);
            leases.push(forge::write_lock(&ws).unwrap());
        }
    }

    #[test]
    fn gameplay_studio_stages_locally_when_system_temp_is_unavailable() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("Mods/Main");
        create_project(&root).unwrap();
        let w = Workspace::open(&root, None, false).unwrap();
        let out = base.path().join("StudioOutput");
        let revision = Document::read(&root).unwrap().revision;

        // Healthy system temp keeps checks read-only even in a shared project.
        let normal = w.validation_dir(base.path()).unwrap();
        assert_eq!(normal.path().parent(), Some(base.path()));
        drop(normal);
        assert!(!out.exists());

        // Use a regular file to make the preferred path unusable on every OS.
        let blocked = base.path().join("blocked");
        fs::write(&blocked, b"untouched").unwrap();
        let local = w.validation_dir(&blocked).unwrap();
        let canonical = fs::canonicalize(&out).unwrap();
        assert_eq!(local.path().parent(), Some(canonical.as_path()));
        assert!(!local.path().starts_with(&w.root));
        put_file(local.path(), Path::new("scratch.ini"), b"draft").unwrap();
        let other = w.validation_dir(&blocked).unwrap();
        assert_ne!(local.path(), other.path());
        drop((local, other));
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
        assert_eq!(Document::read(&root).unwrap().revision, revision);

        fs::remove_dir(&out).unwrap();
        fs::write(&out, b"reserved").unwrap();
        assert!(w.validation_dir(&blocked).is_err());
        assert_eq!(fs::read(&out).unwrap(), b"reserved");
        assert_eq!(fs::read(&blocked).unwrap(), b"untouched");

        let standalone = base.path().join("Standalone/StudioOutput");
        create_project(&standalone).unwrap();
        let w = Workspace::open(&standalone, None, false).unwrap();
        assert!(w.validation_dir(&blocked).is_err());
    }

    #[test]
    fn gameplay_studio_keeps_valid_revisions_and_excludes_authoring_files_from_exports() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("Demo");
        create_project(&root).unwrap();
        assert!(create_project(&root).is_err());
        let mut w = Workspace::open(&root, None, false).unwrap();
        let rev = Document::read(&root).unwrap().revision;
        let path = root.join("Plugins/Main/logic.lua");
        let original = fs::read_to_string(&path).unwrap();
        let edit = |role: &str, text: &str| json!({"folder":"Main","role":role,"text":text});
        let spec = json!([
            edit("simulation", &(original.clone() + "\n-- edited\n")),
            edit("editor", "{\"zoom\":2}")
        ]);
        request(&mut w, "/api/check", &rev, spec.clone()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let answer = request(&mut w, "/api/save", &rev, spec).unwrap();
        assert_eq!(
            fs::read_to_string(
                PathBuf::from(answer["backup"].as_str().unwrap()).join("Plugins/Main/logic.lua")
            )
            .unwrap(),
            original
        );
        assert!(
            request(
                &mut w,
                "/api/save",
                &rev,
                json!([edit("simulation", "return 1")])
            )
            .is_err()
        );
        let next = Document::read(&root).unwrap().revision;
        assert_ne!(rev, next);
        assert!(
            request(
                &mut w,
                "/api/save",
                &next,
                json!([edit("simulation", "error("), edit("layout", "[]")])
            )
            .is_err()
        );
        assert_eq!(next, Document::read(&root).unwrap().revision);
        assert!(
            request(
                &mut w,
                "/api/save",
                &next,
                json!([edit("../manifest", "oops")])
            )
            .is_err()
        );
        assert!(request(&mut w, "/api/play", &next, json!([])).is_err());
        fs::write(root.join("user-save.sav"), "private").unwrap();
        fs::write(root.join("arbitrary.exe"), "ignored").unwrap();
        let zip = w.export().unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(zip).unwrap()).unwrap();
        assert!(archive.by_name("mod.ini").is_ok());
        assert!(archive.by_name("Plugins/Main/logic.lua").is_ok());
        assert!(archive.by_name("Plugins/Main/studio.json").is_err());
        assert!(archive.by_name("user-save.sav").is_err());
        assert!(archive.by_name("arbitrary.exe").is_err());
        assert_eq!(archive.len(), 6);
    }

    #[test]
    fn gameplay_studio_refuses_bad_paths_and_lobby_launch() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("Mods/Main");
        create_project(&root).unwrap();
        for name in [
            "../leak",
            "a/../../b",
            "d:foo",
            "a\\b.lua",
            "a. ",
            "/abc",
            "a/b/c/d.json",
        ] {
            assert!(source_path(name).is_err(), "{name}");
        }
        let exe = base.path().join("Oreo.exe");
        fs::write(&exe, "placeholder").unwrap();
        fs::write(base.path().join("spawn.ini"), "[Settings]\nPlayerCount=2\n").unwrap();
        let mut w = Workspace::open(&root, Some(&exe), true).unwrap();
        let revision = w.dispatch("/api/open", b"{}").unwrap()["revision"].clone();
        for id in [
            "../spawnmap.ini",
            "game/../spawn.ini",
            "project/missing.map",
        ] {
            let request = json!({"revision":revision,"map":id});
            assert!(
                w.dispatch("/api/play", request.to_string().as_bytes())
                    .is_err()
            );
        }
        fs::write(
            base.path().join("config.toml"),
            "[paths]\nra2_dir = \"data\"\nsettings_dir = \".\"\n",
        )
        .unwrap();
        fs::create_dir(base.path().join("data")).unwrap();
        let doc = Document::read(&w.root).unwrap();
        let sub = root.join("Maps/arena");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("test.map"), b"map content").unwrap();
        let mut zip = zip::ZipArchive::new(File::open(w.export().unwrap()).unwrap()).unwrap();
        assert_eq!(zip.by_name("Maps/arena/test.map").unwrap().size(), 11);
        let tmp = w.prepare(&doc, "sample/breakwater.map").unwrap();
        assert_eq!(
            fs::read_to_string(base.path().join("spawn.ini")).unwrap(),
            "[Settings]\nPlayerCount=2\n"
        );
        assert!(!base.path().join("spawnmap.ini").exists());
        assert!(
            fs::read_to_string(tmp.path().join("spawn.ini"))
                .unwrap()
                .contains("PlayerCount=1")
        );
        assert!(
            tmp.path()
                .join("Mods/Main/Plugins/Main/logic.lua")
                .is_file()
        );
        assert!(w.child.is_none());
    }
}
