//! Shared setup for independent simulation tests.

use super::refinery_dock_test_support::{Scene, cell, scene_with};
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::rules::terrain_rules::LandType;
use crate::sim::combat::TargetKind;
use crate::sim::ore_growth::OreGrowthState;
use crate::sim::rng::SimRng;
use crate::sim::tiberium::test_support;
use serde_json::Value;

/// The refinery_dock rules with the row's `SpreadPercentage=` and
/// `Harvester=`, the stock overlay list and the row's `[General]` values.
fn rules_for(input: &Value) -> (RuleSet, IniFile) {
    rules_for_with(input, |_, _| {})
}

/// [`rules_for`] with `edit` applied to the rules text before the overlay
/// and land sections are appended.
fn rules_for_with(
    input: &Value,
    edit: impl FnOnce(&mut String, &mut IniFile),
) -> (RuleSet, IniFile) {
    let percentage = input["spread_percentage"].as_f64().unwrap_or(0.1);
    let mut text = super::refinery_dock_test_support::RULES
        .replace(
            "[Riparius]\nImage=1\nValue=25\n",
            &format!("[Riparius]\nImage=1\nValue=25\nSpreadPercentage={percentage}\n"),
        )
        .replace(
            "[Cruentus]\nImage=2\nValue=50\n",
            &format!("[Cruentus]\nImage=2\nValue=50\nSpreadPercentage={percentage}\n"),
        );
    if input["harvester"] == false {
        text = text.replacen("Harvester=yes", "Harvester=no", 1);
    }
    if input["cmin"] == true {
        // cmin_dock's Chrono Miner (a Teleport locomotor) and its twin.
        text = text.replacen("1=MTNK\n", "1=MTNK\n2=CMIN\n3=CTNK\n", 1);
        text.push_str(super::cmin_dock_test_support::CMIN);
    }
    let mut art = IniFile::from_str(
        "[GAREFN]\nFoundation=4x3\nQueueingCell=4,1\n[GAREFX]\nFoundation=4x3\nQueueingCell=4,1\n[GAOREP]\nFoundation=2x2\n",
    );
    edit(&mut text, &mut art);
    let overlays = test_support::tiberium_rules_text();
    let mut overlays = overlays[overlays.find("[OverlayTypes]").unwrap()..].to_owned();
    // Complete the stock ordinal table through image4 without changing the
    // common two-type fixture used by unrelated tests. Native reader range:
    // TiberiumClass::ReadINI721C5C..721CD6; live controls are in harvest_field.py.
    let mut extra_entries = String::new();
    let mut extra_tiberium = Vec::new();
    for raw_key in 125..=169 {
        let name = match raw_key {
            130..=149 => format!("TIB2_{:02}", raw_key - 129),
            150..=169 => format!("TIB3_{:02}", raw_key - 149),
            _ => format!("FILL{raw_key:03}"),
        };
        extra_entries.push_str(&format!("{raw_key}={name}\n"));
        if name.starts_with("TIB") {
            extra_tiberium.push(name);
        }
    }
    // Extend the list rather than creating a second OverlayTypes section.
    let list_end = overlays.find("\n[").unwrap();
    overlays.insert_str(list_end + 1, &extra_entries);
    text.push_str(&overlays);
    for name in extra_tiberium {
        text.push_str(&format!("[{name}]\nTiberium=yes\nLand=Tiberium\n"));
    }
    for land in LandType::ALL.iter().take(9) {
        text.push_str(&format!(
            "[{}]\nFoot=100%\nTrack=100%\nWheel=100%\nBuildable=yes\n",
            land.section_name()
        ));
    }
    let text = first_sections_only(&text);
    // Scenes share a few rules and ART texts; each is parsed once.
    let key = ("harvest scene rules", text.clone(), art.content_hash());
    let (rules, ini) = crate::test_fixture::once_per_process(key, || {
        let ini = IniFile::from_str(&text);
        let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
        rules.install_art_data(crate::rules::art_data::ArtRegistry::from_ini(&art));
        Some((rules, ini))
    })
    .unwrap();
    let mut rules = rules.with_fresh_serial();
    rules.general.tiberium_short_scan = input["short_scan"].as_i64().unwrap_or(6 * 256) as i32;
    rules.general.tiberium_long_scan = input["long_scan"].as_i64().unwrap_or(48 * 256) as i32;
    rules.general.harvester_load_rate = input["load_rate"].as_i64().unwrap_or(2) as i32;
    (rules, ini)
}

/// The overlay registry of the scene's rules: the stock list
/// (`test_support::tiberium_rules_text`) with the scene's land rows, so a
/// recalculated ore cell carries its `[Tiberium]` speed row.
pub(super) fn registry() -> &'static crate::rules::overlay_types::OverlayTypeRegistry {
    static REGISTRY: std::sync::OnceLock<crate::rules::overlay_types::OverlayTypeRegistry> =
        std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| {
        crate::rules::overlay_types::OverlayTypeRegistry::from_ini(
            &rules_for(&serde_json::json!({})).1,
            None,
        )
    })
}

/// The overlay name for a row cell's `(tiberium, variant)`.
fn overlay_name(kind: u64, variant: u64) -> String {
    match kind {
        0 => format!("TIB{:02}", variant + 1),
        1 => format!("GEM{:02}", variant + 1),
        2 => format!("TIB2_{:02}", variant + 1),
        3 => format!("TIB3_{:02}", variant + 1),
        other => panic!("tiberium {other}"),
    }
}

