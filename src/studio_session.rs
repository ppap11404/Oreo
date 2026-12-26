//! The editor and Windows startup share exactly two offline launch recipes.
//! A user-supplied lobby configuration never qualifies for a Studio lock.
pub(super) fn offline(sample: bool) -> String {
    offline_seed(sample, 1592590337)
}

pub(super) fn offline_seed(sample: bool, seed: u32) -> String {
    let text = include_str!("bin/gameplay_studio/offline.ini").replace("\r\n", "\n");
    let text = text.replace("Seed=1592590337", &format!("Seed={seed}"));
    if sample {
        text
    } else {
        text.replace("Bases=No", "Bases=Yes")
            .replace("Credits=0", "Credits=10000")
    }
}

pub(crate) fn validate(work: &std::path::Path, exe: &std::path::Path) -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    let game = exe.parent().context("Studio engine directory")?;
    let output = game.join("StudioOutput");
    ensure!(
        work.parent() == Some(output.as_path())
            && work
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with("Play-")),
        "Studio requires a private play folder beside the engine"
    );
    let config = vera20k_core::util::config::GameConfig::load_from(work, exe)?;
    ensure!(
        work.join("config.toml").is_file()
            && config
                .paths
                .settings_dir()
                .canonicalize()
                .is_ok_and(|path| path == work),
        "试玩需要隔离配置，请将工坊和引擎放到原版素材目录以外，并在 config.toml 设置 ra2_dir"
    );
    let ini = std::fs::read_to_string(work.join("spawn.ini"))?.replace("\r\n", "\n");
    ensure!(
        (ini == offline(true)
            || ini == offline(false)
            || ini
                .lines()
                .find_map(|s| s.strip_prefix("Seed="))
                .and_then(|s| s.parse::<u32>().ok())
                .is_some_and(|seed| (1..=i32::MAX as u32).contains(&seed)
                    && (ini == offline_seed(true, seed) || ini == offline_seed(false, seed))))
            && work.join("spawnmap.ini").is_file(),
        "Studio accepts only an offline preview"
    );
    Ok(())
}
