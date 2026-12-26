//! Offline matches use a fresh working directory, never the lobby's spawn files.
use super::scenario::Trial;
use super::*;
use vera20k_core::{map::map_file::MapFile, util::config::GameConfig};

pub(super) const SAMPLE: &[u8] =
    include_bytes!("../../../examples/gameplay/Breakwater/Maps/breakwater.map");
#[path = "../../studio_session.rs"]
mod studio_session;
const PROFILE: &str = "[Intro]\nPlay=no\n[Audio]\nSoundVolume=0\nVoiceVolume=0\nScoreVolume=0\nMusicVolume=0\nInGameMusic=no\n[Video]\nScreenWidth=1280\nScreenHeight=720\nWindowed=yes\n[VERA]\nGameResolution=1280x720\nFullScreen=no\n";

pub(super) struct Preview {
    child: Child,
    // If the editor closes before the game, keep its working files available.
    folder: Option<tempfile::TempDir>,
    map: String,
    expected: Option<u32>,
    plugins: Vec<String>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_)))
            && let Some(dir) = self.folder.take()
        {
            let _ = dir.keep();
        }
    }
}

fn scan(
    root: &Path,
    dir: &Path,
    depth: usize,
    prefix: &str,
    entries: &mut BTreeMap<String, PathBuf>,
    budget: &mut usize,
) -> Result<()> {
    if !dir.try_exists()? || !plain(dir)?.is_dir() {
        return Ok(());
    }
    for item in fs::read_dir(dir)? {
        ensure!(*budget > 0, "地图目录项超过 8192");
        *budget -= 1;
        let path = item?.path();
        let Some(name) = path
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|v| safe_component(v))
        else {
            continue;
        };
        let Ok(meta) = plain(&path) else { continue };
        if meta.is_dir()
            && depth > 0
            && !["CustomMissions", "RA2Campaign", "YRCampaign", "Campaign"]
                .iter()
                .any(|v| name.eq_ignore_ascii_case(v))
        {
            scan(root, &path, depth - 1, prefix, entries, budget)?;
        } else if meta.is_file()
            && (1..=16 << 20).contains(&meta.len())
            && path
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "map" | "mpr" | "yrm"))
        {
            let rel = path
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            entries.insert(format!("{prefix}/{rel}"), path);
        }
    }
    Ok(())
}

pub(super) fn project_maps(root: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut entries = BTreeMap::new();
    let maps = root.join("Maps");
    scan(&maps, &maps, 4, "project", &mut entries, &mut 8192)?;
    entries
        .into_values()
        .map(|p| Ok(p.strip_prefix(root)?.to_owned()))
        .collect()
}

// Match the result and process status together. Disconnects and failures
// never count as completed trials. The frame requirement is checked separately.
fn completed_match(report: &Value, code: Option<i32>) -> bool {
    let expected = match report["result"].as_str() {
        Some("quit") => 0,
        Some("won") => 10,
        Some("lost") => 11,
        Some("draw") => 12,
        _ => return false,
    };
    code == Some(expected) && report["exit_code"] == expected
}

#[cfg(test)]
#[test]
fn gameplay_studio_validates_match_exit_pairs() {
    for (outcome, code) in [("quit", 0), ("won", 10), ("lost", 11), ("draw", 12)] {
        let report = json!({"result": outcome, "exit_code": code});
        assert!(completed_match(&report, Some(code)));
        assert!(!completed_match(&report, Some(1)));
        assert!(!completed_match(&report, None));
    }
    assert!(!completed_match(
        &json!({"result": "disconnected", "exit_code": 13}),
        Some(13)
    ));
    assert!(!completed_match(
        &json!({"result": "won", "exit_code": 0}),
        Some(0)
    ));
}

// A stopped module is a warning: the engine can keep simulating without it.
fn script_failure(line: &str) -> bool {
    (line.contains(" ERROR ")
        && (line.contains("gameplay]") || line.contains("ext_module") || line.contains("lua")))
        || (line.contains(" WARN ")
            && line.contains("ext_module]")
            && (line.contains(" module stopped in ") || line.contains("client module stopped:")))
}

