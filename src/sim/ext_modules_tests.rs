//! The module phase on a retail map: effects through the owners,
//! determinism, a runaway module, and host-call cost.

use super::{ACTION_ADD_MONEY, ModuleSource, house_ref};
use crate::headless_scenario::HeadlessScenario;
use crate::sim::ext_modules::module_var_holder;
use crate::sim::world::encode_megamission_record;
use crate::sim::world::encode_module_message_record;
use crate::sim::world::encode_scatter_record;
use crate::sim::world::encode_stop_record;
use crate::sim::world::terrain_cell_level;

#[cfg(not(target_arch = "wasm32"))]
#[path = "ext_modules_tests/engine_kit.rs"]
mod engine_kit;

const MAP: &str = "XMP03T4.MAP";
const SEED: u32 = 0x1269;

pub(super) fn scenario() -> Option<HeadlessScenario> {
    let (retail, _) = crate::rules::retail_ini_fixture::retail_assets()?;
    Some(crate::headless_scenario::load(&retail, MAP, SEED).expect("retail scenario loads"))
}

/// The Battle on [`MAP`] against one computer house.
pub(super) fn session_with_computer() -> crate::skirmish_launch::SkirmishLaunchSession {
    session_against_computer(MAP)
}

/// The Battle on `map` against one computer house.
fn session_against_computer(map: &str) -> crate::skirmish_launch::SkirmishLaunchSession {
    crate::headless_scenario::battle_session(
        map,
        &[(
            crate::skirmish_launch::LaunchCountry::Russia,
            crate::skirmish_launch::AiDifficulty::Easy,
        )],
    )
}

/// [`scenario`] against one computer house.
pub(super) fn scenario_with_computer() -> Option<HeadlessScenario> {
    let (retail, _) = crate::rules::retail_ini_fixture::retail_assets()?;
    Some(
        crate::headless_scenario::load_session(&retail, MAP, SEED, session_with_computer())
            .expect("retail scenario loads"),
    )
}

fn neutral_index(scene: &HeadlessScenario) -> usize {
    let sim = scene.sim();
    let neutral = sim
        .interner
        .get("Neutral")
        .expect("the map has a Neutral house");
    sim.houses
        .order()
        .iter()
        .position(|&h| h == neutral)
        .expect("Neutral is in the house order")
}

fn credits(scene: &HeadlessScenario, index: usize) -> i32 {
    let sim = scene.sim();
    let id = sim.houses.order()[index];
    sim.houses.get(&id).expect("house").economy().credits()
}

/// Pays the house 100 credits every 15th frame, sets local variable 5 on
/// frame 30 and draws from its own stream each frame.
fn paying_module(house: i64) -> Vec<u8> {
    wat::parse_str(format!(
        r#"(module
  (import "vera:sim@1.0" "frame" (func $frame (result i32)))
  (import "vera:sim@1.0" "log" (func $log (param i32 i32)))
  (import "vera:sim@1.0" "random" (func $random (param i32 i32 i32) (result i32)))
  (import "vera:sim@1.0" "var_set" (func $var_set (param i64 i32 i64) (result i32)))
  (import "vera:sim@1.0" "action" (func $action (param i32 i64 i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 0) "start")
  (data (i32.const 8) "paid")
  (func (export "on_scenario_start") (call $log (i32.const 0) (i32.const 5)))
  (func (export "on_frame") (local $f i32)
    (local.set $f (call $frame))
    (drop (call $random (i32.const 0) (i32.const 1000) (i32.const 520)))
    (i32.store (i32.const 512) (i32.add (i32.load (i32.const 512)) (i32.load (i32.const 520))))
    (if (i32.eqz (i32.rem_u (local.get $f) (i32.const 15)))
      (then
        (i64.store (i32.const 144) (i64.const 100))
        (drop (call $action (i32.const {ACTION_ADD_MONEY}) (i64.const {house}) (i32.const 128) (i32.const 72) (i32.const 256)))
        (call $log (i32.const 8) (i32.const 4))))
    (if (i32.eq (local.get $f) (i32.const 30))
      (then (drop (call $var_set (i64.const 0) (i32.const 5) (i64.const 1)))))))"#
    ))
    .expect("test module parses")
}

#[test]
fn a_module_pays_a_house_and_sets_a_variable_identically_on_every_run() {
    let Some(mut plain) = scenario() else { return };
    let house = neutral_index(&plain);
    let module = paying_module(house_ref(house));
    let mut runs = [
        scenario().expect("second load"),
        scenario().expect("third load"),
    ];
    for run in &mut runs {
        run.runtime
            .simulation
            .install_ext_module(&run.runtime.resources.rules, ModuleSource::Map, &module)
            .expect("module installs");
    }
    let mut paid = 0;
    for _ in 0..90 {
        let paying_frame = plain.sim().session.binary_frame() % 15 == 0;
        plain.tick();
        for run in &mut runs {
            run.tick();
        }
        // Neutral spends nothing, so each payment shows as an exact difference.
        if paying_frame {
            paid += 100;
        }
        assert_eq!(credits(&runs[0], house) - credits(&plain, house), paid);
        assert_eq!(runs[0].sim().state_hash(), runs[1].sim().state_hash());
    }
    assert!(paid >= 500);
    assert!(runs[0].sim().trigger_runtime.local_variable_is_set(5));
    assert!(!plain.sim().trigger_runtime.local_variable_is_set(5));
    let log = runs[0].runtime.simulation.ext_modules_mut().take_log();
    assert_eq!(log.first().map(String::as_str), Some("start"));
    assert_eq!(
        log.iter().filter(|l| *l == "paid").count() as i32,
        paid / 100
    );
    // The module's own stream leaves the native streams alone: everything
    // but the money, the variable and the module's state matches.
    assert_eq!(
        plain.sim().scenario_rng.state(),
        runs[0].sim().scenario_rng.state()
    );
}

/// Runs a `rules.wasm` built by a real toolchain when
/// `VERA20K_TEST_RULES_WASM` names one (`wasm-sdk/examples/rust/minimal-rules`).
#[test]
fn a_rust_built_module_runs() {
    let Some(path) = std::env::var_os("VERA20K_TEST_RULES_WASM") else {
        return;
    };
    let Some(mut scene) = scenario() else { return };
    let bytes = std::fs::read(&path).expect("module file reads");
    scene
        .runtime
        .simulation
        .install_ext_module(&scene.runtime.resources.rules, ModuleSource::Mod, &bytes)
        .expect("module installs");
    for _ in 0..60 {
        scene.tick();
    }
    let status = scene.sim().ext_modules().status();
    assert_eq!(status[0].1, None, "the module is still running");
    assert!(scene.sim().trigger_runtime.local_variable_is_set(5));
    let log = scene.runtime.simulation.ext_modules_mut().take_log();
    assert!(
        log.iter().any(|l| l == "minimal-rules: paid 100"),
        "{log:?}"
    );
}

/// Actual AssemblyScript modules from the SDK's example build, played on both
/// sides of a player-world restore. The short regression compares all saved
/// module data, including memory, globals, RNG, triggers and pending orders.
#[test]
fn typescript_modules_restore_their_complete_state() {
    check_typescript_module_restore(30, false);
}

/// RFC 0001 open question 2 additionally requires whole-game equality across
/// 9,000 frames, no traps and bounded module memory. Keep that stronger
/// criterion independently runnable while compiler selection remains open.
#[test]
#[ignore = "slow; RFC 0001 whole-game compiler acceptance experiment"]
fn typescript_modules_resume_from_a_save_exactly() {
    check_typescript_module_restore(4500, true);
}

fn check_typescript_module_restore(half: u32, whole_game: bool) {
    let Some(paths) = std::env::var_os("VERA20K_TEST_TS_WASM") else {
        return;
    };
    let save = |scene: &HeadlessScenario| {
        crate::sim::snapshot::GameSnapshot::save_validated(
            scene.sim(),
            0,
            scene.runtime.resources.rules.simulation_config_hash(),
            "ext modules",
            0,
        )
    };
    let module_state = |scene: &HeadlessScenario| {
        crate::util::save_codec::serialize(scene.sim().ext_modules()).expect("module state saves")
    };
    for path in std::env::split_paths(&paths) {
        let Some(mut live) = scenario_with_computer() else {
            return;
        };
        let bytes = std::fs::read(&path).expect("module file reads");
        live.runtime
            .simulation
            .install_ext_module(&live.runtime.resources.rules, ModuleSource::Mod, &bytes)
            .expect("module installs");
        for _ in 0..half {
            live.tick();
        }
        let halfway = live.sim().ext_modules().memory_bytes()[0];
        let mut resumed = scenario_with_computer().expect("second load");
        let snapshot = crate::sim::snapshot::GameSnapshot::load(&save(&live)).expect("save loads");
        let (restored, _) = snapshot
            .restore_player_world(
                crate::sim::world::SnapshotProcessState::Live(live.sim()),
                &resumed.runtime.resources.rules,
                resumed.sim().resolved_terrain().expect("terrain").clone(),
                *resumed.sim().terrain_speed_config(),
                crate::sim::snapshot::PlayerSaveCells::FixtureBaseline,
            )
            .expect("player world restores");
        resumed.runtime.simulation = restored;
        assert!(
            module_state(&resumed) == module_state(&live),
            "{} at restore",
            path.display()
        );
        for frame in 1..=half {
            live.tick();
            resumed.tick();
            if frame % 500 == 0 || frame == half {
                assert!(
                    module_state(&resumed) == module_state(&live),
                    "{} after {frame} frames",
                    path.display()
                );
            }
        }
        let status = live.sim().ext_modules().status();
        assert_eq!(status[0].1, None, "{} stopped", path.display());
        assert_eq!(resumed.sim().ext_modules().status(), status);
        if whole_game {
            let end = live.sim().ext_modules().memory_bytes()[0];
            assert_eq!(
                end,
                halfway,
                "{}: memory grew after frame {half}",
                path.display()
            );
            assert_eq!(
                resumed.sim().state_hash(),
                live.sim().state_hash(),
                "{}: final game hash",
                path.display()
            );
            assert!(
                save(&resumed) == save(&live),
                "{}: the saves differ at frame {}",
                path.display(),
                2 * half
            );
        }
    }
}

/// Smoke-runs the playtest mods (`wasm-sdk/examples/rust/veteran-fury`,
/// `siege-doctrine`, `meteor-storm`, `trigger-lab`) when
/// `VERA20K_TEST_PLAYTEST_WASM` lists their modules, `:`-separated: each
/// plays 2000 frames of a Battle against one computer house and must still
/// be running. Prints each module's log (`--nocapture`).
#[test]
fn playtest_modules_keep_running() {
    let Some(paths) = std::env::var_os("VERA20K_TEST_PLAYTEST_WASM") else {
        return;
    };
    for path in std::env::split_paths(&paths) {
        let Some(mut scene) = scenario_with_computer() else {
            return;
        };
        let bytes = std::fs::read(&path).expect("module file reads");
        scene
            .runtime
            .simulation
            .install_ext_module(&scene.runtime.resources.rules, ModuleSource::Mod, &bytes)
            .expect("module installs");
        for _ in 0..2000 {
            scene.tick();
        }
        let status = scene.sim().ext_modules().status();
        let log = scene.runtime.simulation.ext_modules_mut().take_log();
        eprintln!("== {}", path.display());
        for line in &log {
            eprintln!("   {line}");
        }
        assert_eq!(status[0].1, None, "{} stopped; log {log:?}", path.display());
        assert!(
            !log.iter().any(|l| l.contains("refused")),
            "{}: {log:?}",
            path.display()
        );
    }
}

