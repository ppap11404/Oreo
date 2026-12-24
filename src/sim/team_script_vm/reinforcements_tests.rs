//! Original team_creation executions. Supplied prior state is explicit for
//! 6EC300/script50; action7 uses real Rust constructors, TaskForce admission,
//! class Unlimbo and scalar cleanup against the original composed executions.
//! Building-exit regressions additionally exercise instruction-derived rules
//! through production owners; they are not original whole-spawn goldens.

use std::collections::HashMap;

use serde_json::Value;

use crate::map::playfield::PlayfieldBounds;
use crate::map::resolved_terrain::{test_flat_cell, test_grid};
use crate::map::waypoints::Waypoint;
use crate::rules::ini_parser::IniFile;
use crate::rules::rule_policy::RulePolicy;
use crate::rules::ruleset::RuleSet;
use crate::rules::team_ai_ini::TeamAiIniRegistry;
use crate::rules::terrain_rules::TerrainRules;
use crate::sim::house_state::HouseState;
use crate::sim::trigger_runtime::install_team_ai_registry;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::install_fixture_path_grid;
use crate::sim::world::intern_rule_type_ids;
use crate::sim::world::{FrameEffects, Simulation};
fn int(value: &Value) -> i32 {
    i32::try_from(value.as_i64().unwrap()).unwrap()
}

pub(crate) fn reinforcement_world(
    rules: &RuleSet,
    terrain_rules: &TerrainRules,
    input: &Value,
) -> Simulation {
    let mut sim = Simulation::new();
    intern_rule_type_ids(&mut sim.interner, rules);
    sim.resolve_type_handles(rules);
    // Native crop's selected ordinary cells are level4/slope0/Road1.
    // Allocation/bounds are declared prior inputs, not a full map-load claim.
    let road = terrain_rules.semantics_for_land_type(1).unwrap();
    let mut terrain = test_grid(128, 128, |x, y| {
        let mut cell = test_flat_cell(x, y);
        cell.level = 4;
        cell.land_type = 1;
        cell.base_land_type = 1;
        cell.speed_costs = road.speed_costs.clone();
        cell.base_speed_costs = road.speed_costs.clone();
        cell
    });
    if input["droppod"].as_bool().unwrap_or(false) {
        // FootMissions inherits OriginalRim's sparse Anytown crop: y47..61,
        // x82..93; every other native table slot is NULL. Geometry corpus
        // anytown_geometry.json.gz payload e86df51f..1bb164 binds physical
        // XMP03T4.MAP 7a390de3..9e17e; this is not a whole-map load.
        // The House-edge origin therefore uses the unchanged Dummy level0,
        // while the transport waypoint's real crop cell retains level4.
        let allocated: Vec<_> = (47_u16..62)
            .flat_map(|y| (82_u16..94).map(move |x| (x, y)))
            .collect();
        terrain.test_set_native_allocated_cells(&allocated);
        assert_eq!(terrain.shared_cell_dummy().snapshot().level, 0);
    }
    let path = crate::sim::pathfinding::PathGrid::from_resolved_terrain(&terrain);
    install_fixture_path_grid(&mut sim.map.path_grid, Some(&path));
    sim.install_resolved_terrain_for_new_map(terrain);
    sim.session.set_map_width_for_test(80);
    sim.session.set_map_height_for_test(85);
    sim.session.set_binary_frame_for_test(1);
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    sim.set_playfield_bounds_for_test(Some(PlayfieldBounds::from_normalized_local_size(
        80, 5, 5, 70, 73,
    )));
    sim.set_playfield_size_height_for_test(Some(85));
    let country = sim.interner.intern("Americans");
    let owner = sim.interner.intern("Americans");
    let enemy = sim.interner.intern("ENEMY");
    let mut house = HouseState::new(owner, 0, Some(country), true, 0, 10);
    house.initialize_scenario_parameters(
        crate::map::houses::ScenarioHouseParameters {
            tech_level: 10,
            credits: 0,
            edge: input["edge"].as_i64().unwrap_or(0) as i32,
            ratio_team_aircraft: 75,
            ratio_team_infantry: 75,
            ratio_team_units: 75,
        },
        None,
        Some(&rules.general),
    );
    sim.houses.register(house);
    sim.houses
        .register(HouseState::new(enemy, 0, Some(country), true, 0, 10));
    sim.session
        .set_current_house_for_test(Some(if input["allied"].as_bool().unwrap_or(true) {
            owner
        } else {
            enemy
        }));
    let definitions_inputs = input["definitions"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(input));
    let mut definitions = "[TeamTypes]\n".to_string();
    for (index, definition) in definitions_inputs.iter().enumerate() {
        definitions.push_str(&format!(
            "{index}={}\n",
            definition["team_name"].as_str().unwrap_or("TT")
        ));
    }
    // Native INI keeps physical duplicate sections, rather than merging
    // their bodies. Emit each registry once before its definition sections.
    definitions.push_str("[ScriptTypes]\n");
    for index in 0..definitions_inputs.len() {
        definitions.push_str(&format!(
            "{index}={}\n",
            if definitions_inputs.len() == 1 {
                "S".to_string()
            } else {
                format!("S{index}")
            }
        ));
    }
    definitions.push_str("[TaskForces]\n");
    for index in 0..definitions_inputs.len() {
        definitions.push_str(&format!(
            "{index}={}\n",
            if definitions_inputs.len() == 1 {
                "F".to_string()
            } else {
                format!("F{index}")
            }
        ));
    }
    for (index, definition) in definitions_inputs.iter().enumerate() {
        let team_name = definition["team_name"].as_str().unwrap_or("TT");
        let script = if definitions_inputs.len() == 1 {
            "S".to_string()
        } else {
            format!("S{index}")
        };
        let task_force = if definitions_inputs.len() == 1 {
            "F".to_string()
        } else {
            format!("F{index}")
        };
        definitions.push_str(&format!(
            "[{team_name}]\nHouse=Americans\nScript={script}\nTaskForce={task_force}\nWaypoint=E\nVeteranLevel={}\nMax={}\n",
            definition["veteran"].as_i64().unwrap_or(1),
            definition["max"].as_i64().unwrap_or(-1)
        ));
        for (field, key) in [
            ("full", "Full"),
            ("transports_return_on_unload", "TransportsReturnOnUnload"),
            ("droppod", "Droppod"),
            ("use_transport_origin", "UseTransportOrigin"),
        ] {
            if let Some(value) = definition[field].as_bool() {
                definitions.push_str(&format!("{key}={}\n", if value { "yes" } else { "no" }));
            }
        }
        if let Some(letters) = definition["transport_waypoint_letters"].as_str() {
            definitions.push_str(&format!("TransportWaypoint={letters}\n"));
        }
        definitions.push_str(&format!("[{script}]\n"));
        if let Some(steps) = definition["script_steps"].as_array() {
            for (index, step) in steps.iter().enumerate() {
                definitions.push_str(&format!("{index}={},{}\n", int(&step[0]), int(&step[1])));
            }
        } else {
            definitions.push_str(&format!(
                "0={}\n",
                definition["script"].as_str().unwrap_or("3,4")
            ));
        }
        definitions.push_str(&format!("[{task_force}]\n"));
        for (index, entry) in definition["entries"].as_array().unwrap().iter().enumerate() {
            definitions.push_str(&format!(
                "{index}={},{}\n",
                int(&entry[1]),
                entry[0].as_str().unwrap()
            ));
        }
    }
    let registry = TeamAiIniRegistry::from_sources(
        &IniFile::from_str(&definitions),
        &IniFile::from_str(""),
        RulePolicy::stock_multiplayer(),
    );
    install_team_ai_registry(
        &mut sim.interner,
        &mut sim.team_script_vm,
        &mut sim.trigger_runtime,
        &registry,
        rules,
    );
    let mut waypoints = HashMap::from([(
        4,
        Waypoint {
            index: 4,
            rx: int(&input["origin"][0]) as u16,
            ry: int(&input["origin"][1]) as u16,
        },
    )]);
    if let Some(origin) = input["transport_origin"].as_array() {
        waypoints.insert(
            5,
            Waypoint {
                index: 5,
                rx: int(&origin[0]) as u16,
                ry: int(&origin[1]) as u16,
            },
        );
    }
    if let Some(origin) = input["override_cell"].as_array() {
        waypoints.insert(
            6,
            Waypoint {
                index: 6,
                rx: int(&origin[0]) as u16,
                ry: int(&origin[1]) as u16,
            },
        );
    }
    // Scenario installation replaces the whole waypoint table. The native
    // Droppod prior retains both requested and transport origins at once.
    sim.session.install_waypoints(&waypoints);
    assert_eq!(
        sim.session.waypoint_cell(4),
        Some((
            int(&input["origin"][0]) as i16,
            int(&input["origin"][1]) as i16
        )),
        "{input}: supplied native reinforcement waypoint"
    );
    sim
}

