//! Optimistic, guarded changes. Validate in a separate project, write the
//! before-images first, use atomic file replacement, reverse on a failed write.
use super::*;
use content::{Image, SINGLE, role_kind, safe};
use index::Graph;
use std::fs::OpenOptions;

pub(super) fn folder(root: &Path, leaf: &str) -> Result<PathBuf> {
    content::name(leaf)?;
    let p = root.join(leaf);
    match fs::create_dir(&p) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    ensure!(plain(&p)?.is_dir(), "not a directory: {leaf}");
    Ok(p)
}
pub(super) fn home(ws: &Workspace) -> Result<PathBuf> {
    let output = ws.output()?;
    // Studio accepts project names such as Demo~1. Never use those as
    // archive components or alias a normal project named after the digest.
    if content::name(&ws.name).is_err() {
        let parent = folder(&output, "ForgeById")?;
        return folder(&parent, &sha256_hex(ws.name.as_bytes()));
    }
    folder(&folder(&output, "Forge")?, &ws.name)
}
pub(in super::super) fn lock(ws: &Workspace) -> Result<File> {
    let path = home(ws)?.join("write.lock");
    if fs::symlink_metadata(&path).is_ok() {
        ensure!(plain(&path)?.is_file(), "invalid lock");
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.try_lock()
        .context("conflict: another Forge write is in progress")?;
    Ok(file)
}
fn current(ws: &Workspace, path: &str) -> Result<Option<Vec<u8>>> {
    safe(path)?;
    let mut dir = ws.root.clone();
    for part in path.split('/') {
        dir.push(part);
        if fs::symlink_metadata(&dir).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return Ok(None);
        }
        plain(&dir)?;
    }
    Ok(Some(read_bounded(&dir, SINGLE)?))
}
fn swap(ws: &Workspace, k: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> Result<()> {
    ensure!(
        old == current(ws, k)?.as_deref(),
        "conflict: file changed: {k}"
    );
    let mut dir = ws.root.clone();
    let mut pieces = k.split('/').peekable();
    while let Some(part) = pieces.next() {
        if pieces.peek().is_some() {
            dir = folder(&dir, part)?;
        }
    }
    let path = ws.root.join(k);
    match (old, new) {
        (Some(_), Some(data)) => replace_file(&path, data)?,
        (None, Some(data)) => {
            let mut t = tempfile::NamedTempFile::new_in(&dir)?;
            t.write_all(data)?;
            t.as_file().sync_all()?;
            t.persist_noclobber(path).map_err(|e| e.error)?;
        }
        // Only the inverse of an unchanged, verified creation may unlink a file.
        (Some(_), None) => fs::remove_file(path)?,
        (None, None) => bail!("missing before and after"),
    }
    Ok(())
}
// Once rollback begins, never roll forward already recovered files just
// because another writer changed one destination. Preserve that writer's data.
fn rollback(ws: &Workspace, from: &Image, to: &Image, files: &[String]) -> Result<()> {
    let mut conflicts = vec![];
    for k in files.iter().rev() {
        if swap(
            ws,
            k,
            from.files.get(k).map(AsRef::as_ref),
            to.files.get(k).map(AsRef::as_ref),
        )
        .is_err()
        {
            conflicts.push(k);
        }
    }
    ensure!(
        conflicts.is_empty(),
        "conflict: recovery skipped files changed by another writer: {conflicts:?}"
    );
    Ok(())
}
fn write_set(ws: &Workspace, a: &Image, b: &Image, files: &[String]) -> Result<()> {
    for (i, k) in files.iter().enumerate() {
        if let Err(err) = swap(
            ws,
            k,
            a.files.get(k).map(AsRef::as_ref),
            b.files.get(k).map(AsRef::as_ref),
        ) {
            rollback(ws, b, a, &files[..i])
                .with_context(|| format!("failed to commit {k}: {err:#}"))?;
            return Err(err);
        }
    }
    Ok(())
}
pub(super) fn snapshot(ws: &Workspace, base: &str) -> Result<Image> {
    let current = Image::read(ws)?;
    ensure!(
        current.revision() == base,
        "conflict: project content changed, re-read project.index"
    );
    Ok(current)
}
pub(super) fn commit(ws: &Workspace, a: &Image, b: &Image) -> Result<Value> {
    let _lock = lock(ws)?;
    let base = a.revision();
    let next = b.revision();
    let modified = a.diffs(b);
    ensure!(!modified.is_empty(), "empty transaction");
    ensure!(modified.len() <= 512, "transaction file limit");
    let root = folder(&home(ws)?, "history")?;
    let mut entries = BTreeMap::new();
    for k in &modified {
        let prior = a.files.get(k);
        ensure!(b.files.contains_key(k), "unexpected removal");
        ensure!(
            prior.map(AsRef::as_ref) == current(ws, k)?.as_deref(),
            "conflict: untracked or modified destination {k}"
        );
        entries.insert(
            k,
            json!({"before":prior.map(|v|sha256_hex(v)), "after":sha256_hex(&b.files[k])}),
        );
    }
    let meta = json!({"project":ws.name,"base":base,"next":next,"entries":entries,"time":time_id().to_string()});
    let raw = serde_json::to_vec_pretty(&meta)?;
    let key = sha256_hex(&raw);
    let dir = root.join(&key);
    fs::create_dir(&dir)?;
    for k in &modified {
        if let Some(v) = a.files.get(k) {
            put_file(&dir, &Path::new("before").join(k), v)?;
        }
    }
    put_file(&dir, Path::new("journal.json"), &raw)?;
    // Avoid publishing a new manifest until all of its entry points exist.
    let mut paths = modified.into_iter().collect::<Vec<_>>();
    paths.sort_by_key(|k| k.ends_with("/plugin.toml"));
    snapshot(ws, &base)?;
    write_set(ws, a, b, &paths).with_context(|| format!("transaction {key}"))?;
    if let Err(err) = snapshot(ws, &next) {
        rollback(ws, b, a, &paths)
            .with_context(|| format!("concurrent edits, see journal {key}"))?;
        return Err(err);
    }
    Ok(json!({"revision":next,"undo":key,"files":paths}))
}
pub(super) fn undo(ws: &Workspace, p: &Value) -> Result<Value> {
    let _lock = lock(ws)?;
    let a = snapshot(ws, field(p, "base")?)?;
    let key = field(p, "undo")?;
    ensure!(
        key.len() == 64 && key.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid undo ID"
    );
    let root = home(ws)?;
    let path = Path::new("history").join(key);
    check_path(&root, &path, false)?;
    let dir = root.join(path);
    let raw = read_bounded(&dir.join("journal.json"), 1 << 20)?;
    ensure!(sha256_hex(&raw) == key, "journal mismatch");
    let j: Value = serde_json::from_slice(&raw)?;
    ensure!(
        j["project"] == ws.name && j["next"] == a.revision(),
        "conflict: only undo the matching revision"
    );
    let mut b = a.clone();
    let mut paths = vec![];
    for (name, entry) in j["entries"].as_object().context("invalid journal")? {
        safe(name)?;
        let next = a.files.get(name).context("unknown undo target")?;
        ensure!(
            entry["after"] == sha256_hex(next),
            "conflict: {name} no longer matches"
        );
        if !entry["before"].is_null() {
            let prior = Path::new("before").join(name);
            check_path(&dir, &prior, false)?;
            let data = read_bounded(&dir.join(prior), SINGLE)?;
            ensure!(entry["before"] == sha256_hex(&data), "backup mismatch");
            b.files.insert(name.clone(), data.into());
        } else {
            b.files.remove(name);
        }
        paths.push(name.clone());
    }
    ensure!(j["base"] == b.revision(), "backup is incomplete");
    // Restore the original role map from the staged manifest, never the journal.
    {
        let temp = ws.validation_dir(&std::env::temp_dir())?;
        let folder = temp.path().join("Restore");
        b.stage(&folder)?;
        let original = Image::read(&Workspace::open(&folder, None, false)?)?;
        ensure!(original.files == b.files, "invalid restored inventory");
        b.roles = original.roles;
    }
    // Undo restores the verified before-images, including the script
    // or INI error that the transaction fixed. Report diagnostics separately:
    // a restored version need not be a valid release candidate.
    let diagnostic = b.check(ws).err().map(|e| format!("{e:#}"));
    paths.sort_by_key(|k| !k.ends_with("/plugin.toml"));
    snapshot(ws, field(p, "base")?)?;
    write_set(ws, &a, &b, &paths).with_context(|| format!("undo {key}"))?;
    if let Err(err) = snapshot(ws, field(&j, "base")?) {
        rollback(ws, &b, &a, &paths).with_context(|| format!("undo failed, see journal {key}"))?;
        return Err(err);
    }
    Ok(
        json!({"revision":j["base"],"restored":paths,"valid":diagnostic.is_none(),"diagnostic":diagnostic}),
    )
}

pub(super) fn inventory(ws: &Workspace, p: &Value) -> Result<Value> {
    let image = Image::read(ws)?;
    let graph = Graph::new(&image)?;
    let mut view = graph.inspect(p)?;
    view["revision"] = json!(image.revision());
    view["acceptance"] = json!(image.acceptance());
    if let Some(target) = p["target"].as_str()
        && let Some(raw) = image.files.get(target)
    {
        if target.starts_with("Scenarios/") {
            view["scenario"] = serde_json::from_str(&normalized(raw)?)?;
        } else if INIS.contains(&target) {
            view["text"] = json!(normalized(raw)?);
        }
        view["sha256"] = json!(sha256_hex(raw));
    }
    if p.get("target").is_none() {
        view["files"]=json!(image.files.iter().map(|(path,v)|json!({"path":path,"kind":role_kind(&image,path),"size":v.len(),"sha256":sha256_hex(v)})).collect::<Vec<_>>());
        view["roles"] = json!(image.roles);
    }
    Ok(view)
}

pub(super) fn proposal(
    ws: &Workspace,
    data: Option<&Path>,
    p: &Value,
) -> Result<(Image, Image, Value)> {
    let a = snapshot(ws, field(p, "base")?)?;
    let edits = p["edits"].as_array().context("expected edit list")?;
    ensure!((1..=160).contains(&edits.len()), "expected 1..160 edits");
    let mut b = a.clone();
    for (i, v) in edits.iter().enumerate() {
        if v["op"] == "map" {
            let resolved = resolve_terrain(ws, data)?;
            b.add_map(v, resolved.as_deref())
                .with_context(|| format!("map edit {i}"))?;
        } else {
            b.edit(v).with_context(|| format!("edit {i}"))?;
        }
    }
    let check = b.check(ws)?;
    let diff = a.diffs(&b);
    ensure!(!diff.is_empty(), "empty transaction");
    let mut loose = false;
    let mut network = false;
    let files=diff.iter().map(|k|{
        let kind=role_kind(&b,k);
        use vera20k_core::util::mod_package::identity;
        let key=k.split('/').map(identity::name_key).collect::<Vec<_>>().join("/");
        let local=matches!(kind,"presentation"|"editor") || (!key.contains('/')&&identity::uncompared(&key))||identity::only_shown(&key);
        if !local { loose=true; if kind!="test"{network=true;} }
        json!({"path":k,"kind":kind,"before":a.files.get(k).map(|v|sha256_hex(v)), "after":sha256_hex(&b.files[k])})
    }).collect::<Vec<_>>();
    let report = json!({"base":a.revision(),"candidate":b.revision(),"saved":false,"check":check,"files":files,
        "impact":Graph::new(&a)?.changes(&Graph::new(&b)?),"recheckMultiplayer":loose||network, "recheckLooseMultiplayer":loose,"recheckPackMultiplayer":network,
        "acceptanceChanged":a.acceptance()!=b.acceptance()});
    Ok((a, b, report))
}

pub(super) fn describe() -> Value {
    json!({"base":"project.index revision covers all managed content including acceptance scenarios",
        "workflow":["project.index","project.plan {base,edits}","project.verify {base,edits}","project.apply {base,edits,candidate,verify:true}","project.undo {base,undo}"],
        "targets":"plugin.id/group/name. $layout and $data select full roles. path starts with /, array indexes from zero. expected is optional.",
        "operations":{"map":"name (stem),spec,expected? (required sha256 for replacement)",
            "create":"target,path?,value (new keys only)",
            "set":"target,path?,value,expected? (existing keys only)",
            "append":"target,path?,value,expected?",
            "remove":"target,path?,expected?",
            "bind_effect":"target ability,value effect name",
            "add_component":"target archetype,component,value? (initial values)",
            "plugin":"id,folder,version?,data?,simulation?,presentation?,layout?,budget?,critical?,dependencies?,settings?",
            "source":"plugin,role (simulation or presentation),text",
            "ini":"name,text for mod.ini, rulesmd.ini, artmd.ini, aimd.ini",
            "asset":"plugin,name,base64,expected? (declare new, or replace a declared resource by previous sha256)",
            "scenario":"name,scenario (add only, existing acceptance cannot be edited)"},
        "example":{"op":"set","target":"lab.arc/abilities/Arc","path":"/cost/attributes/charge","expected":30,"value":40}})
}