/// The INI demo mods (`wasm-sdk/examples/rust/ini-*`) when `VERA20K_TEST_INI_DEMOS`
/// lists them, `;`-separated, each `module.wasm|rulesmd.ini|MARK1,MARK2`
/// with an optional `|FRAMES` (3000 by default):
/// the module installs (its `vera_init` registers its INI names), the mod's
/// INI becomes the merged rules text and its `Wasm.Tags` triggers are built,
/// then that many frames of a Battle against one computer house run. The module
/// must still be running, nothing may be refused, and its log must hold a
/// line `DEMO-OK <MARK>` for every listed mark. Prints each log
/// (`--nocapture`).
#[test]
fn ini_demo_mods_reach_their_marks() {
    let Some(demos) = std::env::var("VERA20K_TEST_INI_DEMOS").ok() else {
        return;
    };
    for demo in demos.split(';').filter(|d| !d.trim().is_empty()) {
        let mut parts = demo.split('|');
        let (Some(wasm), Some(ini), marks) = (parts.next(), parts.next(), parts.next()) else {
            panic!("{demo}: expected module.wasm|rulesmd.ini|MARKS[|FRAMES]");
        };
        let frames: u32 = parts
            .next()
            .map_or(3000, |f| f.trim().parse().expect("FRAMES is a number"));
        let Some(mut scene) = scenario_with_computer() else {
            return;
        };
        let bytes = std::fs::read(wasm.trim()).expect("module file reads");
        let text = std::fs::read_to_string(ini.trim()).expect("rulesmd.ini reads");
        let mod_ini = crate::rules::ini_parser::IniFile::from_str(&text);
        let rules = &scene.runtime.resources.rules;
        let sim = &mut scene.runtime.simulation;
        sim.install_ext_module(rules, ModuleSource::Mod, &bytes)
            .expect("module installs");
        sim.ext_modules.rules_ini = Some(mod_ini.clone());
        let triggers = super::ini_triggers::IniTriggers::read(&mod_ini)
            .unwrap_or_else(|e| panic!("{ini}: {e}"));
        sim.install_ini_triggers(rules, &triggers)
            .unwrap_or_else(|e| panic!("{ini}: {e}"));
        // The engine keeps only the latest log lines; collect them as they come.
        let mut log = Vec::new();
        for _ in 0..frames {
            scene.tick();
            log.extend(scene.runtime.simulation.ext_modules_mut().take_log());
        }
        let status = scene.sim().ext_modules().status();
        eprintln!("== {wasm}");
        for line in &log {
            eprintln!("   {line}");
        }
        assert_eq!(status[0].1, None, "{wasm} stopped; log {log:?}");
        assert!(
            !log.iter().any(|l| l.contains("refused")),
            "{wasm}: {log:?}"
        );
        for mark in marks
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            let line = format!("DEMO-OK {mark}");
            assert!(
                log.iter().any(|l| l.contains(&line)),
                "{wasm}: no `{line}` in {log:?}"
            );
        }
    }
}

/// The Control Bench (YuriPlanet/wasm-sdk `examples/rust/control-bench`, or
/// its TypeScript port) played as a mod when `VERA20K_TEST_CONTROL_BENCH`
/// names its built module (`VERA20K_TEST_CONTROL_BENCH_FRAMES` frames, 6000
/// by default). The bench's `mod.ini`, `rulesmd.ini` and `map.ini` come from
/// the nearest folder above the module that holds a `mod.ini`: the bench's
/// own, when the module is built there. The bench injects its test-only
/// Wasm bytes before rules processing and keeps its INI and map in the
/// fixture folder. Desktop mod discovery never loads a loose Wasm file.
/// A Battle on the bench's map against one computer house runs that many
/// frames. The module must still be running, reach `DEMO-OK bench.all` and
/// log no refusals or `BENCH-FAIL` lines. A failure names the marks
/// of the bench's latest `BENCH-MISSING` lines that no `DEMO-OK` line
/// reached later. Prints the log
/// (`--nocapture`).
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
#[test]
fn control_bench_reaches_every_mark() {
    const BENCH_MAP: &str = "ControlBench.map";
    let Some(wasm) = std::env::var_os("VERA20K_TEST_CONTROL_BENCH") else {
        return;
    };
    let Some((retail, assets)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let frames: u32 = std::env::var("VERA20K_TEST_CONTROL_BENCH_FRAMES").map_or(6000, |f| {
        f.trim()
            .parse()
            .expect("VERA20K_TEST_CONTROL_BENCH_FRAMES is a number")
    });
    let wasm = std::path::PathBuf::from(wasm);
    let bench = wasm
        .ancestors()
        .skip(1)
        .find(|dir| dir.join("mod.ini").is_file())
        .unwrap_or_else(|| {
            panic!(
                "no folder above {} holds the bench's mod.ini: build the bench in its folder",
                wasm.display()
            )
        });
    let read = |name: &str| {
        std::fs::read_to_string(bench.join(name))
            .unwrap_or_else(|e| panic!("{}: {e}", bench.join(name).display()))
    };
    let retail_file = |name: &str| {
        assets
            .resolve_ref(name)
            .unwrap_or_else(|| panic!("the installation has no {name}"))
            .bytes
            .to_vec()
    };
    let folder = tempfile::tempdir().expect("create the bench mod folder");
    let module = std::fs::read(&wasm).expect("read control bench fixture");
    let files = [
        ("mod.ini", read("mod.ini").into_bytes()),
        (
            "rulesmd.ini",
            merge_ini_text(&retail_file("rulesmd.ini"), &read("rulesmd.ini")),
        ),
        (
            BENCH_MAP,
            merge_ini_text(&retail_file(MAP), &read("map.ini")),
        ),
    ];
    for (name, bytes) in files {
        std::fs::write(folder.path().join(name), bytes).expect("the mod's file is written");
    }
    let mut scene = crate::headless_scenario::load_mod_fixture(
        &retail,
        BENCH_MAP,
        SEED,
        session_against_computer(BENCH_MAP),
        folder.path(),
        Some(&module),
    )
    .expect("the bench loads as a mod");
    // The rules stage's lines, then each frame's: the engine keeps only the
    // latest lines, so collect them as they come.
    let mut log = scene.runtime.simulation.ext_modules_mut().take_log();
    for _ in 0..frames {
        scene.tick();
        log.extend(scene.runtime.simulation.ext_modules_mut().take_log());
    }
    eprintln!("== Control Bench, {frames} frames");
    for line in &log {
        eprintln!("   {line}");
    }
    let status = scene.sim().ext_modules().status();
    assert!(
        matches!(status.as_slice(), [(ModuleSource::Mod, None)]),
        "the bench is not running: {status:?}"
    );
    let failures: Vec<_> = log
        .iter()
        .filter(|line| line.starts_with("BENCH-FAIL ") || line.contains("refused"))
        .collect();
    let complete = log.iter().any(|line| line == "DEMO-OK bench.all");
    if !complete || !failures.is_empty() {
        // The latest report's list (the lines after the last `BENCH frame`
        // line that has any), less the marks that came after it.
        let mut missing: Vec<&str> = Vec::new();
        let mut report_seen = false;
        for line in &log {
            if line.starts_with("BENCH frame") {
                report_seen = true;
            } else if let Some(name) = line.strip_prefix("BENCH-MISSING ") {
                if report_seen {
                    missing.clear();
                    report_seen = false;
                }
                missing.push(name);
            }
        }
        let reached: std::collections::HashSet<&str> = log
            .iter()
            .filter_map(|l| l.strip_prefix("DEMO-OK "))
            .collect();
        missing.retain(|name| !reached.contains(name));
        panic!(
            "after {frames} frames: bench.all={complete}, missing={missing:?}, failures={failures:?}"
        );
    }
}

/// `fragment` merged into the INI text `full` as a modder adds a mod's
/// sections to a full copy of a file: the entries of each fragment section
/// go right after the first header of that section in `full` (a section's
/// first copy of a key wins), a section `full` lacks is appended. Comments
/// and blank lines of the fragment are dropped. Works on bytes: retail INI
/// text is not UTF-8.
fn merge_ini_text(full: &[u8], fragment: &str) -> Vec<u8> {
    let header = |line: &[u8]| -> Option<Vec<u8>> {
        let line = line.trim_ascii_start();
        let rest = line.strip_prefix(b"[")?;
        let end = rest.iter().position(|&b| b == b']')?;
        Some(rest[..end].to_vec())
    };
    let mut sections: Vec<(Vec<u8>, Vec<&str>, bool)> = Vec::new();
    for line in fragment.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(name) = header(line.as_bytes()) {
            sections.push((name, Vec::new(), false));
        } else if let Some(section) = sections.last_mut() {
            section.1.push(line);
        }
    }
    let mut out = Vec::with_capacity(full.len() + fragment.len());
    for line in full.split_inclusive(|&b| b == b'\n') {
        out.extend_from_slice(line);
        if !line.ends_with(b"\n") {
            out.push(b'\n');
        }
        let Some(name) = header(line) else { continue };
        if let Some(section) = sections.iter_mut().find(|s| !s.2 && s.0 == name) {
            for entry in &section.1 {
                out.extend_from_slice(entry.as_bytes());
                out.push(b'\n');
            }
            section.2 = true;
        }
    }
    for (name, entries, merged) in &sections {
        if *merged {
            continue;
        }
        out.push(b'[');
        out.extend_from_slice(name);
        out.extend_from_slice(b"]\n");
        for entry in entries {
            out.extend_from_slice(entry.as_bytes());
            out.push(b'\n');
        }
    }
    out
}

/// The player's units in Muster Field's camp, by cell: (id, cell, type).
type CampUnits = Vec<(u64, (u16, u16), String)>;

/// Loads Muster Field from `VERA20K_TEST_MUSTER_WASM` against one computer
/// house; the scene, the player's house index and the camp's units.
fn muster_field() -> Option<(HeadlessScenario, usize, crate::sim::intern::InternedId)> {
    let path = std::env::var_os("VERA20K_TEST_MUSTER_WASM")?;
    let mut scene = scenario_with_computer()?;
    let bytes = std::fs::read(path).expect("module file reads");
    scene
        .runtime
        .simulation
        .install_ext_module(&scene.runtime.resources.rules, ModuleSource::Mod, &bytes)
        .expect("module installs");
    for _ in 0..5 {
        scene.tick();
    }
    let sim = scene.sim();
    let (player, house) = sim
        .houses
        .order()
        .iter()
        .copied()
        .enumerate()
        .find(|(_, id)| sim.houses[id].is_human())
        .expect("the battle has a player");
    // The opening lines; a test reads what its orders bring.
    scene.runtime.simulation.ext_modules_mut().take_log();
    Some((scene, player, house))
}

fn camp_units(scene: &HeadlessScenario, house: crate::sim::intern::InternedId) -> CampUnits {
    let sim = scene.sim();
    let mut units: CampUnits = sim
        .entities()
        .iter_sorted()
        .filter(|(_, e)| {
            e.owner() == house && e.lifecycle.object_alive() && !e.lifecycle.in_limbo()
        })
        .map(|(id, e)| {
            let at = (e.position.rx(), e.position.ry());
            (id, at, sim.resolve(e.type_ref()).to_string())
        })
        .collect();
    units.sort_by_key(|unit| unit.1);
    units
}

/// Sends one order as a player's click travels: a native record through the
/// command queue, so `CommandAllowed` reads the decoded command.
fn order(
    scene: &mut HeadlessScenario,
    house: crate::sim::intern::InternedId,
    command: crate::sim::command::Command,
) {
    use crate::sim::command::{Command, CommandEnvelope};
    let sim = &mut scene.runtime.simulation;
    let record = match command {
        Command::Stop { entity_id } => {
            encode_stop_record(&sim.session, &sim.houses, house, entity_id)
        }
        Command::Scatter { entity_id } => encode_scatter_record(
            &sim.substrate.entities,
            &sim.session,
            &sim.houses,
            house,
            entity_id,
        ),
        _ => encode_megamission_record(
            &sim.substrate.entities,
            &sim.session,
            &sim.houses,
            house,
            &command,
        ),
    }
    .expect("the order encodes");
    let tick = sim.session.tick();
    sim.queue_command(CommandEnvelope::synchronized(record, tick));
    for _ in 0..4 {
        scene.tick();
    }
}

/// Plays frames until the module logs a line holding `wanted`; the lines.
fn play_until(scene: &mut HeadlessScenario, wanted: &str, frames: usize) -> Vec<String> {
    let mut log = Vec::new();
    for _ in 0..frames {
        scene.tick();
        log.extend(scene.runtime.simulation.ext_modules_mut().take_log());
        if log.iter().any(|line| line.contains(wanted)) {
            break;
        }
    }
    assert_eq!(scene.sim().ext_modules().status()[0].1, None, "{log:?}");
    log
}

