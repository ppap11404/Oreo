use super::*;

/// An empty folder of the test's own, and a way to put files in it.
fn folder(label: &str) -> (PathBuf, impl Fn(&str, &[u8])) {
    let root = std::env::temp_dir().join(format!("vera-mod-files-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let at = root.clone();
    let write = move |path: &str, bytes: &[u8]| {
        let path = at.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    (root, write)
}

fn checked(dir: &Path) -> Checked {
    check(dir, &AtomicBool::new(false)).unwrap()
}

#[test]
fn gameplay_sdk_agrees_on_rules_but_permits_local_huds() {
    let (root, write) = folder("sdk-agreement");
    for dir in ["Host", "Peer"] {
        write(
            &format!("{dir}/Plugins/Lab/plugin.toml"),
            br#"
[plugin]
id="lab"
version="1.0.0"
api="1.0"
[runtime]
simulation="ui.lua"
presentation="local/view.lua"
data="logic.json"
layout="local/layout.json"
"#,
        );
        write(&format!("{dir}/Plugins/Lab/ui.lua"), b"return {}");
        write(
            &format!("{dir}/Plugins/Lab/local/view.lua"),
            format!("-- {dir}").as_bytes(),
        );
        write(&format!("{dir}/Plugins/Lab/local/layout.json"), b"[]");
        write(&format!("{dir}/Plugins/Lab/logic.json"), b"{}");
    }
    write("Peer/Plugins/Lab/studio.json", b"{}");
    write(
        "Peer/Plugins/Lab/local/layout.json",
        br#"[{"kind":"label","id":"v","w":4,"h":8}]"#,
    );
    let digest = |dir: &str| read_for_match(&root.join(dir)).unwrap().found.digest();
    assert_eq!(digest("Host"), digest("Peer"));
    assert_ne!(
        checked(&root.join("Host")).found.len(),
        checked(&root.join("Peer")).found.len()
    );
    write("Peer/Plugins/Lab/ui.lua", b"return 1");
    assert_ne!(digest("Host"), digest("Peer"));
    write("Peer/Plugins/Lab/ui.lua", b"return {}");
    write("Peer/Plugins/Lab/logic.json", br#"{"x":2}"#);
    assert_ne!(digest("Host"), digest("Peer"));
    write("Peer/Plugins/Lab/logic.json", b"{}");
    write("Peer/Elsewhere/studio.json", b"{}");
    assert_ne!(digest("Host"), digest("Peer"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn compiled_match_identity_ignores_only_the_root_hud_stream() {
    use crate::sim::gameplay_sdk::{Project, compiled};
    let (root, write) = folder("compiled-match");
    write(
        "Source/Plugins/One/plugin.toml",
        br#"
[plugin]
id="lab"
version="1.0.0"
api="1.0"
[runtime]
simulation="rules.lua"
presentation="hud.lua"
"#,
    );
    write("Source/Plugins/One/rules.lua", b"function on_start() end");
    write("Source/Plugins/One/hud.lua", b"return {}");
    let compile =
        || compiled::compile(&Project::read(&root.join("Source")).unwrap(), None).unwrap();
    let install = || {
        let r = compile();
        write("Mod/Gameplay.ogc", &r.game);
        write("Mod/Interface.ogc", &r.hud);
        r
    };
    let identity = || read_for_match(&root.join("Mod")).unwrap().found.digest();
    let initial = install();
    let base = identity();
    write("Source/Plugins/One/hud.lua", b"-- local change\nreturn {}");
    let local = install();
    assert_ne!(initial.hud, local.hud);
    assert_eq!(initial.game, local.game);
    assert_eq!(identity(), base);
    write("Mod/Illustration.png", b"local");
    assert_eq!(identity(), base);
    write(
        "Source/Plugins/One/rules.lua",
        b"function on_start() local v=1 end",
    );
    let changed = install();
    assert_ne!(initial.game, changed.game);
    assert_eq!(local.hud, changed.hud);
    let rules = identity();
    assert_ne!(rules, base);
    write("Mod/Maps/Interface.ogc", b"mod content");
    assert_ne!(identity(), rules);
    write("Mod/rules.lua", b"return {}");
    assert!(read_for_match(&root.join("Mod")).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn host_inis_replace_only_the_mod_files_the_room_supplies() {
    let (root, write) = folder("room-rules");
    let shared = ["RULESMD.INI".to_string()].into_iter().collect();
    write("One/rulesmd.ini", b"host rules");
    write("Two/RULESMD.INI", b"guest rules");
    let remaining = |dir: &str| checked(&root.join(dir)).found.outside_room_inis(&shared);
    assert_eq!(remaining("One"), None);
    write("One/tank.vxl", b"host model");
    assert_ne!(remaining("One"), remaining("Two"));
    write("Two/tank.vxl", b"host model");
    assert_eq!(remaining("One"), remaining("Two"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_mods_files_digest_follows_what_the_files_hold_not_their_spelling_or_the_mods_name() {
    let (root, write) = folder("digest");
    write("One/rulesmd.ini", b"[General]\n");
    write("One/Maps/frozen.yrm", b"map");
    write("One/mod.ini", b"[Mod]\nName=One\n");
    // Another name, other spellings, another account of itself, a file
    // a system left, a sidebar layout and a file list: the same mod to a
    // match.
    write("Two/RULESMD.INI", b"[General]\n");
    write("Two/maps/Frozen.YRM", b"map");
    write("Two/mod.ini", b"[Mod]\nName=Two\nAbout=A copy.\n");
    write("Two/.DS_Store", b"x");
    write("Two/veraui.ini", b"[Layouts]\n");
    write("Two/Mod-Files.txt", b"anything");
    // And the mod's text for every language, or for one.
    write(
        "Two/strings.ini",
        b"[Strings]
GUI:Ok=Fine
",
    );
    write(
        "Two/Strings.th.ini",
        b"[Strings]
GUI:Ok=OK
",
    );
    let digest = |folder: &str| checked(&root.join(folder)).found.digest();
    assert_eq!(digest("One"), digest("Two"));

    // A name outside ASCII counts by its place and what it holds: a Mac
    // can keep the same name in other bytes. A link to nothing is no file.
    write("One/Maps/caf\u{e9}.yrm", b"second map");
    write("Two/maps/cafe\u{301}.yrm", b"second map");
    #[cfg(unix)]
    std::os::unix::fs::symlink("nowhere", root.join("Two").join("gone.shp")).unwrap();
    assert_eq!(digest("One"), digest("Two"));

    // What a file below the folder holds counts, and so does one more file.
    write("Two/maps/Frozen.YRM", b"mop");
    assert_ne!(digest("One"), digest("Two"));
    write("Two/maps/Frozen.YRM", b"map");
    write("Two/tank.vxl", b"");
    assert_ne!(digest("One"), digest("Two"));
    std::fs::remove_dir_all(root).unwrap();
}

/// Players of one mod need not share what only shows, plays or tells:
/// a text table, a font, a movie, a picture only a screen draws, the
/// pointer and a document, wherever in the folder. The mod's list still
/// names them, and a sound, a palette or another shape still counts.
#[test]
fn a_mods_digest_leaves_out_what_only_shows_plays_or_tells() {
    let (root, write) = folder("shown");
    for folder in ["One", "Two"] {
        write(&format!("{folder}/rulesmd.ini"), b"[General]\n");
        write(&format!("{folder}/ra2md.csf"), folder.as_bytes());
    }
    for path in [
        "game.fnt",
        "intro.bik",
        "intro.webm",
        "Movies/ending.VQA",
        "glsl.pcx",
        "Resources/logo.png",
        "Resources/logo.webp",
        "Mouse.sha",
        "Readme.TXT",
        "debug.log",
    ] {
        write(&format!("Two/{path}"), b"shown");
    }
    let found = |folder: &str| checked(&root.join(folder)).found;
    assert_eq!(found("One").digest(), found("Two").digest());
    assert_eq!(found("One").code(), found("Two").code());
    assert_eq!((found("One").len(), found("Two").len()), (2, 12));

    for path in ["Two/theme.wav", "Two/unittem.pal", "Two/tank.sha"] {
        write(path, b"read");
        assert_ne!(found("One").digest(), found("Two").digest(), "{path}");
        std::fs::remove_file(root.join(path)).unwrap();
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// An HD art pack in a mod's folder is neither compared nor listed:
/// players with and without it play together, and its pictures are not
/// read before a match.
#[test]
fn an_hd_art_pack_is_neither_compared_nor_listed() {
    let (root, write) = folder("hd-art");
    write(
        "One/rulesmd.ini",
        b"[General]
",
    );
    write(
        "Two/rulesmd.ini",
        b"[General]
",
    );
    write("Two/hd_art/pack/0123456789abcdef.png", b"picture");
    write("Two/HD_ART/pack/terrain/fedcba9876543210.png", b"picture");
    let found = |folder: &str| checked(&root.join(folder)).found;
    assert_eq!(found("One").digest(), found("Two").digest());
    assert_eq!((found("One").len(), found("Two").len()), (1, 1));
    // A folder of that name below the mod's own still counts.
    write("Two/Art/hd_art/tank.vxl", b"model");
    assert_ne!(found("One").digest(), found("Two").digest());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_mods_list_names_the_changed_the_missing_and_the_extra_file() {
    let (root, write) = folder("list");
    write("rulesmd.ini", b"[General]\n");
    write("Maps/frozen.yrm", b"map");
    write("Art/tank.vxl", b"voxel");
    write("mod.ini", b"[Mod]\nName=One\n");
    let made = checked(&root);
    assert_eq!(made.against, Against::NoList);
    assert_eq!(made.found.len(), 3);
    let list = made.found.write(&root).unwrap();
    assert_eq!(list, root.join(LIST_NAME));

    // The copy its maker listed, a file respelled and the mod's account
    // of itself rewritten: nothing differs, and the code is the same.
    std::fs::rename(root.join("rulesmd.ini"), root.join("RulesMD.ini")).unwrap();
    write("mod.ini", b"[Mod]\nName=Other\n");
    let same = checked(&root);
    assert_eq!(same.against, Against::Same);
    assert_eq!(same.found.code(), made.found.code());
    assert_eq!(same.found.code().len(), 9);

    write("Maps/frozen.yrm", b"mop");
    std::fs::remove_file(root.join("Art").join("tank.vxl")).unwrap();
    write("notes.txt", b"mine");
    assert_eq!(
        checked(&root).against,
        Against::Differs(Differences {
            changed: vec!["Maps/frozen.yrm".into()],
            missing: vec!["Art/tank.vxl".into()],
            extra: vec!["notes.txt".into()],
        })
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_file_that_is_no_list_is_refused_and_read_as_none() {
    let (root, write) = folder("bad");
    write("rulesmd.ini", b"[General]\n");
    let digest = "0".repeat(64);
    for bad in [
        String::new(),
        "rulesmd.ini".into(),
        "VERA20K mod files 2\n".into(),
        format!("{HEADER}\n{digest} 10 ../rulesmd.ini\n"),
        format!("{HEADER}\n{digest} 10 /etc/passwd\n"),
        format!("{HEADER}\n{digest} 10 C:\\rulesmd.ini\n"),
        format!("{HEADER}\n{digest} -1 rulesmd.ini\n"),
        format!("{HEADER}\n{} 10 rulesmd.ini\n", "g".repeat(64)),
        format!("{HEADER}\n{}\n", "\u{e9}".repeat(40)),
    ] {
        write(LIST_NAME, bad.as_bytes());
        assert_eq!(checked(&root).against, Against::BadList, "{bad:?}");
    }
    write(LIST_NAME, &[0xff, 0xfe, 0x00]);
    assert_eq!(checked(&root).against, Against::BadList);
    // A list that is a link is never written through.
    #[cfg(unix)]
    {
        let (outside, list) = (root.join("Art").join("kept.txt"), root.join(LIST_NAME));
        write("Art/kept.txt", b"kept");
        std::fs::remove_file(&list).unwrap();
        std::os::unix::fs::symlink(&outside, &list).unwrap();
        assert!(checked(&root).found.write(&root).is_err());
        assert_eq!(std::fs::read(&outside).unwrap(), b"kept");
        std::fs::remove_file(&list).unwrap();
        std::fs::remove_file(&outside).unwrap();
    }
    // Notepad's form of a good list reads: a mark first, CR LF ends.
    let good = FileList::scan(&root, &AtomicBool::new(false)).unwrap();
    let text = good.text().unwrap().replace('\n', "\r\n");
    write(LIST_NAME, format!("\u{feff}{text}").as_bytes());
    assert_eq!(checked(&root).against, Against::Same);
    std::fs::remove_dir_all(root).unwrap();
}