/// #4974: action 107 placed a Team whose only member is a Unit with a Jumpjet
/// locomotor and no `Speed=` (its type speed stays 0). The specific Foot
/// constructor still creates the instance (`0x007354CE..0x00735566`), so
/// 65EC30 can begin its Teleport piggyback and Move_To instead of panicking.
#[test]
fn chrono_reinforcement_places_a_zero_speed_jumpjet_unit() {
    use crate::rules::locomotor_type::LocomotorKind;

    let ini = IniFile::from_str(
        "[Countries]\n0=Americans\n[VehicleTypes]\n0=YANH\n\
         [YANH]\nStrength=100\nImage=MTNK\nMovementZone=Fly\n\
         Locomotor={92612C46-F71F-11d1-AC9F-006008055BB5}\n",
    );
    let rules = RuleSet::from_ini(&ini).unwrap();
    let terrain_rules = TerrainRules::from_ini(&ini);
    let input = serde_json::json!({"entries": [["YANH", 1]], "origin": [40, 20]});
    let mut sim = reinforcement_world(&rules, &terrain_rules, &input);
    let team_type = sim.interner.get("TT").unwrap();
    let (placed, _) = sim.spawn_chrono_team_reinforcements(
        team_type,
        4,
        &rules,
        None,
        &mut FrameEffects::default(),
    );
    assert!(placed, "65EC30 places the zero-speed Jumpjet Unit");
    let member = sim
        .entities()
        .values()
        .find(|entity| sim.interner.resolve(entity.type_ref()) == "YANH")
        .map(|entity| entity.stable_id())
        .expect("the placed member");
    let (speed, kind) = {
        let entity = sim.substrate.entities.get(member).unwrap();
        (
            sim.object_type(entity.type_ref(), &rules).unwrap().speed,
            entity
                .locomotor
                .as_ref()
                .map(|locomotor| locomotor.effective_kind()),
        )
    };
    assert_eq!(speed, 0);
    assert_eq!(
        kind,
        Some(LocomotorKind::Jumpjet),
        "the Foot keeps its constructed Jumpjet under the Teleport piggyback"
    );
}