/// Plays `wasm-sdk/examples/rust/muster-field`: a muster that waits for the player,
/// hire, redraw, improve, a merge and its supply, then the first wave, all
/// from player orders.
#[test]
fn muster_field_plays_a_round_from_player_orders() {
    use crate::sim::combat::TargetKind;
    use crate::sim::command::Command;

    let Some((mut scene, player, house)) = muster_field() else {
        return;
    };
    let units = camp_units(&scene, house);
    let officer = units
        .iter()
        .find(|unit| unit.2 == "SSRV")
        .expect("the quartermaster stands")
        .clone();
    let row: CampUnits = units.iter().filter(|u| u.2 != "SSRV").cloned().collect();
    assert_eq!(row.len(), 3, "three offers at camp rank 1");
    // At unlimited game speed these frames pass in seconds.
    for _ in 0..4700 {
        scene.tick();
    }
    assert_eq!(camp_units(&scene, house), units, "the muster waits");
    assert_eq!(credits(&scene, player), 1600);
    let camp = row[1].1;
    let line = (camp.0, camp.1 + 5);
    let to = |entity_id, (target_rx, target_ry)| Command::Move {
        entity_id,
        target_rx,
        target_ry,
    };
    let guard = |entity_id, (x, y)| Command::Guard {
        entity_id,
        target: Some(TargetKind::Cell(x, y)),
    };

    // A move along the row hires nobody; one out of it does.
    order(&mut scene, house, to(row[0].0, camp));
    assert_eq!(credits(&scene, player), 1600);
    order(&mut scene, house, to(row[0].0, line));
    let after_hire = credits(&scene, player);
    assert!(after_hire < 1600, "the move hired");
    order(
        &mut scene,
        house,
        Command::Stop {
            entity_id: officer.0,
        },
    );
    assert_eq!(credits(&scene, player), after_hire - 50, "a redraw");
    order(&mut scene, house, guard(officer.0, officer.1));
    assert_eq!(credits(&scene, player), after_hire - 650, "an improvement");
    // A hired unit may still stand in the row.
    let mut taken = vec![row[0].0];
    let offers = |scene: &HeadlessScenario, taken: &[u64]| -> CampUnits {
        let units = camp_units(scene, house);
        units
            .into_iter()
            .filter(|u| u.1.1 == camp.1 && u.2 != "SSRV" && !taken.contains(&u.0))
            .collect()
    };
    assert_eq!(offers(&scene, &taken).len(), 4, "camp rank 2 offers four");

    // Hire by type until three of a kind merge into a champion.
    scene
        .runtime
        .simulation
        .houses
        .get_mut(&house)
        .expect("the player's house")
        .economy_mut()
        .add_credits(20_000);
    let mut hired: Vec<String> = vec![row[0].2.clone()];
    let mut log = Vec::new();
    for _ in 0..40 {
        if log.iter().any(|l: &String| l.contains("精锐")) {
            break;
        }
        let count = |ty: &str| hired.iter().filter(|h| *h == ty).count();
        let row = offers(&scene, &taken);
        match row.iter().max_by_key(|unit| count(&unit.2)) {
            Some(best) if count(&best.2) > 0 => {
                hired.push(best.2.clone());
                taken.push(best.0);
                order(&mut scene, house, to(best.0, line));
            }
            _ => order(
                &mut scene,
                house,
                Command::Stop {
                    entity_id: officer.0,
                },
            ),
        }
        log.extend(scene.runtime.simulation.ext_modules_mut().take_log());
    }
    assert!(log.iter().any(|l| l.contains("三合一")), "{log:?}");
    let trucks: CampUnits = camp_units(&scene, house)
        .into_iter()
        .filter(|u| ["TRUCKB", "PICK", "BUS"].contains(&u.2.as_str()))
        .collect();
    assert_eq!(trucks.len(), 3, "a merge offers three supplies");
    order(&mut scene, house, to(trucks[0].0, (camp.0, camp.1 - 9)));
    let log = scene.runtime.simulation.ext_modules_mut().take_log();
    assert!(log.iter().any(|l| l.contains("获得补给")), "{log:?}");

    // A champion alone is surrounded: two more go with it.
    for _ in 0..2 {
        let offer = offers(&scene, &taken)[0].0;
        taken.push(offer);
        order(&mut scene, house, to(offer, line));
    }
    let company = |scene: &HeadlessScenario| {
        camp_units(scene, house)
            .into_iter()
            .filter(|u| u.1.1 >= camp.1 + 2)
            .count()
    };
    // Out of the row and into the line.
    for _ in 0..150 {
        scene.tick();
    }
    let fielded = company(&scene);
    assert_eq!(fielded, 3, "a champion and two more");
    let before = credits(&scene, player);
    order(
        &mut scene,
        house,
        Command::Scatter {
            entity_id: officer.0,
        },
    );
    let log = play_until(&mut scene, "第2/8波", 9000);
    // A champion, a supply and a full company beat the first wave.
    assert!(log.iter().any(|l| l.starts_with("胜，歼")), "{log:?}");
    assert!(credits(&scene, player) >= before + 535, "the wage is paid");
    assert_eq!(company(&scene), fielded, "the dead return");
    eprintln!("{}", log.join("\n"));
}

/// An empty company loses three banners, and the campaign ends in defeat.
#[test]
fn muster_field_ends_when_the_last_banner_falls() {
    use crate::sim::command::Command;

    let Some((mut scene, _, house)) = muster_field() else {
        return;
    };
    let mut log = Vec::new();
    for banners in [2, 1] {
        let officer = camp_units(&scene, house)
            .into_iter()
            .find(|unit| unit.2 == "SSRV")
            .expect("the quartermaster stands");
        order(
            &mut scene,
            house,
            Command::Scatter {
                entity_id: officer.0,
            },
        );
        let wanted = "第1/8波【探路散兵】";
        log = play_until(&mut scene, wanted, 9000);
        let last = log.iter().find(|l| l.contains(wanted)).expect("a muster");
        assert!(last.starts_with("败，歼"), "{log:?}");
        assert!(last.ends_with(&format!("军旗{banners}")), "{log:?}");
    }
    let officer = camp_units(&scene, house)
        .into_iter()
        .find(|unit| unit.2 == "SSRV")
        .expect("the quartermaster stands");
    order(
        &mut scene,
        house,
        Command::Scatter {
            entity_id: officer.0,
        },
    );
    log.extend(play_until(&mut scene, "军旗倒下", 9000));
    assert!(
        log.iter().any(|l| l.contains("最后一面军旗倒下")),
        "{log:?}"
    );
}

/// Muster Field's variable `name` of house `index`, as its `ui.wasm` reads
/// it (the module publishes the camp, `muster_field_data::proto`).
fn muster_var(scene: &HeadlessScenario, index: usize, name: &str) -> i64 {
    let sim = scene.sim();
    let var = sim
        .ext_modules
        .vars
        .lookup(ModuleSource::Mod, name)
        .unwrap_or_else(|| panic!("Muster Field declares {name}"));
    let holder = module_var_holder(
        &sim.substrate.entities,
        &sim.houses,
        &sim.ext_modules,
        house_ref(index),
        var,
    )
    .expect("a house variable");
    sim.ext_modules.vars.read(var, holder).0
}

/// Sends the interface's two-byte message as its button does: through the
/// command stream to the mod's `on_message`.
fn muster_button(
    scene: &mut HeadlessScenario,
    house: crate::sim::intern::InternedId,
    what: u8,
    index: u8,
) {
    use crate::sim::command::CommandEnvelope;
    let sim = &mut scene.runtime.simulation;
    let record = encode_module_message_record(&sim.session, &sim.houses, house, 0, &[what, index])
        .expect("the message encodes");
    let tick = sim.session.tick();
    sim.queue_command(CommandEnvelope::synchronized(record, tick));
    for _ in 0..4 {
        scene.tick();
    }
}

/// Plays Muster Field from its interface alone, when
/// `VERA20K_TEST_MUSTER_UI_WASM` names its `ui.wasm` (and
/// `VERA20K_TEST_MUSTER_WASM` its `rules.wasm`): the published camp, and
/// each button doing what its key does (hire, keep, redraw, improve, a
/// dismissal, the battle).
#[test]
fn muster_field_plays_from_its_interface() {
    let Some(ui_path) = std::env::var_os("VERA20K_TEST_MUSTER_UI_WASM") else {
        return;
    };
    let ui = std::fs::read(ui_path).expect("ui.wasm reads");
    let client = vera20k_wasm_ext::ClientModule::load(
        &ui,
        vera20k_wasm_ext::Limits::MOD,
        vera20k_wasm_ext::client::CLIENT_FRAME_BUDGET,
    )
    .unwrap_or_else(|e| panic!("ui.wasm loads: {e}"));
    for export in ["client_on_start", "client_on_render", "client_on_events"] {
        assert!(client.has_export(export), "ui.wasm exports {export}");
    }
    let Some((mut scene, player, house)) = muster_field() else {
        return;
    };
    // proto's message kinds and variable layout.
    const HIRE: u8 = 1;
    const KEEP: u8 = 2;
    const REDRAW: u8 = 3;
    const IMPROVE: u8 = 4;
    const START: u8 = 5;
    const DISMISS: u8 = 7;
    let var = |scene: &HeadlessScenario, name| muster_var(scene, player, name);
    let byte = |packed: i64, at: usize| (packed >> (8 * at)) as u8;
    let member = |scene: &HeadlessScenario, at: usize| byte(var(scene, "MfCompanyLow"), at);

    assert_eq!(var(&scene, "MfPhase"), 1, "the muster is published");
    assert_eq!(var(&scene, "MfWave"), 1);
    assert_eq!(var(&scene, "MfBanners"), 3);
    assert_eq!(var(&scene, "MfFlags") & 1, 1, "the officer stands");
    let offers = var(&scene, "MfOffers");
    for at in 0..3 {
        assert_eq!(
            byte(offers, at) & 0x40,
            0x40,
            "offer {at} stands: {offers:x}"
        );
    }
    assert_eq!(byte(offers, 3), 0, "three offers at camp rank 1");

    // Hire offer 0: it joins the company where the line begins.
    let kind = byte(offers, 0) & 0x1f;
    muster_button(&mut scene, house, HIRE, 0);
    assert!(credits(&scene, player) < 1600, "the button hired");
    assert_eq!(
        member(&scene, 0) & 0x1f,
        kind,
        "member 0 is the offer hired"
    );

    // Keep offer 1, then let it go.
    muster_button(&mut scene, house, KEEP, 1);
    assert_eq!(byte(var(&scene, "MfOffers"), 1) & 0x20, 0x20, "kept");
    muster_button(&mut scene, house, KEEP, 1);
    assert_eq!(byte(var(&scene, "MfOffers"), 1) & 0x20, 0, "let go");

    let money = credits(&scene, player);
    muster_button(&mut scene, house, REDRAW, 0);
    assert_eq!(credits(&scene, player), money - 50, "a redraw");
    muster_button(&mut scene, house, IMPROVE, 0);
    assert_eq!(credits(&scene, player), money - 650, "an improvement");
    assert_eq!(var(&scene, "MfRank"), 1);
    assert_eq!(byte(var(&scene, "MfOffers"), 3) & 0x40, 0x40, "four offers");

    // A dismissal pays half back and empties the place.
    let money = credits(&scene, player);
    muster_button(&mut scene, house, DISMISS, 0);
    assert!(credits(&scene, player) > money, "the dismissal refunds");
    assert_eq!(member(&scene, 0), 0, "member 0 left");

    // An empty company may fight: the battle starts and is published.
    muster_button(&mut scene, house, START, 0);
    assert_eq!(var(&scene, "MfPhase"), 2, "the battle began");
    for _ in 0..60 {
        scene.tick();
    }
    let battle = var(&scene, "MfBattle");
    assert!((battle >> 32) & 0xffff > 0, "raiders arrived: {battle:x}");
    let log = scene.runtime.simulation.ext_modules_mut().take_log();
    assert_eq!(scene.sim().ext_modules().status()[0].1, None, "{log:?}");
}

/// Spawns a Grizzly for the first computer house beside its base.
/// Returns (house index, tank, its cell).
pub(super) fn computer_tank(scene: &mut HeadlessScenario) -> (usize, u64, (u16, u16)) {
    spawn_for_computer(scene, "MTNK")
}

/// Spawns `type_name` for the first computer house beside its base.
pub(super) fn spawn_for_computer(
    scene: &mut HeadlessScenario,
    type_name: &str,
) -> (usize, u64, (u16, u16)) {
    let rules = &scene.runtime.resources.rules;
    let sim = &mut scene.runtime.simulation;
    let (index, house) = sim
        .houses
        .order()
        .iter()
        .copied()
        .enumerate()
        .find(|(_, id)| {
            let state = &sim.houses[id];
            !state.is_human() && !state.is_defeated() && state.base_center().is_some()
        })
        .expect("the battle has a computer house");
    let (bx, by) = sim.houses[&house].base_center().expect("a base centre");
    let owner = sim.interner.resolve(house).to_string();
    for n in 0..400 {
        let (Ok(rx), Ok(ry)) = (
            u16::try_from(i32::from(bx) + n % 20 - 10),
            u16::try_from(i32::from(by) + n / 20 - 10),
        ) else {
            continue;
        };
        let walkable = sim
            .path_grid()
            .is_some_and(|grid| grid.is_walkable_for_infantry(rx, ry));
        let empty = sim.occupancy().get(rx, ry).is_none_or(|cell| {
            cell.is_empty_on(crate::sim::movement::locomotor::MovementLayer::Ground)
        });
        if !walkable || !empty {
            continue;
        }
        let z = terrain_cell_level(sim.map.resolved_terrain.as_ref(), rx, ry).unwrap_or(0);
        if let Some(id) = sim.spawn_object_at_height(type_name, owner.as_str(), rx, ry, 0, z, rules)
        {
            return (index, id, (rx, ry));
        }
    }
    panic!("no free cell beside the computer base");
}