/// The scene with the row's prestate: no radio contact unless the row says
/// so, its ore cells (LandType recomputed), the queues sized on the oracle's
/// 16x16 MapSize, the archive, Unit+0x6D2 and the Scenario RNG seed.
pub(super) fn row_scene(input: &Value) -> Scene {
    row_scene_with(input, |_, _| {})
}

/// [`row_scene`] on rules whose text `edit` extends (more types).
/// `text` with only the first section of each name. The scenes were checked
/// against native runs with each name's first section in force; `IniFile`
/// resolves a repeated name through gamemd's CRC lookup (#2732), which can
/// pick a later one, such as the later land sections a scene's edit precedes.
fn first_sections_only(text: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    let mut keep = true;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if let Some(name) = line
            .trim()
            .strip_prefix('[')
            .and_then(|l| l.strip_suffix(']'))
        {
            keep = seen.insert(name.to_owned());
        }
        if keep {
            out.push_str(line);
        }
    }
    out
}

pub(super) fn row_scene_with(input: &Value, edit: impl FnOnce(&mut String, &mut IniFile)) -> Scene {
    let mut input = input.clone();
    if input.get("linked").is_none() {
        input["linked"] = false.into();
    }
    // Every row's miner stands off the refinery foundations, so it
    // Unlimbos on its own cell: the scan's Can_Enter_Cell reads raw
    // occupation, which a relocated spawn would leave on the spawn cell.
    if input.get("unlimbo_at_cell").is_none() {
        input["unlimbo_at_cell"] = true.into();
    }
    let (rules, ini) = rules_for_with(&input, edit);
    let cmin = input["cmin"] == true;
    let mut s = if cmin {
        let mut s = scene_with(
            &super::cmin_dock_test_support::cmin_base_input(&input),
            rules,
            &ini,
        );
        super::cmin_dock_test_support::dress_cmin(&mut s, &input);
        s
    } else {
        scene_with(&input, rules, &ini)
    };
    // Other objects on the row's cells, before the ore lands on them: an
    // allied Unit standing there (Unlimbo lists it and sets its vehicle
    // bit), or only the raw vehicle bit (`+0x124` 0x20), as a Drive holding
    // the cell as its next one.
    for at in input["units"].as_array().into_iter().flatten() {
        let (x, y) = cell(at);
        s.sim
            .spawn_object("MTNK", "Americans", x, y, 0, &s.rules)
            .expect("standing unit");
    }
    for at in input["reserved"].as_array().into_iter().flatten() {
        let (x, y) = cell(at);
        s.sim.substrate.raw_cell_occupation.mark_ground(x, y, 0x20);
    }
    let registry = registry();
    for ore in input["ore"].as_array().unwrap() {
        let at = (
            ore[0].as_u64().unwrap() as u16,
            ore[1].as_u64().unwrap() as u16,
        );
        let id = registry
            .id_for_name(&overlay_name(
                ore[2].as_u64().unwrap(),
                ore[3].as_u64().unwrap(),
            ))
            .unwrap();
        let grid = s.sim.map.overlay_grid.as_mut().unwrap();
        grid.place_overlay(at.0, at.1, id, ore[4].as_u64().unwrap() as u8);
        grid.recalculate_runtime_cell(s.sim.map.resolved_terrain.as_mut().unwrap(), registry, at);
    }
    let frame = s.sim.session.binary_frame();
    s.sim.ore_growth_state = OreGrowthState::new(33, 33);
    s.sim
        .ore_growth_state
        .reset_native_tiberium_classes_for_rect((16, 16), 4, frame);
    for queued in input["spread_queued"].as_array().into_iter().flatten() {
        s.sim
            .ore_growth_state
            .mark_native_spread_bitmap_for_tests(0, cell(queued));
    }
    s.sim
        .ore_growth_config
        .set_spreads_for_test(input["spreads"] != false);
    {
        let entity = s.sim.substrate.entities.get_mut(s.miner).unwrap();
        if let Some(archive) = input.get("archive").filter(|a| !a.is_null()) {
            let (x, y) = cell(archive);
            entity.set_archive_target(Some(TargetKind::Cell(x, y)));
        }
    }
    s.sim.substrate.update_miner(s.miner, |record| {
        record.set_harvesting_for_test(input["harvesting"] == true);
    });
    s.sim.scenario_rng = SimRng::new(input["seed"].as_u64().unwrap_or(1));
    if let Some(owned) = input["owned_by_current_house"].as_bool() {
        s.sim.session.set_game_mode(
            crate::sim::scenario_session::ScenarioGameMode::from_game_mode(
                input["game_mode"].as_i64().unwrap() as i32,
            ),
        );
        let current = s.sim.substrate.entities.get(s.miner).unwrap().owner();
        s.sim.session.set_current_house_for_test(Some(current));
        s.sim
            .substrate
            .entities
            .get_mut(s.miner)
            .unwrap()
            .seldom
            .discovery
            .set_owned_by_current_house_for_test(owned);
        s.sim.fog = crate::sim::vision::FogState::new(33, 33);
        s.sim.fog.reveal_cells_for_owner(
            current,
            input["mapped"].as_array().into_iter().flatten().map(cell),
        );
        for level in input["levels"].as_array().into_iter().flatten() {
            let (x, y) = cell(level);
            s.sim
                .map
                .resolved_terrain
                .as_mut()
                .unwrap()
                .cell_mut_for_test(x, y)
                .unwrap()
                .level = level[2].as_u64().unwrap() as u8;
        }
    }
    s
}
