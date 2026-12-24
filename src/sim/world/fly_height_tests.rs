//! Native Fly height vectors exercised through the production cell transaction.

use super::lifecycle_tests::{insert_entity, install_common_raw_terrain};
use super::{PlacementEvidence, RevealOutcome, RevealPosition, RevealRequest, Simulation};
use crate::map::entities::EntityCategory;
use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
use crate::sim::movement::locomotor::LocomotorState;
use crate::sim::passenger::{PassengerCargo, PassengerRole};
use crate::sim::snapshot::GameSnapshot;
use crate::sim::world::sim_state_access::retain_process_state_for_load;
use crate::util::fixed_math::SimFixed;

fn fixture(row: &serde_json::Value) -> (Simulation, RuleSet) {
    let input = &row["input"];
    let integer = |name: &str, default: i32| input[name].as_i64().map_or(default, |v| v as i32);
    let flag = |name: &str| input[name].as_bool().unwrap_or(false);
    let text = format!(
        "[General]\nFlightLevel=1500\n[AircraftTypes]\n0=TEST\n\
         [TEST]\nStrength=100\nSpeed={}\nLandable={}\n\
         Locomotor={{4A582746-9839-11D1-B709-00A024DDAFD1}}\n\
         FlightLevel={}\nIsDropship={}\nCarryall={}\n\
         [BuildingTypes]\n0=PLAIN\n1=REPAIR\n2=HELIPAD\n\
         [PLAIN]\nStrength=100\n[REPAIR]\nStrength=100\nUnitRepair=yes\n\
         [HELIPAD]\nStrength=100\nHelipad=yes\n",
        integer("speed", 10),
        if input["landable"].as_bool().unwrap_or(true) {
            "yes"
        } else {
            "no"
        },
        integer("flight_level", -1),
        if flag("dropship") { "yes" } else { "no" },
        if flag("carryall") { "yes" } else { "no" },
    );
    // The corpora's rows share a few type settings; each is parsed once.
    let rules = crate::test_fixture::once_per_process(("fly height rules", text.clone()), || {
        Some(RuleSet::from_ini(&IniFile::from_str(&text)).unwrap())
    })
    .unwrap()
    .with_fresh_serial();
    let mut sim = Simulation::with_seed(0);
    install_common_raw_terrain(
        &mut sim,
        22,
        22,
        integer("level", 0) as u8,
        flag("bridge").then_some((10, 10)),
    );
    sim.map
        .resolved_terrain
        .as_mut()
        .unwrap()
        .cell_mut_for_test(10, 10)
        .unwrap()
        .slope_type = integer("slope", 0) as u8;
    assert_eq!(sim.substrate.allocate_stable_id(), 1);
    let category = if input["kind"] == "unit" {
        EntityCategory::Unit
    } else {
        EntityCategory::Aircraft
    };
    insert_entity(&mut sim, 1, category);
    sim.substrate.entities.get_mut(1).unwrap().locomotor = Some(LocomotorState::from_object_type(
        rules.object("TEST").unwrap(),
        0,
    ));
    assert!(matches!(
        sim.try_reveal_entity(
            1,
            RevealRequest {
                position: RevealPosition::new(
                    10,
                    10,
                    integer("level", 0) as u8,
                    None,
                    SimFixed::from_num(128),
                    SimFixed::from_num(128)
                ),
                placement: PlacementEvidence::MarkSucceeded,
                logic_eligible: true,
            }
        ),
        RevealOutcome::Revealed { .. }
    ));
    sim.remove_entity_occupancy(1);
    if flag("loaded") {
        assert_eq!(sim.substrate.allocate_stable_id(), 2);
        insert_entity(&mut sim, 2, EntityCategory::Infantry);
        sim.substrate
            .entities
            .get_mut(2)
            .unwrap()
            .set_passenger_role_for_test(PassengerRole::inside_for_test(1, false));
        let mut cargo = PassengerCargo::new(1, 0.0);
        cargo.board_forced_chain(&[(2, 1.0)]);
        sim.substrate
            .entities
            .get_mut(1)
            .unwrap()
            .set_passenger_role_for_test(PassengerRole::transport(cargo));
    }
    let entity = sim.substrate.entities.get_mut(1).unwrap();
    entity
        .position
        .set_exact_z_leptons_for_test(Some(integer("z", 0)));
    entity.set_on_bridge(flag("on_bridge"));
    entity.health.set_for_test(integer("health", 100));
    let loco = entity.locomotor.as_mut().unwrap();
    if flag("landing") {
        loco.begin_fly_landing();
    }
    loco.set_fly_target_height(integer("target", 0));
    // Process steps the height of a moving Fly only (`0x004CDA0B`); a null
    // destination keeps Horizontal_Step and the landing drift out of it.
    loco.fly_runtime_mut().unwrap().retain_destination(
        crate::sim::components::DriveCoord { x: 0, y: 0, z: 0 },
        None,
        || 0,
    );
    sim.add_entity_occupancy(1);
    (sim, rules)
}