/// Runs the `wasm-sdk/examples/rust/orders-rules` module when
/// `VERA20K_TEST_ORDERS_WASM` names its build.
#[test]
fn a_rust_built_orders_module_runs() {
    let Some(path) = std::env::var_os("VERA20K_TEST_ORDERS_WASM") else {
        return;
    };
    let Some((retail, _)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let bytes = std::fs::read(&path).expect("module file reads");
    let mut scene = crate::headless_scenario::load_with_mod_module(
        &retail,
        MAP,
        SEED,
        session_with_computer(),
        &bytes,
    )
    .expect("scenario loads with the module");
    let strength = scene
        .runtime
        .resources
        .rules
        .object("E1")
        .expect("E1")
        .strength;
    assert_eq!(strength, 250);
    for _ in 0..30 {
        scene.tick();
    }
    assert_eq!(scene.sim().ext_modules().status()[0].1, None);
    let log = scene.runtime.simulation.ext_modules_mut().take_log();
    for line in ["orders-rules: doubled E1 Strength", "orders-rules: ordered"] {
        assert!(log.iter().any(|l| l == line), "{line}: {log:?}");
    }
}

/// A save carries each module's memory, globals and stream; the loaded match
/// runs its modules on exactly as the live one does.
#[test]
fn a_saved_match_resumes_its_modules_exactly() {
    use crate::sim::snapshot::GameSnapshot;
    let Some(mut live) = scenario() else { return };
    let house = neutral_index(&live);
    live.runtime
        .simulation
        .install_ext_module(
            &live.runtime.resources.rules,
            ModuleSource::Map,
            &paying_module(house_ref(house)),
        )
        .expect("module installs");
    for _ in 0..20 {
        live.tick();
    }
    let rules = &live.runtime.resources.rules;
    let bytes = GameSnapshot::save_validated(
        live.sim(),
        0,
        rules.simulation_config_hash(),
        "ext modules",
        0,
    );
    let mut loaded = GameSnapshot::load(&bytes).expect("save loads").sim;
    loaded
        .restore_after_snapshot_load()
        .expect("modules restore");
    loaded.rebuild_caches_after_load(
        live.sim().resolved_terrain().expect("terrain").clone(),
        Default::default(),
        rules,
    );
    loaded
        .restore_map_authority_after_snapshot_load(rules, rules.overlay_registry(), None)
        .expect("map authority restores");
    loaded.resolve_type_handles(rules);
    let mut resumed = scenario().expect("second load");
    resumed.runtime.simulation = loaded;
    let digests = |scene: &HeadlessScenario| {
        scene
            .sim()
            .ext_modules
            .checksum_digests()
            .collect::<Vec<_>>()
    };
    assert_eq!(digests(&resumed), digests(&live));
    for _ in 0..40 {
        live.tick();
        resumed.tick();
        assert_eq!(digests(&resumed), digests(&live));
    }
    assert_eq!(credits(&resumed, house), credits(&live, house));
    assert_eq!(
        resumed.sim().ext_modules().status(),
        live.sim().ext_modules().status()
    );
}

#[test]
fn lua_rules_run_from_a_mod_and_resume_after_save() {
    let Some((retail, _)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let scratch = tempfile::tempdir().expect("test Lua mod folder");
    std::fs::write(
        scratch.path().join("mod.ini"),
        "[Mod]\nName=Lua save test\n",
    )
    .expect("write mod manifest");
    // A stale mod module must never take precedence over the native script.
    std::fs::write(scratch.path().join("rules.wasm"), b"bad wasm").unwrap();
    std::fs::write(scratch.path().join("ui.wasm"), b"bad ui").unwrap();
    let vanilla = scenario_with_computer().expect("retail map loads");
    let house = neutral_index(&vanilla);
    let source = format!(
        r#"
local tick = 0
local total = 0
function on_start()
  assert(io == nil and os == nil and package == nil and debug == nil)
  vera.log("lua-started")
end
function on_frame(frame)
  assert(vera.frame() == frame)
  tick = tick + 1
  local roll, status = vera.random(1, 100)
  assert(status == 0)
  total = total + roll
  if tick == 30 then
    local _, status = vera.action("AddMoney", {}, {{value = total}})
    assert(status == 0)
    vera.log("lua-paid")
  end
end
"#,
        house_ref(house)
    );
    std::fs::write(scratch.path().join("rules.lua"), &source).expect("write rules.lua");
    let mut live = crate::headless_scenario::load_with_mod_folder(
        &retail,
        MAP,
        SEED,
        session_against_computer(MAP),
        scratch.path(),
    )
    .expect("game loader finds Lua rules in the mod");
    let agreement = |scene: &HeadlessScenario| {
        scene
            .sim()
            .ext_modules()
            .network_rules_digest("fixture".into())
    };
    assert_ne!(agreement(&live), agreement(&vanilla));
    for _ in 0..20 {
        live.tick();
    }
    assert_eq!(
        live.sim().ext_modules().status(),
        [(ModuleSource::Mod, None)]
    );
    let log = live.runtime.simulation.ext_modules_mut().take_log();
    assert!(log.iter().any(|line| line == "lua-started"), "{log:?}");
    let initial_credits = credits(&live, house);

    // The existing save container must hold the module bytes and the Lua VM's
    // local variables. Removing the source must not affect continuation.
    std::fs::remove_file(scratch.path().join("rules.lua")).expect("remove the test fixture script");
    let mut resumed = saved_and_loaded(&live);
    assert_eq!(agreement(&resumed), agreement(&live));
    for _ in 0..32 {
        live.tick();
        resumed.tick();
        assert_eq!(ext_hash(&live), ext_hash(&resumed));
        assert_eq!(credits(&live, house), credits(&resumed, house));
        assert_eq!(
            live.sim().ext_modules().status(),
            [(ModuleSource::Mod, None)]
        );
    }
    assert!(credits(&resumed, house) > initial_credits);
    let log = resumed.runtime.simulation.ext_modules_mut().take_log();
    assert!(log.iter().any(|line| line == "lua-paid"), "{log:?}");
    assert!(!log.iter().any(|line| line == "lua-started"));
}

pub(super) fn prop(name: &str) -> i32 {
    vera20k_wasm_ext::property_id(name).expect("known property")
}

pub(super) fn install(scene: &mut HeadlessScenario, source: ModuleSource, module: &[u8]) {
    scene
        .runtime
        .simulation
        .install_ext_module(&scene.runtime.resources.rules, source, module)
        .expect("module installs");
}

/// Module `slot`'s memory at `at`, little endian.
fn memory_at<const N: usize>(scene: &HeadlessScenario, slot: usize, at: usize) -> [u8; N] {
    let memory = scene.sim().ext_modules.slots[slot].module.memory();
    memory[at..at + N].try_into().expect("in memory")
}

pub(super) fn mem_i32(scene: &HeadlessScenario, slot: usize, at: usize) -> i32 {
    i32::from_le_bytes(memory_at(scene, slot, at))
}

pub(super) fn mem_i64(scene: &HeadlessScenario, slot: usize, at: usize) -> i64 {
    i64::from_le_bytes(memory_at(scene, slot, at))
}

/// The modules' share of the state hash: modules, modifiers and variables.
pub(super) fn ext_hash(scene: &HeadlessScenario) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::hash::DefaultHasher::new();
    scene.sim().ext_modules.hash_state(&mut hasher);
    hasher.finish()
}

/// A save of `live` loaded into a fresh scenario, as the existing save test
/// does it.
pub(super) fn saved_and_loaded(live: &HeadlessScenario) -> HeadlessScenario {
    use crate::sim::snapshot::GameSnapshot;
    let rules = &live.runtime.resources.rules;
    let bytes = GameSnapshot::save_validated(
        live.sim(),
        0,
        rules.simulation_config_hash(),
        "ext modules",
        0,
    );
    let mut loaded = GameSnapshot::load(&bytes).expect("save loads").sim;
    loaded
        .restore_after_snapshot_load()
        .expect("modules restore");
    loaded.rebuild_caches_after_load(
        live.sim().resolved_terrain().expect("terrain").clone(),
        Default::default(),
        rules,
    );
    loaded
        .restore_map_authority_after_snapshot_load(rules, rules.overlay_registry(), None)
        .expect("map authority restores");
    loaded.resolve_type_handles(rules);
    let mut resumed = scenario().expect("second load");
    resumed.runtime.simulation = loaded;
    resumed
}

/// The first live, placed unit or infantry, and a house that does not own it.
fn placed_unit(scene: &HeadlessScenario) -> (u64, usize) {
    let sim = scene.sim();
    let (id, entity) = sim
        .entities()
        .iter_sorted()
        .find(|(_, e)| {
            matches!(
                e.category(),
                crate::map::entities::EntityCategory::Unit
                    | crate::map::entities::EntityCategory::Infantry
            ) && e.lifecycle.object_alive()
                && e.lifecycle.cell_marked()
                && !e.lifecycle.in_limbo()
        })
        .expect("the map has a placed unit");
    let other = sim
        .houses
        .order()
        .iter()
        .position(|h| *h != entity.owner())
        .expect("a second house");
    (id, other)
}

/// Two hostile GIs two cells apart on open ground far from the map's own
/// objects: (scenario, attacker, target).
pub(super) fn gi_duel() -> Option<(HeadlessScenario, u64, u64)> {
    use crate::sim::house_state::HouseState;
    let mut scene = scenario()?;
    let crate::sim::runtime::SimRuntime {
        simulation: sim,
        resources,
    } = &mut scene.runtime;
    let rules = &resources.rules;
    for (name, side) in [("Americans", 0), ("Russians", 1)] {
        let house = sim.interner.intern(name);
        sim.houses.get_or_register_for_test(house, || {
            HouseState::new(house, side, None, true, 10_000, 10)
        });
    }
    let occupied: Vec<(u16, u16)> = sim
        .entities()
        .iter_sorted()
        .map(|(_, e)| (e.position.rx(), e.position.ry()))
        .collect();
    let (x, y) = (20..120_u16)
        .flat_map(|y| (20..120_u16).map(move |x| (x, y)))
        .find(|&(x, y)| {
            let (Some(grid), Some(terrain)) = (sim.path_grid(), sim.resolved_terrain()) else {
                return false;
            };
            let Some(level) = terrain.cell(x, y).map(|c| c.level) else {
                return false;
            };
            (x - 1..=x + 3).all(|cx| {
                (y - 1..=y + 1).all(|cy| {
                    terrain.cell(cx, cy).is_some_and(|c| c.level == level)
                        && grid.cell(cx, cy).is_some_and(|c| c.ground_walkable)
                })
            }) && occupied
                .iter()
                .all(|&(ox, oy)| ox.abs_diff(x).max(oy.abs_diff(y)) >= 14)
        })?;
    // A power plant each, far away, so neither house is defeated.
    for (plant, owner) in [("GAPOWR", "Americans"), ("NAPOWR", "Russians")] {
        (20..120_u16)
            .flat_map(|py| (20..120_u16).map(move |px| (px, py)))
            .filter(|&(px, py)| px.abs_diff(x).max(py.abs_diff(y)) >= 16)
            .find_map(|(px, py)| sim.spawn_object(plant, owner, px, py, 0, rules))?;
    }
    let attacker = sim.spawn_object("E1", "Americans", x, y, 0, rules)?;
    let target = sim.spawn_object("E1", "Russians", x + 2, y, 0, rules)?;
    sim.resolve_type_handles(rules);
    Some((scene, attacker, target))
}

/// Orders `attacker` to attack `target`, as its player would, then ticks
/// until `target` first loses health; returns the loss.
pub(super) fn first_hit(
    scene: &mut HeadlessScenario,
    attacker: u64,
    target: u64,
    mut each: impl FnMut(&HeadlessScenario),
) -> i32 {
    use crate::sim::command::{Command, CommandEnvelope};
    let full = scene
        .sim()
        .entities()
        .get(target)
        .expect("target")
        .health
        .current();
    let order = {
        let sim = scene.sim();
        CommandEnvelope::new(
            sim.interner.get("Americans").expect("Americans house"),
            sim.session.tick() + 1,
            Command::clicked_mission(
                attacker,
                crate::sim::mission::MissionType::Attack,
                crate::sim::combat::TargetKind::Entity(target),
            ),
        )
    };
    let mut orders = vec![order];
    for _ in 0..300 {
        scene
            .runtime
            .advance_frame(
                &std::mem::take(&mut orders),
                crate::headless_scenario::SIM_TICK_MS,
                crate::sim::world::TickLane::Ordinary,
                &mut crate::sim::world::FrameEffects::default(),
            )
            .expect("frame advances");
        each(scene);
        let now = scene
            .sim()
            .entities()
            .get(target)
            .expect("target lives")
            .health
            .current();
        if now < full {
            return full - now;
        }
    }
    panic!("the GIs never fought");
}

/// An unlimited modifier, its handle and its effect on the object come back
/// from a save.
#[test]
#[ignore = "slow; CI runs it"]
fn a_modifier_survives_save_and_load() {
    let Some(mut live) = scenario() else { return };
    let (unit, _) = placed_unit(&live);
    let speed = prop("SpeedMultiplier");
    let module = wat::parse_str(format!(
        r#"(module
  (import "vera:sim@1.0" "modify" (func $modify (param i64 i32 i32 i64 i32 i64 i32 i32) (result i32)))
  (import "vera:sim@1.0" "get" (func $get (param i64 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (func (export "on_scenario_start")
    (drop (call $modify (i64.const {unit}) (i32.const {speed})
      (i32.const 1) (i64.const 32768) (i32.const -1) (i64.const 0) (i32.const 7) (i32.const 64))))
  (func (export "on_frame")
    (drop (call $get (i64.const {unit}) (i32.const {speed}) (i32.const 96)))
    (drop (call $get (i64.load (i32.const 64)) (i32.const {remaining}) (i32.const 104)))))"#,
        remaining = prop("Remaining"),
    ))
    .expect("test module parses");
    install(&mut live, ModuleSource::Map, &module);
    for _ in 0..3 {
        live.tick();
    }
    let mut resumed = saved_and_loaded(&live);
    let speed_of = |scene: &HeadlessScenario| {
        scene
            .sim()
            .entities()
            .get(unit)
            .expect("unit")
            .effect_speed_multiplier()
    };
    assert_eq!(speed_of(&resumed), 0.5);
    assert_eq!(
        resumed.sim().ext_modules().modifiers(),
        live.sim().ext_modules().modifiers()
    );
    assert_eq!(ext_hash(&resumed), ext_hash(&live));
    for _ in 0..5 {
        live.tick();
        resumed.tick();
    }
    assert_eq!(ext_hash(&resumed), ext_hash(&live));
    assert_eq!(mem_i64(&resumed, 0, 96), 32_768);
    assert_eq!(mem_i64(&resumed, 0, 104), -1, "unlimited");
}

/// `vera.vars` bytes for (name, scope, visibility, default) entries.
fn vars_section(entries: &[(&str, u8, u8, i64)]) -> String {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (name, scope, visibility, default) in entries {
        bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(&[*scope, *visibility]);
        bytes.extend_from_slice(&default.to_le_bytes());
    }
    let escaped: String = bytes.iter().map(|b| format!("\\{b:02x}")).collect();
    format!(r#"(@custom "vera.vars" "{escaped}")"#)
}

/// Declared variables: IDs from 1000, defaults, global, house and object
/// scope, a `find` by object variable, saves, removal with the object, and a
/// wrong scope stopping the module.
#[test]
#[ignore = "slow; CI runs it"]
fn declared_variables_keep_their_scopes_defaults_and_saves() {
    let Some(mut scene) = scenario() else { return };
    let (unit, house) = placed_unit(&scene);
    let house = house_ref(house);
    let section = vars_section(&[("Wave", 0, 3, 7), ("Score", 1, 1, 3), ("Marked", 2, 2, 0)]);
    let module = wat::parse_str(format!(
        r#"(module
  {section}
  (import "vera:sim@1.0" "lookup" (func $lookup (param i32 i32 i32 i32) (result i32)))
  (import "vera:sim@1.0" "var_get" (func $var_get (param i64 i32 i32) (result i32)))
  (import "vera:sim@1.0" "var_set" (func $var_set (param i64 i32 i64) (result i32)))
  (import "vera:sim@1.0" "find" (func $find (param i32 i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 400) "Wavemap.ScoreMARKED")
  (func (export "on_scenario_start")
    (drop (call $lookup (i32.const 15) (i32.const 400) (i32.const 4) (i32.const 0)))
    (drop (call $lookup (i32.const 15) (i32.const 404) (i32.const 9) (i32.const 4)))
    (drop (call $lookup (i32.const 15) (i32.const 413) (i32.const 6) (i32.const 8)))
    (drop (call $var_get (i64.const 0) (i32.const 1000) (i32.const 16)))
    (drop (call $var_get (i64.const {house}) (i32.const 1001) (i32.const 24)))
    (drop (call $var_get (i64.const {unit}) (i32.const 1002) (i32.const 32)))
    (drop (call $var_set (i64.const 0) (i32.const 1000) (i64.const 9)))
    (drop (call $var_set (i64.const {house}) (i32.const 1001) (i64.const 5)))
    (drop (call $var_set (i64.const {unit}) (i32.const 1002) (i64.const 1)))
    ;; Query at 128: Objects, whole map, one clause Var(Subject, 1002) = 1.
    (i32.store (i32.const 184) (i32.const 1))
    (i32.store8 (i32.const 192) (i32.const 3))
    (i32.store8 (i32.const 194) (i32.const 1))
    (i32.store (i32.const 196) (i32.const 1002))
    (i64.store (i32.const 200) (i64.const 1))
    (i32.store (i32.const 40)
      (call $find (i32.const 128) (i32.const 80) (i32.const 256) (i32.const 4) (i32.const 224)))))"#
    ))
    .expect("test module parses");
    install(&mut scene, ModuleSource::Map, &module);
    scene.tick();
    assert_eq!(scene.sim().ext_modules().status()[0].1, None);
    let ids: Vec<i32> = (0..3).map(|i| mem_i32(&scene, 0, i * 4)).collect();
    assert_eq!(ids, vec![1000, 1001, 1002]);
    let defaults: Vec<i64> = [16, 24, 32].map(|at| mem_i64(&scene, 0, at)).to_vec();
    assert_eq!(defaults, vec![7, 3, 0]);
    assert_eq!(mem_i32(&scene, 0, 40), 0, "find succeeded");
    assert_eq!(mem_i32(&scene, 0, 224), 1, "one marked object");
    assert_eq!(mem_i64(&scene, 0, 256), unit as i64);
    let read = |scene: &HeadlessScenario, scope: i64, var: i32| {
        let sim = scene.sim();
        sim.ext_modules()
            .declared_var(&sim.substrate.entities, &sim.houses, scope, var)
    };
    let values = |scene: &HeadlessScenario| {
        [(0, 1000), (house, 1001), (unit as i64, 1002)].map(|(s, v)| read(scene, s, v))
    };
    assert_eq!(values(&scene), [Some(9), Some(5), Some(1)]);

    let resumed = saved_and_loaded(&scene);
    assert_eq!(values(&resumed), [Some(9), Some(5), Some(1)]);
    assert_eq!(ext_hash(&resumed), ext_hash(&scene));

    // The object leaves the game: its variable goes with it.
    scene.runtime.simulation.uninit(unit);
    for _ in 0..3 {
        scene.tick();
    }
    assert!(scene.sim().entities().get(unit).is_none());
    assert!(scene.sim().ext_modules.vars.values.object.is_empty());

    // An object variable read with global scope stops the module that does it.
    let wrong = wat::parse_str(
        r#"(module
  (import "vera:sim@1.0" "var_get" (func $var_get (param i64 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (func (export "on_frame") (drop (call $var_get (i64.const 0) (i32.const 1002) (i32.const 0)))))"#,
    )
    .expect("test module parses");
    install(&mut scene, ModuleSource::Mod, &wrong);
    scene.tick();
    let status = scene.sim().ext_modules().status();
    let reason = status[0].1.as_deref().expect("the mod module stopped");
    assert!(reason.contains("scope"), "{reason}");
    assert_eq!(status[1].1, None);
}

/// Runs the SDK's `modifier-vars` example when `VERA20K_TEST_MODIFIER_WASM`
/// names its build (`wasm-sdk/examples/rust/modifier-vars`).
#[test]
fn a_rust_built_modifier_module_runs() {
    let Some(path) = std::env::var_os("VERA20K_TEST_MODIFIER_WASM") else {
        return;
    };
    let Some(mut scene) = scenario() else { return };
    let first = scene
        .sim()
        .entities()
        .iter_sorted()
        .next()
        .map(|(id, _)| id)
        .expect("the map has objects");
    let bytes = std::fs::read(&path).expect("module file reads");
    install(&mut scene, ModuleSource::Mod, &bytes);
    for _ in 0..45 {
        scene.tick();
    }
    assert_eq!(scene.sim().ext_modules().status()[0].1, None);
    let log = scene.runtime.simulation.ext_modules_mut().take_log();
    for line in ["doubled", "variables set", "expired"] {
        let line = format!("modifier-vars: {line}");
        assert!(log.contains(&line), "{line} in {log:?}");
    }
    let sim = scene.sim();
    assert_eq!(
        sim.ext_modules()
            .declared_var(&sim.substrate.entities, &sim.houses, 0, 1000),
        Some(8)
    );
    assert_eq!(
        sim.ext_modules()
            .declared_var(&sim.substrate.entities, &sim.houses, first as i64, 1001),
        Some(1)
    );
}

/// `ActionParams` with `id`, `arg`, `value` and `house` set, as WAT stores
/// at `at` (appendix "Fixed layouts").
pub(super) fn params_wat(at: u32, id: i32, arg: i32, value: i64, house: i64) -> String {
    format!(
        "(i32.store (i32.const {at}) (i32.const {id})) (i32.store (i32.const {}) (i32.const {arg})) \
         (i64.store (i32.const {}) (i64.const {value})) (i64.store (i32.const {}) (i64.const {house}))",
        at + 4,
        at + 16,
        at + 40
    )
}

/// Runs `wasm-sdk/examples/rust/actions-demo` when `VERA20K_TEST_ACTIONS_WASM` names
/// its `rules.wasm`: SDK actions reach the owners.
#[test]
fn a_rust_built_actions_module_runs() {
    let Some(path) = std::env::var_os("VERA20K_TEST_ACTIONS_WASM") else {
        return;
    };
    let Some(mut scene) = scenario() else { return };
    let bytes = std::fs::read(&path).expect("module file reads");
    scene
        .runtime
        .simulation
        .install_ext_module(&scene.runtime.resources.rules, ModuleSource::Mod, &bytes)
        .expect("module installs");
    scene.tick();
    assert_eq!(scene.sim().ext_modules().status()[0].1, None);
    assert!(scene.sim().trigger_runtime.global_variable_is_set(3));
    let log = scene.runtime.simulation.ext_modules_mut().take_log();
    for line in ["damage", "heal", "guard"] {
        let line = format!("actions-demo: {line}");
        assert!(log.contains(&line), "{line} in {log:?}");
    }
    assert!(!log.iter().any(|l| l == "actions-demo: failed"), "{log:?}");
}

/// Query bytes: `scope`, area 0 or a 1x1 rectangle at `cell`, `owner`,
/// `viewpoint`, and property clauses `(property, Eq, value)`.
pub(super) fn query_wat(
    at: u32,
    scope: i32,
    cell: Option<i64>,
    owner: i64,
    viewpoint: i64,
    clauses: &[(&str, i64)],
) -> String {
    let mut wat = format!(
        "(i32.store (i32.const {at}) (i32.const {scope}))\n\
         (i64.store (i32.const {}) (i64.const {owner}))\n\
         (i64.store (i32.const {}) (i64.const {viewpoint}))\n\
         (i32.store (i32.const {}) (i32.const {}))\n",
        at + 32,
        at + 40,
        at + 56,
        clauses.len()
    );
    if let Some(cell) = cell {
        wat += &format!(
            "(i32.store (i32.const {}) (i32.const 2))\n\
             (i64.store (i32.const {}) (i64.const {cell}))\n\
             (i32.store (i32.const {}) (i32.const 1))\n\
             (i32.store (i32.const {}) (i32.const 1))\n",
            at + 4,
            at + 8,
            at + 16,
            at + 20
        );
    }
    for (i, (name, value)) in clauses.iter().enumerate() {
        let clause = at + 64 + 16 * i as u32;
        wat += &format!(
            "(i32.store (i32.const {}) (i32.const {}))\n\
             (i64.store (i32.const {}) (i64.const {value}))\n",
            clause + 4,
            prop(name),
            clause + 8
        );
    }
    wat
}

/// RFC 15.1, item 7: each frame digests a fifteenth of the pages, so a
/// write shows within 15 frames, on the frame its page comes round; new
/// pages wait for theirs with digest 0.
#[test]
fn memory_digests_visit_every_page_within_fifteen_frames() {
    use super::PageDigests;
    let page = vera20k_wasm_ext::PAGE_BYTES;
    let refresh = |digests: &mut PageDigests, memory: &[u8], frame| {
        digests.refresh(memory.len(), frame, |at, out: &mut [u8]| {
            out.copy_from_slice(&memory[at..at + out.len()]);
            true
        });
    };
    let mut memory = vec![0u8; 20 * page];
    let mut digests = PageDigests::default();
    refresh(&mut digests, &memory, 0);
    assert_eq!(digests.0.len(), 20, "the page count shows at once");
    assert_eq!(digests.0[1], 0, "a new page waits for its turn");
    assert_ne!(digests.0[15], 0, "page 15 is frame 0's");
    digests = PageDigests::of(&memory);
    let before = digests.clone();
    memory[7 * page + 3] = 1;
    for frame in 1..7 {
        refresh(&mut digests, &memory, frame);
        assert_eq!(digests, before, "frame {frame}");
    }
    refresh(&mut digests, &memory, 7);
    assert_eq!(digests, PageDigests::of(&memory));
    // Page 19 comes round on frames 4, 19, 34, ...
    memory[19 * page] = 2;
    for frame in 8..19 {
        refresh(&mut digests, &memory, frame);
        assert_ne!(digests, PageDigests::of(&memory), "frame {frame}");
    }
    refresh(&mut digests, &memory, 19);
    assert_eq!(digests, PageDigests::of(&memory));
    memory.extend(std::iter::repeat_n(5u8, page));
    refresh(&mut digests, &memory, 19);
    assert_eq!(digests.0[20], 0, "a grown page waits");
    refresh(&mut digests, &memory, 20);
    assert_eq!(digests, PageDigests::of(&memory), "its turn");
}

/// A save before any page's turn resumes with the running game's digests.
#[test]
fn a_save_before_the_first_module_phase_keeps_its_digests() {
    let Some(mut live) = scenario() else { return };
    let house = neutral_index(&live);
    live.runtime
        .simulation
        .install_ext_module(
            &live.runtime.resources.rules,
            ModuleSource::Map,
            &paying_module(house_ref(house)),
        )
        .expect("module installs");
    let mut resumed = saved_and_loaded(&live);
    let digests = |scene: &HeadlessScenario| {
        scene
            .sim()
            .ext_modules
            .checksum_digests()
            .collect::<Vec<_>>()
    };
    assert_eq!(digests(&resumed), digests(&live));
    live.tick();
    resumed.tick();
    assert_eq!(digests(&resumed), digests(&live));
}

/// The published XXH32 vectors: short input, then stripes, words and bytes.
#[test]
fn page_digests_are_xxh32() {
    use super::page_digest;
    assert_eq!(page_digest(b""), 0x02CC_5D05);
    assert_eq!(page_digest(b"abc"), 0x32D1_53FF);
    let long = b"Nobody inspects the spammish repetition";
    assert_eq!(page_digest(long), 0xE229_3B2F);
}

/// A module that traps in `vera_init` when it is installed (a TypeScript
/// module without `on_rules` runs its top-level code there) stops the load
/// with the last line it logged in that call, past the log lines kept
/// before it.
#[test]
fn an_install_stop_quotes_the_last_line_vera_init_logged() {
    const ABORT: &str = "abort: Index out of range at assembly/index.ts:42:7";
    let module = |init: &str| {
        wat::parse_str(format!(
            r#"(module
  (import "vera:sim@1.0" "log" (func $log (param i32 i32)))
  (memory (export "memory") 1)
  (data (i32.const 0) "{ABORT}")
  (func (export "vera_init") {init}))"#
        ))
        .expect("test module parses")
    };
    let log_abort = format!("(call $log (i32.const 0) (i32.const {}))", ABORT.len());
    let empty = crate::rules::ini_parser::IniFile::empty();
    let rules = crate::rules::ruleset::RuleSet::from_ini(&empty).expect("empty rules read");
    let mut sim = crate::sim::world::Simulation::new();
    for _ in 0..super::LOG_KEPT {
        sim.ext_modules.keep_log("earlier".to_owned());
    }
    let trap = "vera_init trapped: wasm `unreachable` instruction executed";
    let stop = sim
        .install_ext_module(
            &rules,
            ModuleSource::Mod,
            &module(&format!("{log_abort} unreachable")),
        )
        .expect_err("vera_init traps");
    assert_eq!(stop, format!("{trap}; its last log line: {ABORT:?}"));
    // The next module's stop does not borrow that line.
    let stop = sim
        .install_ext_module(&rules, ModuleSource::Mod, &module("unreachable"))
        .expect_err("vera_init traps");
    assert_eq!(stop, trap);
    // A module that logs and runs to the end installs.
    sim.install_ext_module(&rules, ModuleSource::Mod, &module(&log_abort))
        .expect("vera_init returns");
}

#[cfg(not(target_arch = "wasm32"))]
fn gameplay_sdk_scenario(files: &[(&str, &str)]) -> Option<HeadlessScenario> {
    let (retail, _) = crate::rules::retail_ini_fixture::retail_assets()?;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::write(root.join("mod.ini"), "[Mod]\nName=Gameplay SDK\n").unwrap();
    for (name, src) in files {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, src).unwrap();
    }
    Some(
        crate::headless_scenario::load_with_mod_folder(
            &retail,
            MAP,
            SEED,
            session_against_computer(MAP),
            root,
        )
        .expect("gameplay SDK mod loads"),
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_private_namespaces_coexist_and_restore() {
    let Some(mut live) = gameplay_sdk_scenario(&[
        (
            "Plugins/Lib/plugin.toml",
            r#"
[plugin]
id="lib"
version="1.2.0"
api="1.0"
[runtime]
simulation="logic.lua"
[settings]
bonus=9
"#,
        ),
        (
            "Plugins/Lib/logic.lua",
            r#"
private=1
Commands.register("ping",{},function() View.set("received",1) end)
Plugin.provide("add",function(a)
    a.sum=a.n+Plugin.settings.bonus
    return a
end)
function on_start() Plugin.log("start") end
function on_frame() assert(private==1) end
"#,
        ),
        (
            "Plugins/Game/plugin.toml",
            r#"
[plugin]
id="game"
version="1.0.0"
api="1.0"
[dependencies]
lib="1.0"
[runtime]
simulation="logic.lua"
"#,
        ),
        (
            "Plugins/Game/logic.lua",
            r#"
private=2
Commands.register("ping",{},function() View.set("received",2) end)
local lib=Plugin.require("lib")
local count=0
function on_start()
    assert(io==nil and package==nil and debug==nil and load==nil and _sdk_chunk==nil)
    local t={n=4}
    assert(lib.add(t).sum==13 and t.sum==nil)
    Plugin.log("start")
end
function on_frame(tick)
    assert(private==2 and vera.frame()==tick)
    count=count+1
    if count==8 then Plugin.log("restored") end
end
"#,
        ),
        (
            "rules.lua",
            "private=3\nfunction on_frame() assert(private==3) end",
        ),
    ]) else {
        return;
    };
    for _ in 0..4 {
        live.tick();
    }
    let lines = live.runtime.simulation.ext_modules_mut().take_log();
    assert_eq!(
        live.sim().ext_modules().status(),
        [(ModuleSource::Mod, None)],
        "{lines:?}"
    );
    assert!(
        lines
            .windows(2)
            .any(|x| x == ["[lib] start", "[game] start"]),
        "{lines:?}"
    );
    let mut resumed = saved_and_loaded(&live);
    for _ in 0..6 {
        live.tick();
        resumed.tick();
        assert_eq!(ext_hash(&live), ext_hash(&resumed));
    }
    let lines = resumed.runtime.simulation.ext_modules_mut().take_log();
    assert!(lines.iter().any(|x| x == "[game] restored"), "{lines:?}");
    for scene in [&mut live, &mut resumed] {
        let view = scene.sim().ext_modules().gameplay_view().unwrap();
        assert_eq!(view.get(-1, "lib:cmd.ping"), Some(1 << 8));
        let route = view.get(-1, "game:cmd.ping").unwrap();
        assert_eq!(route, 2 << 8);
        let msg =
            crate::sim::gameplay_sdk::presentation::packet((route >> 8) as u8, "ping", 0, 0, 0, 0)
                .unwrap();
        let owner = scene.sim().session().current_house().unwrap();
        sdk_send(scene, owner, &msg);
        let view = scene.sim().ext_modules().gameplay_view().unwrap();
        assert_eq!(view.get(0, "game:received"), Some(2));
        assert_eq!(view.get(0, "lib:received"), None);
    }
    assert_eq!(ext_hash(&live), ext_hash(&resumed));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_timers_and_attributes_resume_exactly() {
    let Some(mut live) = gameplay_sdk_scenario(&[
        (
            "Plugins/Rules/plugin.toml",
            r#"
[plugin]
id="probe"
version="1.0.0"
api="1.0"
[runtime]
simulation="rules.lua"
data="game.json"
"#,
        ),
        (
            "Plugins/Rules/game.json",
            r#"{
            "attributes":{
                "hp":{"scope":"global","initial":10,"max":100},
                "mana":{"scope":"global","initial":1,"max":5,"regen":2,"period":3}
            }
        }"#,
        ),
        (
            "Plugins/Rules/rules.lua",
            r#"
local A=Attributes
local ticks=0
function on_start(f)
    assert(A.get(0,"mana")==1)
    State.set("a",{value=7})
    local a=State.snapshot()
    State.set("a",false)
    State.restore(a)
    a.a.value=10
    assert(State.get("a").value==7)
    local events=0
    Events.on("OnAttributeChanged",function(e)
        events=events+1
        View.set("events",events)
    end)
    assert(A.modify(0,"hp","boots","flat",10)==20)
    assert(A.modify(0,"hp","aura","percent",5000,4)==30)
    assert(A.modify(0,"hp","gear","final",-1)==29)
    assert(A.modify(0,"hp","boots","flat",12)==32)
    assert(A.inspect(0,"hp").flat==12)
    local bad=Timer.after(5,function() error("cancel failed") end)
    assert(Timer.cancel(bad) and not Timer.cancel(bad))
    Timer.every(2,function(id,now)
        ticks=ticks+1
        if ticks==3 then assert(Timer.cancel(id)) end
    end)
    Timer.after(7,function() View.set("order",1) end)
    Timer.after(7,function() View.set("order",2) end)
    Timer.after(9,function()
        assert(ticks==3 and A.get(0,"hp")==21 and A.get(0,"mana")==5)
        Plugin.log("scheduled")
    end)
end
"#,
        ),
    ]) else {
        return;
    };
    for _ in 0..3 {
        live.tick();
    }
    let fields =
        |s: &HeadlessScenario, k: &str| s.sim().ext_modules().gameplay_view().unwrap().get(0, k);
    assert_eq!(fields(&live, "probe:attr.hp"), Some(32));
    let mut resumed = saved_and_loaded(&live);
    assert_eq!(fields(&resumed, "probe:attr.hp"), Some(32));
    for _ in 0..10 {
        live.tick();
        resumed.tick();
        assert_eq!(ext_hash(&live), ext_hash(&resumed));
    }
    assert_eq!(fields(&resumed, "probe:attr.mana"), Some(5));
    assert_eq!(fields(&resumed, "probe:attr.hp"), Some(21));
    assert_eq!(fields(&resumed, "probe:order"), Some(2));
    assert_eq!(fields(&resumed, "probe:events"), Some(7));
    let lines = resumed.runtime.simulation.ext_modules_mut().take_log();
    assert!(lines.iter().any(|x| x == "[probe] scheduled"), "{lines:?}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_damage_decision_consumes_shield_before_health() {
    use super::decide_tests::{health, hit};
    let Some(mut live) = gameplay_sdk_scenario(&[
        (
            "Plugins/Shield/plugin.toml",
            r#"
[plugin]
id="shield"
version="1.0.0"
api="1.0"
[runtime]
simulation="logic.lua"
"#,
        ),
        (
            "Plugins/Shield/logic.lua",
            r#"
local A=Attributes
A.define("shield",{initial=13,max=13})
function on_start()
    local units=vera.find{where={{"Health",">",100}}}
    local unit=assert(units[1])
    View.set("unit",unit)
    Events.on("BeforeDamage",function(e)
        assert(e.previous==10 and e.native==10)
        local absorbed=A.get(unit,"shield")
        if absorbed>e.previous then absorbed=e.previous end
        A.add(unit,"shield",-absorbed)
        return e.previous-absorbed
    end,{target=unit})
    Events.on("AfterDamage",function(e) View.set("actual",e.value) end,{target=unit})
end
"#,
        ),
    ]) else {
        return;
    };
    live.tick();
    assert_eq!(
        live.sim().ext_modules().status(),
        [(ModuleSource::Mod, None)]
    );
    let victim = live
        .sim()
        .ext_modules()
        .gameplay_view()
        .unwrap()
        .get(0, "shield:unit")
        .unwrap() as u64;
    let initial = health(&live, victim);
    hit(&mut live, victim, 10);
    assert_eq!(health(&live, victim), initial);
    live.tick();
    let mut resumed = saved_and_loaded(&live);
    for scene in [&mut live, &mut resumed] {
        assert_eq!(
            scene
                .sim()
                .ext_modules()
                .gameplay_view()
                .unwrap()
                .get(victim as i64, "shield:attr.shield"),
            Some(3)
        );
        hit(scene, victim, 10);
        assert_eq!(health(scene, victim), initial - 7);
        scene.tick();
        assert_eq!(
            scene
                .sim()
                .ext_modules()
                .gameplay_view()
                .unwrap()
                .get(0, "shield:actual"),
            Some(7)
        );
    }
    assert_eq!(ext_hash(&live), ext_hash(&resumed));
}

#[cfg(not(target_arch = "wasm32"))]
fn sdk_send(scene: &mut HeadlessScenario, player: crate::sim::intern::InternedId, bytes: &[u8]) {
    use crate::sim::command::CommandEnvelope;
    let sim = &mut scene.runtime.simulation;
    let record = encode_module_message_record(&sim.session, &sim.houses, player, 0, bytes).unwrap();
    sim.queue_command(CommandEnvelope::synchronized(record, sim.session.tick()));
    for _ in 0..4 {
        scene.tick();
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_commands_validate_sender_range_cooldown_and_replay() {
    use crate::sim::gameplay_sdk::presentation::packet;
    let Some(mut scene) = gameplay_sdk_scenario(&[
        (
            "Plugins/Radio/plugin.toml",
            r#"
[plugin]
id="radio"
api="1.0"
version="1.0.0"
[runtime]
simulation="rules.lua"
"#,
        ),
        (
            "Plugins/Radio/rules.lua",
            r#"
local count=0
local blocked=0
local function run(e)
    assert(vera.get(e.actor,"Owner")==e.sender)
    count=count+1
    View.set("count",count)
end
Events.on("OnCommandRejected",function(e)
    blocked=blocked+1
    View.set("blocked",blocked)
end)
Commands.register("cast",{actor=true,target="cell",range=3,cooldown=30,min=1,max=5},run)
Commands.register("heal",{actor=true,target="unit",relation="own",range=3},run)
"#,
        ),
    ]) else {
        return;
    };
    scene.tick();
    let player = scene.sim().session().current_house().unwrap();
    let (actor, target, other) = {
        let mut owned = None;
        let mut enemy = None;
        for (id, unit) in scene.sim().entities().iter_sorted() {
            if unit.lifecycle.in_limbo() || unit.health.current() <= 0 {
                continue;
            }
            if unit.owner() == player {
                owned = Some((
                    id as i64,
                    super::cell_ref(unit.position.rx(), unit.position.ry()),
                ));
            } else {
                enemy = Some(id as i64);
            }
        }
        let (unit, cell) = owned.expect("player unit");
        (unit, cell, enemy.expect("other unit"))
    };
    let value =
        |s: &HeadlessScenario, k: &str| s.sim().ext_modules().gameplay_view().unwrap().get(0, k);
    let cast = |actor, cell, arg| packet(1, "cast", actor, 1, cell, arg).unwrap();
    for msg in [&b"bad"[..], &b"OG\x01"[..], &[255u8; 96][..]] {
        sdk_send(&mut scene, player, msg);
    }
    for packet in [
        cast(other, target, 2),
        cast(actor, target, 42),
        cast(actor, super::cell_ref(60000, 60000), 1),
        cast(actor, i64::MAX, 1),
        cast(-1, target, 2),
        packet(1, "heal", actor, 2, other, 0).unwrap(),
    ] {
        sdk_send(&mut scene, player, &packet);
    }
    assert_eq!(value(&scene, "radio:count"), None);
    assert_eq!(value(&scene, "radio:blocked"), Some(6));
    sdk_send(&mut scene, player, &cast(actor, target, 2));
    assert_eq!(value(&scene, "radio:count"), Some(1));
    let mut restored = saved_and_loaded(&scene);
    for run in [&mut scene, &mut restored] {
        sdk_send(run, player, &cast(actor, target, 2));
        assert_eq!(value(run, "radio:blocked"), Some(7));
        sdk_send(run, player, &packet(1, "heal", actor, 2, actor, 0).unwrap());
        assert_eq!(value(run, "radio:count"), Some(2));
        for _ in 0..30 {
            run.tick();
        }
        sdk_send(run, player, &cast(actor, target, 1));
        assert_eq!(value(run, "radio:count"), Some(3));
    }
    assert_eq!(ext_hash(&scene), ext_hash(&restored));
}

#[cfg(not(target_arch = "wasm32"))]
fn sdk_mode_scene(config: &str, logic: &str) -> Option<HeadlessScenario> {
    gameplay_sdk_scenario(&[
        (
            "Plugins/Arena/plugin.toml",
            r#"
[plugin]
id="arena"
version="1.0.0"
api="1.0"
[runtime]
data="game.json"
simulation="play.lua"
"#,
        ),
        ("Plugins/Arena/game.json", config),
        ("Plugins/Arena/play.lua", logic),
    ])
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_unsubscribe_releases_handlers_and_preserves_nested_dispatch_order() {
    let Some(mut scene) = sdk_mode_scene(
        "{}",
        r#"
local n=0
local function watch(f) return Events.listen(Plugin.id,"ping",f) end
function on_start()
    local first,removed,last,late
    local order=""
    first=watch(function(v)
        order=order.."A"
        assert(Events.off(first) and not Events.off(first))
        assert(Events.off(removed))
        late=watch(function() order=order.."D" end)
        Events.emit("ping",2)
    end)
    removed=watch(function() error("removed listener ran") end)
    last=watch(function(v) order=order..(v==2 and "C" or "c") end)
    Events.emit("ping",1)
    assert(order=="ACDc",order)
    assert(Events.off(late) and Events.off(last))
    watch(function() n=n+1 end)
end
local ticks=0
function on_frame()
    ticks=ticks+1
    -- Cancel 2,048 temporary subscriptions, then send 64 events in a
    -- single callback. Scanning inactive entries would exceed its budget.
    if ticks<=32 then
        for i=1,64 do
            local temp=watch(function() error("stale callback") end)
            assert(Events.off(temp))
        end
    elseif ticks==33 then
        for i=1,64 do Events.emit("ping",i) end
        View.set("received",n)
    end
end
"#,
    ) else {
        return;
    };
    for _ in 0..36 {
        scene.tick();
    }
    assert_eq!(
        scene.sim().ext_modules().status(),
        [(ModuleSource::Mod, None)]
    );
    let view = scene.sim().ext_modules().gameplay_view().unwrap();
    assert_eq!(view.get(0, "arena:received"), Some(64));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_eliminated_player_cannot_cast_an_actorless_command() {
    use crate::sim::gameplay_sdk::presentation::packet;
    let Some(mut scene) = sdk_mode_scene(
        r#"{"mode":{"id":"arena","victory":"script","heroOnly":true,"respawnFrames":5}}"#,
        r#"
function on_start()
    local h=vera.humans()[1]
    local units=vera.find{owner=h,where={{"Health",">",1}}}
    Mode.hero(h,assert(units[1]))
end
Commands.register("leave",{},function(e)
    Mode.eliminate(e.sender)
    assert(Mode.actor(e.sender)==nil)
end)
Commands.register("cast",{},function() error("eliminated player cast a command") end)
Events.on("OnCommandRejected",function(e)
    assert(e.reason=="eliminated" and e.name=="cast")
    View.set("rejected",1)
end)
"#,
    ) else {
        return;
    };
    scene.tick();
    let player = scene.sim().session().current_house().unwrap();
    let house = super::house_ref(scene.sim().houses.index_of(player).unwrap());
    let value = |s: &HeadlessScenario, scope: i64, key: &str| {
        s.sim()
            .ext_modules()
            .gameplay_view()
            .unwrap()
            .get(scope, key)
    };
    assert_eq!(value(&scene, house, "arena:teamScore"), Some(0));
    assert!(value(&scene, house, "arena:hero").unwrap() > 0);
    sdk_send(&mut scene, player, &packet(1, "leave", 0, 0, 0, 0).unwrap());
    let mut resumed = saved_and_loaded(&scene);
    for s in [&mut scene, &mut resumed] {
        sdk_send(s, player, &packet(1, "cast", 0, 0, 0, 0).unwrap());
        assert_eq!(s.sim().ext_modules().status(), [(ModuleSource::Mod, None)]);
        assert_eq!(value(s, house, "arena:hero"), Some(0));
        assert_eq!(value(s, house, "arena:active"), Some(0));
        assert_eq!(value(s, house, "arena:respawn"), None);
        assert_eq!(value(s, 0, "arena:rejected"), Some(1));
    }
    assert_eq!(ext_hash(&scene), ext_hash(&resumed));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_resources_and_real_team_victory() {
    use crate::sim::gameplay_sdk::presentation::packet;
    let Some(mut scene) = sdk_mode_scene(
        r#"{
        "mode":{"id":"race","sharedVision":false,"vision":"fog","victory":"score","scoreLimit":5,"baseBuilding":false,"harvest":false},
        "resources":{"charge":{"initial":80,"max":100},"gold":{"initial":20,"max":50}}
    }"#,
        r#"
local notifications=0
Events.on("OnResourceChanged",function(e)
    assert(Resources.get(e.subject,"gold")==10 and Resources.get(e.subject,"charge")==40)
    notifications=notifications+1
    View.set("changed",notifications)
end)
Events.on("OnMatchEnd",function(e) View.set("ended",e.team) end)
Commands.register("buy",{},function(e)
    assert(not Resources.pay(e.sender,{charge=40,gold=30}))
    assert(Resources.get(e.sender,"charge")==80)
    assert(Resources.pay(e.sender,{charge=40,gold=10}))
    Mode.award(e.sender,3)
end)
Commands.register("win",{},function(e) Mode.award(e.sender,2) end)
"#,
    ) else {
        return;
    };
    scene.tick();
    let player = scene.sim().session().current_house().unwrap();
    let actor = super::house_ref(scene.sim().houses.index_of(player).unwrap());
    let value = |scene: &HeadlessScenario, s: i64, k: &str| {
        scene.sim().ext_modules().gameplay_view().unwrap().get(s, k)
    };
    assert_eq!(
        scene.sim().ext_modules().status(),
        [(ModuleSource::Mod, None)]
    );
    assert!(scene.sim().session().game_options().fog_of_war);
    assert!(!scene.runtime.resources.rules.general.ally_reveal);
    assert!(scene.sim().ext_modules().gameplay_flag("no_build"));
    assert!(!scene.sim().ext_modules().gameplay_flag("no_production"));
    assert!(scene.sim().ext_modules().gameplay_flag("no_harvest"));
    assert_eq!(value(&scene, actor, "arena:resource.charge"), Some(80));
    sdk_send(&mut scene, player, &packet(1, "buy", 0, 0, 0, 0).unwrap());
    assert_eq!(
        scene.sim().ext_modules().status(),
        [(ModuleSource::Mod, None)]
    );
    assert_eq!(value(&scene, 0, "arena:changed"), Some(2));
    assert_eq!(value(&scene, actor, "arena:teamScore"), Some(3));
    let mut resumed = saved_and_loaded(&scene);
    for s in [&mut scene, &mut resumed] {
        sdk_send(s, player, &packet(1, "win", 0, 0, 0, 0).unwrap());
        assert_eq!(s.sim().ext_modules().status(), [(ModuleSource::Mod, None)]);
        assert_eq!(value(s, actor, "arena:result"), Some(1));
        assert_eq!(value(s, actor, "arena:team"), value(s, 0, "arena:ended"));
        assert_eq!(
            s.sim().houses[&player].outcome().map(|o| o.kind),
            Some(crate::sim::house_state::HouseOutcomeKind::Victory)
        );
    }
    assert_eq!(ext_hash(&scene), ext_hash(&resumed));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_area_timer_starts_at_sample_frame() {
    let Some(mut scene) = sdk_mode_scene(
        "{}",
        r#"
function on_frame(t)
    if t~=3 then return end
    local owner=vera.humans()[1]
    local targets=vera.find{owner=owner,where={{"Health",">",1}}}
    local cell=assert(vera.get(assert(targets[1]),"Cell"))
    Events.on("OnEnterArea",function(e)
        View.set("entered",e.frame)
        Timer.after(1,function(_,when) View.set("fired",when) end)
    end,{area={owner=owner,cell=cell,width=1,height=1},frames=3})
end
"#,
    ) else {
        return;
    };
    for _ in 0..9 {
        scene.tick();
        assert_eq!(
            scene.sim().ext_modules().status(),
            [(ModuleSource::Mod, None)]
        );
    }
    let view = scene.sim().ext_modules().gameplay_view().unwrap();
    assert_eq!(view.get(0, "arena:entered"), Some(4));
    assert_eq!(view.get(0, "arena:fired"), Some(5));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_hero_only_blocks_commands_and_respawns_original_type() {
    use crate::sim::command::Command;
    use crate::sim::mission::MissionType;
    let Some(mut scene) = sdk_mode_scene(
        r#"{
        "mode":{"id":"survival","victory":"survive","duration":250,"vision":"revealed",
                "respawnFrames":12,"heroOnly":true,"followCamera":true,"production":false}
    }"#,
        r#"
function on_start()
    local humans=vera.humans()
    local targets=vera.find{owner=humans[1],where={{"Health",">",1}}}
    Mode.hero(humans[1],assert(targets[1]))
    View.set("start",targets[1])
    Events.on("OnRespawn",function(e) View.set("reborn",e.subject) end)
end
"#,
    ) else {
        return;
    };
    scene.tick();
    assert_eq!(
        scene.sim().ext_modules().status(),
        [(ModuleSource::Mod, None)]
    );
    let player = scene.sim().session().current_house().unwrap();
    let owner = super::house_ref(scene.sim().houses.index_of(player).unwrap());
    let value = |s: &HeadlessScenario, r: i64, k: &str| {
        s.sim().ext_modules().gameplay_view().unwrap().get(r, k)
    };
    let id = value(&scene, 0, "arena:start").unwrap() as u64;
    let candidate = scene
        .sim()
        .entities()
        .iter_sorted()
        .find(|(i, u)| *i != id && u.owner() == player)
        .unwrap()
        .0;
    let allowed = |s: &HeadlessScenario, cmd: &Command| {
        s.sim()
            .gameplay_accepts_actor(player, cmd, &s.runtime.resources.rules)
    };
    let check = |s: &HeadlessScenario, actor, expected| {
        assert_eq!(allowed(s, &Command::Stop { entity_id: actor }), expected);
        for mission in [MissionType::Move, MissionType::Guard, MissionType::Capture] {
            let cmd = Command::MegaMission {
                entity_id: actor,
                mission,
                target: None,
                destination: None,
            };
            assert_eq!(allowed(s, &cmd), expected);
        }
        assert_eq!(
            allowed(
                s,
                &Command::ArchiveObject {
                    entity_id: actor,
                    target_id: candidate,
                }
            ),
            expected
        );
        assert!(allowed(s, &Command::Cheer));
    };
    assert!(scene.sim().ext_modules().gameplay_flag("no_production"));
    assert_eq!(value(&scene, owner, "@follow"), Some(id as i64));
    check(&scene, id, true);
    check(&scene, candidate, false);
    assert!(!allowed(
        &scene,
        &Command::SetRally {
            rx: 1,
            ry: 1,
            producer_ids: vec![id, candidate],
        }
    ));
    let original = scene.sim().entities().get(id).unwrap().type_ref();
    super::decide_tests::hit(&mut scene, id, 50000);
    for _ in 0..5 {
        scene.tick();
    }
    assert_eq!(value(&scene, owner, "@controlled"), Some(0));
    check(&scene, id, false);
    check(&scene, candidate, false);
    let mut resumed = saved_and_loaded(&scene);
    resumed.runtime.resources = std::sync::Arc::clone(&scene.runtime.resources);
    assert!(scene.sim().retains_snapshot_continuation());
    assert!(resumed.sim().retains_snapshot_continuation());
    assert_eq!(ext_hash(&scene), ext_hash(&resumed), "restore boundary");
    for t in 0..40 {
        scene.tick();
        resumed.tick();
        assert_eq!(
            scene.sim().next_stable_object_id(),
            resumed.sim().next_stable_object_id(),
            "allocation diverged at frame {t}"
        );
        let runtime = |s: &HeadlessScenario| {
            let slot = &s.sim().ext_modules().slots[0];
            (
                slot.module.globals().to_vec(),
                slot.last_frame_ops,
                value(s, 0, "arena:reborn"),
                value(s, owner, "@controlled"),
                s.sim().ext_modules().status(),
            )
        };
        assert_eq!(runtime(&scene), runtime(&resumed), "frame {t}");
        assert_eq!(
            ext_hash(&scene),
            ext_hash(&resumed),
            "full module checksum, frame {t}"
        );
    }
    for s in [&mut scene, &mut resumed] {
        assert_eq!(s.sim().ext_modules().status(), [(ModuleSource::Mod, None)]);
        let next = value(s, 0, "arena:reborn").unwrap() as u64;
        assert_ne!(id, next);
        assert_eq!(value(s, owner, "@controlled"), Some(next as i64));
        assert_eq!(value(s, owner, "@follow"), Some(next as i64));
        check(s, next, true);
        check(s, candidate, false);
        check(s, id, false);
        let hero = s.sim().entities().get(next).unwrap();
        assert_eq!(hero.type_ref(), original);
        assert_eq!(hero.owner(), player);
    }
    assert_eq!(ext_hash(&scene), ext_hash(&resumed));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_reload_replays_without_reissuing_and_rejects_changed_history() {
    use crate::sim::gameplay_sdk::{Project, presentation::packet};
    let config = r#"{"mode":{"id":"demo"},"resources":{"gold":{"initial":100}}}"#;
    let logic = r#"
function on_start()
    local players=vera.humans()
    assert(Resources.pay(players[1],{gold=7}))
    vera.action("AddMoney",players[1],{value=59})
end
Commands.register("future",{},function(e)
    View.set("phase",4)
end)
"#;
    let Some(mut s) = sdk_mode_scene(config, logic) else {
        return;
    };
    s.tick();
    let player = s.sim().session().current_house().unwrap();
    let owner = super::house_ref(s.sim().houses.index_of(player).unwrap());
    let credits = s.sim().houses[&player].economy().credits();
    let bundle = |text: &str| {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("Plugins/Arena");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("plugin.toml"),"[plugin]\nid=\"arena\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\ndata=\"game.json\"\nsimulation=\"play.lua\"\n").unwrap();
        std::fs::write(p.join("play.lua"), text).unwrap();
        std::fs::write(p.join("game.json"), config).unwrap();
        Project::read(dir.path())
            .unwrap()
            .bundle(None)
            .unwrap()
            .unwrap()
    };
    let prev = ext_hash(&s);
    let changed = bundle(&logic.replace("value=59", "value=61"));
    assert!(
        s.runtime
            .simulation
            .reload_gameplay_logic(&changed)
            .is_err()
    );
    assert_eq!(ext_hash(&s), prev);
    let next = bundle(&logic.replace("phase\",4", "phase\",9"));
    assert!(s.runtime.simulation.reload_gameplay_logic(&next).unwrap());
    assert!(!s.runtime.simulation.reload_gameplay_logic(&next).unwrap());
    assert_eq!(ext_hash(&s), prev);
    assert_eq!(credits, s.sim().houses[&player].economy().credits());
    let mut restored = saved_and_loaded(&s);
    for world in [&mut s, &mut restored] {
        sdk_send(world, player, &packet(1, "future", 0, 0, 0, 0).unwrap());
        let v = world.sim().ext_modules().gameplay_view().unwrap();
        assert_eq!(v.get(0, "arena:phase"), Some(9));
        assert_eq!(v.get(owner, "arena:resource.gold"), Some(93));
    }
    assert_eq!(ext_hash(&s), ext_hash(&restored));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_behavior_tree_and_timeline_continue_across_save() {
    let Some(mut run) = sdk_mode_scene(
        r#"{
        "mode":{"id":"patrol","vision":"revealed","victory":"script"},
        "test":{"budget":37},
        "behaviors":{"patrol":{"root":"top","interval":2,"nodes":[
            {"id":"top","kind":"selector","children":["act","idle"]},
            {"id":"act","kind":"sequence","children":["ok","wait","emit","count","walk"]},
            {"id":"ok","kind":"condition","name":"first"},
            {"id":"wait","kind":"wait","frames":6},
            {"id":"emit","kind":"play","name":"pulse"},
            {"id":"count","kind":"action","name":"progress"},
            {"id":"walk","kind":"move","point":"goal"},
            {"id":"idle","kind":"action","name":"tick"}
        ]}},
        "timelines":{"pulse":{"duration":29,"keys":[
            {"at":8,"kind":"event","name":"pulse","value":3},
            {"at":1,"kind":"event","name":"pulse","value":1},
            {"at":8,"kind":"event","name":"pulse","value":4},
            {"at":22,"kind":"anim","asset":"EXPLOLRG","anchor":"actor"}
        ]}}
    }"#,
        r#"
local output=0
AI.register("first",function(b) return not b.finished end)
AI.register("progress",function(b)
    b.finished=true
    View.set("passed",Plugin.data("test").budget)
    return true
end)
AI.register("tick",function(b)
    b.n=(b.n or 0)+1
    View.set("n",b.n)
    return true
end)
Events.on("OnBehaviorStep",function(e)
    if e.node=="walk" then View.set("walk",e.status=="success" and 1 or -1) end
end)
Events.on("OnTimelineKey",function(e)
    if e.name=="pulse" then
        output=output*10+e.value
        View.set("digits",output)
    else
        View.set("status",e.status)
    end
end)
Events.on("OnTimelineFinished",function(e) View.set("done",1) end)
function on_start()
    local humans=vera.humans()
    local owned=vera.find{owner=humans[1],where={{"Health",">",1}}}
    local obj=assert(owned[1])
    View.set("actor",obj)
    local cell=vera.offset_cell(vera.get(obj,"Cell"),5,1)
    local first=Timeline.play("pulse",{actor=obj})
    assert(Timeline.stop(first) and not Timeline.stop(first))
    assert(AI.start(obj,"patrol",{goal=cell}))
end
"#,
    ) else {
        return;
    };
    for _ in 0..12 {
        run.tick();
    }
    let view =
        |s: &HeadlessScenario, k: &str| s.sim().ext_modules().gameplay_view().unwrap().get(0, k);
    assert_eq!(
        run.sim().ext_modules().status(),
        [(ModuleSource::Mod, None)]
    );
    assert_eq!(view(&run, "arena:digits"), Some(1));
    assert_eq!(view(&run, "arena:passed"), Some(37));
    assert_eq!(view(&run, "arena:walk"), Some(1));
    let mut resumed = saved_and_loaded(&run);
    resumed.runtime.resources = std::sync::Arc::clone(&run.runtime.resources);
    for i in 0..36 {
        run.tick();
        resumed.tick();
        assert_eq!(ext_hash(&run), ext_hash(&resumed), "frame {i}");
    }
    assert_eq!(
        run.sim().ext_modules().status(),
        [(ModuleSource::Mod, None)]
    );
    assert_eq!(view(&run, "arena:digits"), Some(134));
    assert_eq!(view(&run, "arena:done"), Some(1));
    assert_eq!(view(&run, "arena:status"), Some(0));
    assert!(view(&run, "arena:n").unwrap() > 5);
    let id = view(&run, "arena:actor").unwrap();
    assert_eq!(
        run.sim()
            .ext_modules()
            .gameplay_view()
            .unwrap()
            .get(id, "arena:ai.node"),
        Some(8)
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gameplay_sdk_computer_assault_uses_actor_sight() {
    let Some(mut game) = sdk_mode_scene(
        r#"{
      "mode":{"id":"practice","victory":"script"},
      "behaviors":{"hunt":{"interval":2,"root":"root","nodes":[
        {"id":"root","kind":"sequence","children":["scan","attack"]},
        {"id":"scan","kind":"findEnemy","radius":20},
        {"id":"attack","kind":"attack"}
      ]}}
    }"#,
        r#"
Events.on("OnBehaviorStep",function(e)
    if e.status=="success" and e.node=="attack" and e.target>0 then View.set("engaged",e.target) end
end)
function on_start()
    local us=vera.humans()[1]
    local ours=vera.find{owner=us,where={{"Health",">",1}}}
    local enemies=vera.find{viewpoint=us,where={{"Relation","==",2},{"Health",">",1}}}
    local foe=vera.get(assert(enemies[1]),"Owner")
    local source=vera.get(assert(ours[1]),"Cell")
    local attacker
    for dy=-3,3 do
        attacker=Mode.spawn(foe,"MTNK",vera.offset_cell(source,3,dy))
        if attacker and attacker>0 then break end
    end
    assert(attacker and attacker>0 and AI.start(attacker,"hunt"))
    View.set("attacker",attacker)
end
"#,
    ) else {
        return;
    };
    for _ in 0..8 {
        game.tick();
    }
    assert_eq!(
        game.sim().ext_modules().status(),
        [(ModuleSource::Mod, None)]
    );
    let v = game.sim().ext_modules().gameplay_view().unwrap();
    let target = v
        .get(0, "arena:engaged")
        .expect("computer should see a nearby human unit");
    let player = game.sim().session().current_house().unwrap();
    assert_eq!(
        game.sim().entities().get(target as u64).unwrap().owner(),
        player
    );
    let attacker = v.get(0, "arena:attacker").unwrap();
    assert_eq!(v.get(attacker, "arena:ai.node"), Some(3));
}