#[cfg(test)]
#[test]
fn gameplay_studio_detects_disabled_modules_even_if_match_continues() {
    for reason in [
        "Mod module stopped in on_frame",
        "Map module stopped in on_event",
        "client module stopped: trap",
    ] {
        assert!(script_failure(&format!("[time WARN  ext_module] {reason}")));
    }
    assert!(script_failure("[time ERROR gameplay] sample UI: failed"));
    assert!(!script_failure(
        "[time WARN  ext_module] ordinary diagnostic"
    ));
    assert!(!script_failure(
        "[time INFO  ext_module] Mod module stopped in log message"
    ));
}

impl Workspace {
    fn maps(&self) -> Result<BTreeMap<String, PathBuf>> {
        let mut entries = BTreeMap::new();
        let mut budget = 8192;
        for (prefix, root) in [
            ("project", Some(self.root.as_path())),
            ("game", self.game.as_deref().and_then(Path::parent)),
        ] {
            if let Some(root) = root {
                let dir = root.join("Maps");
                scan(&dir, &dir, 4, prefix, &mut entries, &mut budget)?;
            }
        }
        Ok(entries)
    }

    pub(super) fn map_list(&self) -> Result<Value> {
        let mut ids: Vec<_> = self.maps()?.into_keys().collect();
        ids.sort_by_key(|id| !id.starts_with("project/"));
        ids.push("sample/breakwater.map".to_owned());
        Ok(json!({"maps":ids}))
    }

    pub(super) fn map_bytes(&self, id: &str) -> Result<Vec<u8>> {
        if id == "sample/breakwater.map" {
            return Ok(SAMPLE.to_vec());
        }
        let path = self
            .maps()?
            .remove(id)
            .context("未找到所选地图，请重新选择")?;
        read_bounded(&path, 16 << 20)
    }

    pub(super) fn prepare(&self, doc: &Document, id: &str) -> Result<tempfile::TempDir> {
        let bytes = self.map_bytes(id)?;
        let tmp = self.offline_folder(&bytes)?;
        let dir = tmp.path();
        let project = dir.join("Mods").join(&self.name);
        for (rel, data) in &doc.files {
            put_file(&project, rel, data)?;
        }
        let mut total = 0;
        for rel in self.extra(doc, true)? {
            if doc.files.contains_key(&rel) {
                continue;
            }
            let data = read_bounded(&self.root.join(&rel), 128 << 20)?;
            total += data.len();
            ensure!(total <= 512 << 20, "试玩资源超过 512 MiB");
            put_file(&project, &rel, &data)?;
        }
        if let Some(rel) = id.strip_prefix("project/") {
            // The ID has already been resolved by maps(), not used as a user path.
            let staged = project.join("Maps").join(rel);
            ensure!(
                read_bounded(&staged, 16 << 20)? == bytes,
                "地图在准备时有变更"
            );
        }
        ensure!(
            Document::read(&self.root)?.revision == doc.revision,
            "启动时项目已变更"
        );
        Ok(tmp)
    }

    fn offline_folder(&self, bytes: &[u8]) -> Result<tempfile::TempDir> {
        let exe = self.game.as_deref().context("未配置试玩程序")?;
        let game = exe.parent().context("无效的试玩目录")?;
        let map = MapFile::from_bytes(bytes).context("读取地图失败")?;
        ensure!(
            map.waypoints.contains_key(&0) && map.waypoints.contains_key(&1),
            "此地图缺少 0、1 号出生点，请选择双人或多人遭遇战地图"
        );
        let spawn = studio_session::offline(bytes == SAMPLE);
        let config = GameConfig::load_from(game, exe)?;
        let assets = pretty(
            &fs::canonicalize(&config.paths.ra2_dir)
                .context("请检查游戏 config.toml 的 ra2_dir")?,
        )
        .replace('\\', "/");
        let profile = format!(
            "[paths]\nra2_dir = {}\nsettings_dir = \".\"\n",
            serde_json::to_string(&assets)?
        );
        let tmp = tempfile::Builder::new()
            .prefix("Play-")
            .tempdir_in(self.output()?)?;
        let dir = tmp.path();
        for (file, text) in [
            ("config.toml", profile.as_str()),
            ("spawn.ini", &spawn),
            ("VERA.INI", PROFILE),
            ("RA2MD.ini", PROFILE),
        ] {
            put_file(dir, Path::new(file), text.as_bytes())?;
        }
        put_file(dir, Path::new("spawnmap.ini"), bytes)?;
        Ok(tmp)
    }

