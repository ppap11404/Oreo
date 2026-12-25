//! The desktop editor runs without a cloud account, external packages or
//! the game itself. The loopback UI edits one explicit mod directory.
//! A browser cannot supply a project path, process path or launch arguments.
#![allow(unused_crate_dependencies)]
#[cfg(not(target_arch = "wasm32"))]
mod project;
#[cfg(not(target_arch = "wasm32"))]
mod server;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
    use std::path::PathBuf;
    let mut args = std::env::args_os().skip(1);
    let mut root = None;
    let mut launch = None;
    let mut web = None;
    let mut auto = true;
    let mut demo = false;
    let mut init = false;
    let mut export = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--mod") => {
                root = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("missing --mod path"))?,
                ))
            }
            Some("--game") => {
                launch = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("missing --game path"))?,
                ))
            }
            Some("--web") => {
                web = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("missing --web path"))?,
                ))
            }
            Some("--new") => init = true,
            Some("--no-open") => auto = false,
            Some("--demo") => demo = true,
            Some("--export") => export = true,
            Some("--help" | "-h") => {
                println!(
                    "OreoStudio --mod <directory> [--new] [--game <Oreo.exe>] [--no-open] [--demo] [--export]"
                );
                return Ok(());
            }
            _ => anyhow::bail!("invalid option: {:?}", arg),
        }
    }
    let root = root.unwrap_or_else(|| PathBuf::from("Mods").join("Breakwater"));
    if init {
        project::create_project(&root)?;
    }
    let workspace = project::Workspace::open(&root, launch.as_deref(), demo)?;
    if export {
        println!("{}", workspace.export()?.display());
        return Ok(());
    }
    server::serve(workspace, auto, web)
}

#[cfg(target_arch = "wasm32")]
fn main() {}