fn takeoff_fixture(row: &serde_json::Value) -> (Simulation, RuleSet) {
    let input = &row["input"];
    let mut height_row = row.clone();
    height_row["input"]["target"] = input
        .get("target")
        .cloned()
        .unwrap_or(serde_json::json!(1500));
    let (mut sim, rules) = fixture(&height_row);
    let entity = sim.substrate.entities.get_mut(1).unwrap();
    let rot = input["rot"].as_i64().unwrap_or(5) as i32;
    let facing = |initial, destination| {
        let mut facing = crate::sim::movement::FacingClass::new(initial, rot);
        facing.snap(initial, 90);
        facing.set(destination, 90);
        facing
    };
    entity.body_facing = facing(0x4000, 0xC000);
    entity.barrel_facing = Some(facing(0x6000, 0x2000));
    let loco = entity.locomotor.as_mut().unwrap();
    *loco.fly_runtime_mut().unwrap() = serde_json::from_value(serde_json::json!({
        "target_height": input["target"].as_i64().unwrap_or(1500),
        "taking_off": input["taking_off"].as_bool().unwrap_or(true),
        "landing": input["landing"].as_bool().unwrap_or(false),
        "destination": input.get("destination").cloned().unwrap_or(serde_json::json!([3456,2688,0])),
        "cruise_mode": input["mode"].as_bool().unwrap_or(false),
        "moving": input["moving"].as_bool().unwrap_or(false),
    })).unwrap();
    loco.fly_runtime_mut()
        .unwrap()
        .set_target_speed_for_test(SimFixed::lit("0.25"));
    sim.session.set_binary_frame_for_test(100);
    (sim, rules)
}

#[test]
fn fly_nonlandable_production_tick_replaces_landing_target_and_restores() {
    // A landing Fly still holds its move (`+0x34`): Process steps its height.
    let row = serde_json::json!({"input": {
        "z":900, "target":0, "taking_off":false, "landing":true,
        "landable":false, "flight_level":40000, "moving":true,
    }});
    let (mut sim, rules) = takeoff_fixture(&row);
    Simulation::submit_entity_display(
        &sim.interner,
        &mut sim.substrate,
        &sim.map.resolved_terrain,
        1,
        &rules,
        None,
    );
    sim.tick_air_movement_with_cell_lists_one(
        1,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    )
    .unwrap();
    let entity = sim.substrate.entities.get(1).unwrap();
    assert_eq!(
        entity.position.exact_z_leptons(),
        Some(855),
        "movement precedes phase override"
    );
    let state = entity.locomotor.as_ref().unwrap().fly_runtime().unwrap();
    assert!(state.cruise_mode());
    assert!(!state.has_phase_callback());
    assert_eq!(state.target_height(), 40000);
    let bytes = GameSnapshot::save(&sim, 0, 0, "Non-Landable Fly continuation", 0);
    let mut restored = GameSnapshot::load(&bytes).unwrap().sim;
    retain_process_state_for_load(
        &mut restored.substrate.raw_cell_occupation,
        &mut restored.session,
        &mut restored.main_rng,
        &mut restored.mapgen_rng,
        &mut restored.map.resolved_terrain,
        &mut restored.map.shared_cell_dummy,
        crate::sim::world::SnapshotProcessState::Live(&sim),
    );
    restored.map.resolved_terrain = sim.map.resolved_terrain.clone();
    restored.restore_after_snapshot_load().unwrap();
    assert_eq!(restored.state_hash(), sim.state_hash());
    for frame in 101..105 {
        for instance in [&mut sim, &mut restored] {
            instance.session.set_binary_frame_for_test(frame);
            instance
                .tick_air_movement_with_cell_lists_one(
                    1,
                    &rules,
                    None,
                    &mut crate::sim::world::FrameEffects::default(),
                )
                .unwrap();
            assert_eq!(
                instance
                    .substrate
                    .entities
                    .get(1)
                    .unwrap()
                    .position
                    .exact_z_leptons(),
                Some(855 + (frame as i32 - 100) * 20)
            );
        }
        assert_eq!(restored.state_hash(), sim.state_hash(), "frame{frame}");
    }
}

#[test]
fn fly_production_tick_uses_primary_current_and_continues_after_restore() {
    // No destination: Horizontal_Step would turn Primary toward one once the
    // callback clears the takeoff (`0x004CCBE9`).
    let row = serde_json::json!({"input":{"z":900, "destination":[0, 0, 0]}});
    let (mut sim, rules) = takeoff_fixture(&row);
    // Tick remains stationary so the native phase evidence applies at z900.
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .locomotor
        .as_mut()
        .unwrap()
        .set_fly_target_height(900);
    let primary = sim.substrate.entities.get(1).unwrap().body_facing;
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    let bytes = GameSnapshot::save(&sim, 0, 0, "Fly takeoff continuation", 0);
    let mut restored = GameSnapshot::load(&bytes).unwrap().sim;
    retain_process_state_for_load(
        &mut restored.substrate.raw_cell_occupation,
        &mut restored.session,
        &mut restored.main_rng,
        &mut restored.mapgen_rng,
        &mut restored.map.resolved_terrain,
        &mut restored.map.shared_cell_dummy,
        crate::sim::world::SnapshotProcessState::Live(&sim),
    );
    restored.map.resolved_terrain = sim.map.resolved_terrain.clone();
    restored.restore_after_snapshot_load().unwrap();
    for frame in 100..104 {
        for instance in [&mut sim, &mut restored] {
            instance.session.set_binary_frame_for_test(frame);
            instance
                .tick_air_movement_with_cell_lists_one(
                    1,
                    &rules,
                    None,
                    &mut crate::sim::world::FrameEffects::default(),
                )
                .unwrap();
            let entity = instance.substrate.entities.get(1).unwrap();
            assert_eq!(
                entity.body_facing, primary,
                "callback copies Primary destination to Secondary"
            );
            assert_eq!(
                entity.barrel_facing.unwrap().destination(),
                primary.destination()
            );
            assert!(
                !entity
                    .locomotor
                    .as_ref()
                    .unwrap()
                    .fly_runtime()
                    .unwrap()
                    .has_phase_callback()
            );
        }
        assert_eq!(restored.state_hash(), sim.state_hash(), "frame{frame}");
    }
}