    // Preserve F5/F6 reload after a validated editor save. A fresh setup never
    // aliases live mod files or the user's profile, even on Windows without links.
    pub(super) fn refresh_preview(&mut self, doc: &Document) -> Result<()> {
        let Some(run) = &mut self.child else {
            return Ok(());
        };
        if run.child.try_wait()?.is_some() {
            return Ok(());
        }
        let dir = run.folder.as_ref().unwrap().path();
        let root = dir.join("Mods").join(&self.name);
        check_path(dir, root.strip_prefix(dir)?, false)?;
        for (p, bytes) in &doc.files {
            if p.file_name().is_some_and(|s| s == AUTHORING) {
                continue;
            }
            if check_path(&root, p, true)? && read_bounded(&root.join(p), 8 << 20)? != *bytes {
                replace_file(&root.join(p), bytes)?;
            }
        }
        Ok(())
    }

    pub(super) fn launch(
        &mut self,
        doc: &Document,
        id: &str,
        frames: Option<u32>,
    ) -> Result<Value> {
        self.launch_trial(doc, id, frames, None)
    }

    fn launch_trial(
        &mut self,
        doc: &Document,
        id: &str,
        frames: Option<u32>,
        plan: Option<&Trial>,
    ) -> Result<Value> {
        self.ready_to_launch()?;
        let tmp = self.prepare(doc, id)?;
        let plugins = doc
            .plugins
            .iter()
            .map(|p| {
                format!(
                    "{}@{}",
                    p["id"].as_str().unwrap_or_default(),
                    p["version"].as_str().unwrap_or_default()
                )
            })
            .collect();
        self.launch_folder(tmp, id, frames, plan, plugins)
    }

    fn ready_to_launch(&mut self) -> Result<()> {
        ensure!(self.trial.is_none(), "场景测试中，请等待其完成");
        self.game.as_ref().context("未配置试玩程序")?;
        if let Some(c) = self.child.as_mut()
            && c.child.try_wait()?.is_none()
        {
            bail!("试玩正在运行。在对局中按 F12 后用 F5 或 F6 重载。")
        }
        Ok(())
    }

    pub(super) fn play_compiled(
        &mut self,
        id: &str,
        frames: u32,
        bytes: &[u8],
        records: &forge::content::Image,
        plugins: Vec<String>,
    ) -> Result<Value> {
        self.ready_to_launch()?;
        let tmp = self.offline_folder(bytes)?;
        records.stage(&tmp.path().join("Mods").join(&self.name))?;
        self.launch_folder(tmp, id, Some(frames), None, plugins)?;
        let result = self.await_exit(frames)?;
        ensure!(
            result["compiled"] == true,
            "game did not load compiled rules: {result}"
        );
        Ok(result)
    }

