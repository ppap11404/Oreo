//! Offline project diagnostics. No window, map, installed mod registration,
//! network access or running match is needed for structural checks.
use super::*;
use std::collections::BTreeSet;
fn asset(root: &Path, name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 128
        || name.contains("..")
        || name.ends_with('.')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
    {
        return Err(format!("invalid loose asset name {name:?}"));
    }
    let meta = plain(&root.join(name))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(format!("{name} is not a non-empty file"));
    }
    Ok(())
}

fn check_ini(root: &Path, name: &str) -> Result<usize, String> {
    let path = root.join(name);
    let m = plain(&path)?;
    if !m.is_file() || m.len() > 8 * 1024 * 1024 {
        return Err(format!("{name}: not a regular INI file, or too large"));
    }
    let text = fs::read(&path).map_err(|e| e.to_string())?;
    if text.contains(&0) {
        return Err(format!("{name}: use UTF-8 or game ANSI, not binary/UTF-16"));
    }
    let text = String::from_utf8_lossy(&text);
    let mut sections = 0;
    let mut is_mod = false;
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let trimmed = line.split(';').next().unwrap().trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            let section = trimmed
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("{name}:{} malformed section", i + 1))?;
            is_mod |= section.eq_ignore_ascii_case("Mod");
            sections += 1;
        } else if sections == 0
            || !trimmed
                .split_once('=')
                .is_some_and(|(key, _)| !key.trim().is_empty())
        {
            return Err(format!(
                "{name}:{} expected key=value after [section]",
                i + 1
            ));
        }
    }
    if name == "mod.ini" && !is_mod {
        return Err("mod.ini must include [Mod]".into());
    }
    Ok(sections)
}

pub fn validate_directory(root: &Path) -> Result<String, String> {
    let project = Project::read(root)?;
    if project.plugins.is_empty() {
        return Err("no enabled Plugins/*/plugin.toml".into());
    }
    let mut report = format!(
        "OREO Gameplay SDK {API}  /  {} plugins\n",
        project.plugins.len()
    );
    for name in ["mod.ini", "rulesmd.ini", "artmd.ini", "aimd.ini"] {
        if name == "mod.ini" || root.join(name).is_file() {
            writeln!(
                &mut report,
                "  {name}   {} sections",
                check_ini(root, name)?
            )
            .unwrap();
        }
    }
    let legacy = if root.join("rules.lua").exists() {
        Some(read_text(root, "rules.lua", MAX_PROJECT)?)
    } else {
        None
    };
    let bytes = project
        .bundle(legacy.as_deref().map(str::as_bytes))?
        .unwrap();
    let mut keys = BTreeSet::new();
    let mut count = 0;
    for (i, p) in project.plugins.iter().enumerate() {
        let hud =
            presentation::Hud::load(p, (i + 1) as u8).map_err(|e| format!("{}: {e}", p.id))?;
        count += hud.widgets.len();
        for w in &hud.widgets {
            if !w.hotkey.is_empty() && !keys.insert(w.hotkey.to_ascii_uppercase()) {
                return Err(format!(
                    "{}.{}: duplicate shortcut {}",
                    p.id, w.id, w.hotkey
                ));
            }
            if !w.image.is_empty() {
                asset(root, &w.image).map_err(|e| format!("{} {}: {e}", p.id, w.id))?;
            }
        }
        if let Some(files) = p.data.get("files") {
            let list = files
                .as_array()
                .filter(|v| v.len() <= 256)
                .ok_or("files must list up to 256 loose assets")?;
            for item in list {
                asset(root, item.as_str().ok_or("expected a filename")?)?;
            }
        }
        writeln!(
            &mut report,
            "  {:02}  {} @ {}   {} widgets",
            i + 1,
            p.id,
            p.version,
            hud.widgets.len()
        )
        .unwrap();
    }
    if count > 512 {
        return Err("project exceeds 512 controls".into());
    }
    writeln!(
        &mut report,
        "OK   {} rules bytes   {} widgets",
        bytes.len(),
        count
    )
    .unwrap();
    Ok(report)
}
