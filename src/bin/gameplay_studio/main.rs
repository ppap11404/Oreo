//! The desktop editor runs without a cloud account or a running game.
//! The standard desktop entry uses Slint directly, with no listener or browser.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![allow(unused_crate_dependencies)]
#[cfg(not(target_arch = "wasm32"))]
mod project;
#[cfg(not(target_arch = "wasm32"))]
mod server;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    match run() {
        Ok(Some(value)) => {
            println!("{value}");
            if value["ok"] == false
                || (value.get("jsonrpc").is_some()
                    && (value.get("error").is_some() || value["result"]["ok"] == false))
            {
                return std::process::ExitCode::FAILURE;
            }
        }
        Ok(None) => (),
        Err(e) => {
            if std::env::args_os()
                .any(|a| a == "--json" || a == "--rpc" || a == "--serve" || a == "--listen")
            {
                println!(
                    "{}",
                    serde_json::json!({"ok":false,"error":format!("{e:#}")})
                );
            } else {
                eprintln!("{e:#}");
                if std::env::args_os().len() == 1 {
                    let _ = oreo_studio::show_startup_error(&format!(
                        "{e:#}\n\n请检查游戏目录下的 Mods 项目及其读写权限。"
                    ));
                }
            }
            return std::process::ExitCode::FAILURE;
        }
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(not(target_arch = "wasm32"))]
fn run() -> anyhow::Result<Option<serde_json::Value>> {
    use anyhow::{Context, bail, ensure};
    use serde_json::json;
    use std::{io::Read, path::PathBuf};
    let mut args = std::env::args_os().skip(1);
    let mut root = None;
    let mut launch = None;
    let mut web = None;
    let mut auto = true;
    let mut demo = false;
    let mut init = false;
    let mut json_mode = false;
    let mut action = None;
    let mut input = None;
    let mut scenario = None;
    let mut archive = None;
    let mut forge = None;
    let mut data_dir = None;
    let mut map = None;
    let mut frames = 180u32;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--mod") => root = Some(PathBuf::from(args.next().context("missing --mod path")?)),
            Some("--game") => {
                launch = Some(PathBuf::from(args.next().context("missing --game path")?))
            }
            Some("--web") => web = Some(PathBuf::from(args.next().context("missing --web path")?)),
            Some("--new") => init = true,
            Some("--no-open") => auto = false,
            Some("--demo") => demo = true,
            Some("--json") => json_mode = true,
            Some("--rpc" | "--serve" | "--listen") => {
                ensure!(
                    action.replace("forge".to_owned()).is_none(),
                    "Choose one operation"
                );
                forge = Some(match arg.to_str().unwrap() {
                    "--rpc" => project::forge::Entry::Once(PathBuf::from(
                        args.next().context("missing request file or -")?,
                    )),
                    "--serve" => project::forge::Entry::Stdio,
                    _ => project::forge::Entry::listener(
                        &args
                            .next()
                            .context("missing port, 0 for auto")?
                            .to_string_lossy(),
                    )?,
                });
            }
            Some("--unpack") => {
                ensure!(
                    action.replace("unpack".to_owned()).is_none(),
                    "Choose one operation"
                );
                archive = Some(PathBuf::from(args.next().context("missing .oreopak")?));
            }
            Some("--data") => {
                data_dir = Some(PathBuf::from(
                    args.next().context("missing data directory")?,
                ))
            }
            Some("--scenario") => {
                ensure!(
                    action.replace("--scenario".to_owned()).is_none(),
                    "Choose one operation"
                );
                scenario = Some(PathBuf::from(
                    args.next().context("missing scenario JSON file or -")?,
                ));
            }
            Some("--draft") => {
                input = Some(PathBuf::from(
                    args.next().context("missing --draft file or -")?,
                ))
            }
            Some("--frames") => {
                frames = args
                    .next()
                    .context("missing --frames")?
                    .to_string_lossy()
                    .parse()?
            }
            Some(
                op @ ("--inspect" | "--check" | "--apply" | "--maps" | "--play" | "--run"
                | "--suite" | "--export" | "--describe"),
            ) => {
                ensure!(
                    action.replace(op.to_owned()).is_none(),
                    "Choose one operation"
                );
                if matches!(op, "--play" | "--run") {
                    map = Some(
                        args.next()
                            .context("missing map ID")?
                            .into_string()
                            .map_err(|_| anyhow::anyhow!("invalid map ID"))?,
                    );
                }
            }
            Some("--help" | "-h") => {
                println!(
                    "OreoStudio [--mod Mods/Name] [--new] [--game Oreo.exe] [--no-open]\n\
                    Automation: --json [--describe | --inspect | --check [--draft FILE] | --apply --draft FILE | --maps | --play ID [--frames 180] | --run ID --draft FILE | --scenario FILE [--draft FILE] | --suite [--draft FILE] | --export]\n\
                    Forge: --rpc FILE | --serve (stdio JSON-RPC) | --listen PORT (localhost). Optional --data PATH. Import: --unpack PACKAGE --mod NEW_DIRECTORY.\n\
                    FILE can be - for stdin. --play runs a muted, hidden test. GUI Play asks for a map."
                );
                return Ok(None);
            }
            _ => bail!("invalid option: {:?}", arg),
        }
    }
    let action = action.as_deref().or(json_mode.then_some("--inspect"));
    if let Some(path) = archive {
        ensure!(
            input.is_none() && !init && !demo,
            "unpack only supports --mod and --json"
        );
        return Ok(Some(project::forge::unpack(
            &path,
            root.as_deref()
                .context("--unpack requires --mod NEW_DIRECTORY")?,
        )?));
    }
    if action == Some("--describe") {
        return Ok(Some(
            json!({"ok":true,"api":1,"workflow":"--run ID --draft - --frames 180 validates and tests before saving and exporting","steps":["--new --json","--inspect","--check --draft -","--apply --draft -","--maps","--play ID --frames 180","--scenario FILE --json","--suite --json","--export"],"draft":{"revision":"from --inspect","edits":[{"folder":"Main","role":"presentation","text":"-- full UTF-8 source\n"}]},"limits":{"bytes":16777216,"frames":[1,3600]},"roles":"Use keys from plugins[].sources. Re-read after each save.","launch":"--play accepts a returned map ID. Use trusted maps only.",
            "scenario":project::Workspace::trial_format(),"forge":project::forge::interface()}),
        ));
    }
    ensure!(
        input.is_none()
            || matches!(
                action,
                Some("--apply" | "--check" | "--run" | "--scenario" | "--suite")
            ),
        "--draft requires --check, --apply, --scenario, --suite or --run"
    );
    ensure!(
        !matches!(action, Some("--apply" | "--run")) || input.is_some(),
        "--apply and --run require --draft FILE"
    );
    let home = std::env::current_exe()?
        .canonicalize()?
        .parent()
        .context("missing executable directory")?
        .to_owned();
    let default = root.is_none();
    let root = root.unwrap_or_else(|| {
        let mods = home.join("Mods");
        let sample = mods.join("Breakwater");
        if sample.join("Plugins").is_dir() {
            sample
        } else if !mods.join("MyMode").exists() && mods.join("EngineLab/Plugins").is_dir() {
            mods.join("EngineLab")
        } else {
            mods.join("MyMode")
        }
    });
    if init || (default && action.is_none() && !root.try_exists()?) {
        project::create_project(&root)?;
    }
    if launch.is_none()
        && root
            .canonicalize()?
            .parent()
            .and_then(std::path::Path::parent)
            == Some(home.as_path())
    {
        launch = ["Oreo.exe", "vera20k.exe", "vera20k"]
            .into_iter()
            .map(|name| home.join(name))
            .find(|p| p.is_file());
    }
    let mut workspace = project::Workspace::open(&root, launch.as_deref(), demo)?;
    if let Some(entry) = forge {
        ensure!(web.is_none() && !demo, "Use a standalone Forge process");
        return project::forge::run(entry, workspace, data_dir);
    }
    let Some(op) = action else {
        if !auto || web.is_some() {
            // Explicit compatibility path for automation against the previous UI.
            server::serve(workspace, auto, web)?;
        } else {
            let parent = root
                .canonicalize()?
                .parent()
                .context("项目没有父目录")?
                .to_owned();
            oreo_studio::open(move |op, body| {
                if op == "projects" {
                    let mut projects = vec![];
                    for item in std::fs::read_dir(&parent)?.take(4096) {
                        let dir = item?;
                        if dir.file_type()?.is_dir() && dir.path().join("Plugins").is_dir() {
                            projects.push(dir.file_name().to_string_lossy().into_owned());
                        }
                    }
                    projects.sort();
                    return Ok(json!(projects));
                }
                if matches!(op, "switch" | "new") {
                    let name = body.as_str().context("请输入项目名称")?;
                    ensure!(
                        project::safe_component(name),
                        "项目名不能包含路径或特殊符号"
                    );
                    let path = parent.join(name);
                    if op == "new" {
                        project::create_project(&path)?;
                    }
                    let mut next = project::Workspace::open(&path, launch.as_deref(), false)?;
                    let response = next.dispatch("/api/open", b"{}")?;
                    workspace = next;
                    return Ok(response);
                }
                workspace.dispatch(&format!("/api/{op}"), &serde_json::to_vec(&body)?)
            })?;
        }
        return Ok(None);
    };
    fn input_bytes(path: PathBuf, limit: u64) -> anyhow::Result<Vec<u8>> {
        let reader: Box<dyn Read> = if path.as_os_str() == "-" {
            Box::new(std::io::stdin())
        } else {
            Box::new(std::fs::File::open(path)?)
        };
        let mut data = Vec::new();
        reader.take(limit + 1).read_to_end(&mut data)?;
        ensure!(data.len() as u64 <= limit, "Input too large");
        Ok(data)
    }
    let mut result = match op {
        "--suite" => {
            let draft = input.map(|v| input_bytes(v, 16 << 20)).transpose()?;
            workspace.run_suite(draft.as_deref())?
        }
        "--scenario" => {
            let path = scenario.context("missing trial file")?;
            ensure!(
                path.as_os_str() != "-" || input.as_ref().is_none_or(|v| v.as_os_str() != "-"),
                "stdin can be used only once"
            );
            let plan = input_bytes(path, 128 << 10)?;
            let draft = input.map(|v| input_bytes(v, 16 << 20)).transpose()?;
            workspace.run_scenario(&plan, draft.as_deref())?
        }
        "--inspect" => workspace.dispatch("/api/open", b"{}")?,
        "--maps" => workspace.dispatch("/api/maps", b"{}")?,
        "--play" => workspace.play_test(&map.context("missing map ID")?, frames)?,
        "--export" => {
            let archive = workspace.export()?;
            if !json_mode {
                println!("{}", archive.display());
                return Ok(None);
            }
            json!({"archive":archive})
        }
        "--apply" | "--check" | "--run" => {
            let body = if let Some(file) = input {
                input_bytes(file, 16 << 20)?
            } else {
                let current = workspace.dispatch("/api/open", b"{}")?;
                serde_json::to_vec(&json!({"revision":current["revision"],"edits":[]}))?
            };
            let body = body.strip_prefix(&[239, 187, 191]).unwrap_or(&body);
            if op == "--run" {
                workspace.run_draft(body, &map.context("missing map ID")?, frames)?
            } else {
                workspace.dispatch(
                    if op == "--apply" {
                        "/api/save"
                    } else {
                        "/api/check"
                    },
                    body,
                )?
            }
        }
        _ => bail!("unknown action"),
    };
    if result.get("ok").is_none() {
        result["ok"] = json!(true);
    }
    Ok(Some(result))
}

#[cfg(target_arch = "wasm32")]
fn main() {}