    fn launch_folder(
        &mut self,
        tmp: tempfile::TempDir,
        id: &str,
        frames: Option<u32>,
        plan: Option<&Trial>,
        plugins: Vec<String>,
    ) -> Result<Value> {
        let exe = self.game.as_ref().context("未配置试玩程序")?;
        if let Some(trial) = plan {
            let spawn = tmp.path().join("spawn.ini");
            let sample = fs::read_to_string(&spawn)? == studio_session::offline(true);
            replace_file(
                &spawn,
                studio_session::offline_seed(sample, trial.seed).as_bytes(),
            )?;
        }
        studio_session::validate(tmp.path(), exe)?;
        let mut command = Command::new(exe);
        command
            .current_dir(tmp.path())
            .env_remove("RA2_DIR")
            .env_remove("VERA20K_REQUIRE_RETAIL_ASSETS")
            .env_remove("RA2_QUICKPLAY")
            .env_remove("OREO_LUA_SYNC_PROBE")
            .env_remove("OREO_LUA_SYNC_LOG")
            .env_remove("OREO_STUDIO_PROBE")
            .env("RUST_LOG", "info,gameplay=info,ext_module=info")
            .env("OREO_STUDIO_PREVIEW", "1")
            .arg("--mod")
            .arg(&self.name)
            .args(["-WIN", "-SPAWN"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(count) = frames {
            ensure!((1..=3600).contains(&count), "--frames 取值 1 到 3600");
            let probe = json!({"protocol":1,"frames":plan.map_or(count,|p|p.frames),"visual":plan.is_some_and(|p|p.visual),
                "plugin":plan.map(|p|p.plugin.as_str()),"captures":plan.map_or(&[][..],|p|p.captures.as_slice())});
            put_file(
                tmp.path(),
                Path::new("studio-probe.json"),
                &serde_json::to_vec(&probe)?,
            )?;
            command
                .env("OREO_STUDIO_PROBE", "1")
                .env("VERA20K_SPAWN_HIDDEN_WINDOW", "1")
                .env("VERA20K_SPAWN_LEAVE_AT_FRAME", count.to_string());
        }
        let child = command.spawn()?;
        self.child = Some(Preview {
            child,
            folder: Some(tmp),
            map: id.to_owned(),
            expected: frames,
            plugins,
        });
        Ok(json!({"started":true,"spawn":true,"map":id}))
    }

    pub(super) fn status(&mut self) -> Result<Value> {
        let run = self.child.as_mut().context("无试玩记录")?;
        let Some(exit) = run.child.try_wait()? else {
            return Ok(json!({"running":true,"map":run.map}));
        };
        let dir = run.folder.as_ref().unwrap().path();
        let log = read_bounded(&dir.join("logs/ra2.log"), 16 << 20).unwrap_or_default();
        let text = String::from_utf8_lossy(&log);
        let report: Value = match read_bounded(&dir.join("spawn_result.json"), 1 << 20) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(_) => {
                let reason = text
                    .lines()
                    .rev()
                    .find(|l| l.contains(" ERROR "))
                    .unwrap_or("游戏未返回对局报告，请确认引擎版本和游戏数据。");
                return Ok(
                    json!({"ok":false,"running":false,"map":run.map,"report":{"result":"failed","exit_code":exit.code(),"frames":0,"reason":reason.chars().take(768).collect::<String>()}}),
                );
            }
        };
        let frames = report["frames"].as_u64().unwrap_or(0);
        let order = text
            .lines()
            .filter(|line| line.contains("gameplay] Gameplay SDK "))
            .find_map(|line| line.split_once("load order: ").map(|v| v.1))
            .unwrap_or_default();
        let loaded = run
            .plugins
            .iter()
            .all(|id| order.split(',').any(|entry| entry.trim() == id));
        let hud = text
            .lines()
            .any(|line| line.ends_with("gameplay] Gameplay HUD installed"));
        let errors: Vec<_> = text
            .lines()
            .filter(|line| script_failure(line))
            .take(10)
            .map(|v| v.chars().take(512).collect::<String>())
            .collect();
        let probe: Value = read_bounded(&dir.join("studio-result.json"), 1 << 20)
            .ok()
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or_default();
        let completed = completed_match(&report, exit.code());
        let ended = completed && matches!(report["result"].as_str(), Some("won" | "lost" | "draw"));
        let reached = run.expected.is_none_or(|n| frames >= u64::from(n));
        let healthy = loaded
            && (run.expected.is_none() || (probe["protocol"] == 1 && probe["disabled"] == 0))
            && hud
            && errors.is_empty()
            && completed
            && frames > 0;
        // A naturally finished match is a valid play-through. A scenario
        // separately requires every observation and capture that it requested.
        let ok = healthy && (reached || ended);
        Ok(
            json!({"running":false,"ok":ok,"completed":completed,"ended":ended,"framesReached":reached,"healthy":healthy,"map":run.map,"report":report,"plugins_loaded":loaded,"hud_loaded":hud,"compiled":text.lines().any(|l|l.ends_with("gameplay] Oreo compiled gameplay loaded")),"load_order":order,"script_errors":errors,"probe":probe}),
        )
    }

    pub fn play_test(&mut self, id: &str, frames: u32) -> Result<Value> {
        let doc = Document::read(&self.root)?;
        self.staged_check(&doc)?;
        self.test_snapshot(&doc, id, frames)
    }

    /// Exercise the edited sources in isolation. Never apply an untested edit
    /// or a draft based on a revision that changed while the match ran.
    pub fn run_draft(&mut self, bytes: &[u8], id: &str, frames: u32) -> Result<Value> {
        let original = Document::read(&self.root)?;
        let mut next = Document::read(&self.root)?;
        ensure!(
            original.revision == next.revision,
            "项目正在变化，请重新读取"
        );
        let changes = next.apply(serde_json::from_slice(bytes)?)?;
        let check = self.staged_check(&next)?;
        let played = self.test_snapshot(&next, id, frames)?;
        if played["ok"] != true || played["framesReached"] != true {
            return Ok(json!({"ok":false,"saved":false,"check":check,"preview":played}));
        }
        // Compare every exported resource against the actual match snapshot.
        // The ZIP also reads that snapshot, never a newer untested disk revision.
        let folder = self
            .child
            .as_ref()
            .and_then(|run| run.folder.as_ref())
            .context("试玩副本不可用")?;
        let snapshot = Self::open(&folder.path().join("Mods").join(&self.name), None, false)?;
        let tested = Document::read(&snapshot.root)?;
        ensure!(tested.files == next.files, "试玩脚本有变更");
        let resources = snapshot.extra(&tested, true)?;
        ensure!(
            resources == self.extra(&next, true)?,
            "试玩时资源列表有变更"
        );
        for path in resources {
            ensure!(
                read_bounded(&snapshot.root.join(&path), 128 << 20)?
                    == read_bounded(&self.root.join(&path), 128 << 20)?,
                "试玩时资源有变更，拒绝保存 {}",
                path.display()
            );
        }
        let backup = self.commit(&original, &next, &changes)?;
        let saved = Document::read(&self.root)?;
        ensure!(saved.files == next.files, "项目内容已改变，未导出");
        let archive = snapshot
            .export_into(&tested, self.output()?)
            .context("已保存，但导出失败")?;
        Ok(
            json!({"ok":true,"check":check,"preview":played,"saved":true,"revision":saved.revision,"backup":backup,"archive":pretty(&archive)}),
        )
    }

    fn test_snapshot(&mut self, doc: &Document, id: &str, frames: u32) -> Result<Value> {
        self.launch(doc, id, Some(frames))?;
        self.await_exit(frames)
    }

    pub(super) fn play_trial(
        &mut self,
        doc: &Document,
        plan: &Trial,
    ) -> Result<(Value, tempfile::TempDir)> {
        // Let the last requested observation and GPU readback finish before
        // the existing spawn driver asks the player to leave the game.
        let frames = plan.frames + 2;
        self.launch_trial(doc, &plan.map, Some(frames), Some(plan))?;
        let result = self.await_exit(frames)?;
        let folder = self
            .child
            .take()
            .and_then(|mut run| run.folder.take())
            .context("缺少试玩副本")?;
        Ok((result, folder))
    }

    fn await_exit(&mut self, frames: u32) -> Result<Value> {
        let start = std::time::Instant::now();
        loop {
            let status = self.status()?;
            if status["running"] == false {
                return Ok(status);
            }
            if start.elapsed().as_secs() > 180 + u64::from(frames) / 5 {
                let child = &mut self.child.as_mut().unwrap().child;
                child.kill()?;
                child.wait()?;
                bail!("后台试玩超时");
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    }
}

#[cfg(test)]
#[test]
fn gameplay_studio_lock_requires_private_settings_and_offline_recipe() {
    let base = tempfile::tempdir().unwrap();
    let game = base.path().canonicalize().unwrap();
    let exe = game.join("Oreo.exe");
    let work = game.join("StudioOutput/Play-test");
    fs::create_dir_all(&work).unwrap();
    fs::create_dir(game.join("data")).unwrap();
    fs::write(work.join("spawnmap.ini"), SAMPLE).unwrap();
    let config = |settings: &str| {
        fs::write(
            work.join("config.toml"),
            format!("[paths]\nra2_dir = \"../../data\"\nsettings_dir = \"{settings}\"\n"),
        )
        .unwrap()
    };
    config(".");
    for sample in [true, false] {
        fs::write(work.join("spawn.ini"), studio_session::offline(sample)).unwrap();
        studio_session::validate(&work, &exe).unwrap();
    }
    fs::write(
        work.join("spawn.ini"),
        studio_session::offline_seed(true, 987),
    )
    .unwrap();
    studio_session::validate(&work, &exe).unwrap();
    for seed in [0, u32::MAX] {
        fs::write(
            work.join("spawn.ini"),
            studio_session::offline_seed(true, seed),
        )
        .unwrap();
        assert!(studio_session::validate(&work, &exe).is_err());
    }
    fs::write(work.join("spawn.ini"), studio_session::offline(true)).unwrap();
    config("../..");
    assert!(studio_session::validate(&work, &exe).is_err());
    config(".");
    fs::write(
        work.join("spawn.ini"),
        studio_session::offline(true).replace("PlayerCount=1", "PlayerCount=2"),
    )
    .unwrap();
    assert!(studio_session::validate(&work, &exe).is_err());
    assert!(studio_session::validate(&game, &exe).is_err());
}
