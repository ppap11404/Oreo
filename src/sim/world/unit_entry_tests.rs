use super::*;
use crate::sim::house_diplomacy::install_house_alliances;
use crate::sim::movement::infantry_entry::InfantryEntryArgs;
use crate::sim::movement::locomotor::LocomotorState;
use crate::sim::occupancy::CellListInsertion;
/// A closed gate's House asks about the mover (`IsAlliedWith @ 0x004F9A50`,
/// `0x0073F6F5..0x0073F702`). A gate whose House allies the mover one way
/// makes it wait (3, as for an own gate); the mover's one-way alliance alone
/// leaves the gate hostile, which refuses an unarmed mover (7). The codes are
/// the oracle's own-gate and enemy-gate rows in `unit_entry.json`.
#[test]
fn a_closed_gate_asks_its_own_house_about_the_mover() {
    use crate::map::houses::HouseAllianceMap;
    use crate::sim::house_diplomacy::HouseAllianceAdmission;

    let (mut sim, rules, _registry) = crate::sim::world::entry_test_fixture::fixture_with_rules(
        "[VehicleTypes]\n0=MOVER\n[BuildingTypes]\n1=GATE\n\
         [MOVER]\nSpeedType=Track\n[GATE]\nFoundation=1x1\nGate=yes\n",
    );
    sim.session.set_binary_frame_for_test(100);
    let mut mover = GameEntity::test_default(90, "MOVER", "Americans", 10, 10);
    mover.set_owner_for_test(sim.intern("Americans"));
    mover.set_type_ref_for_test(sim.intern("MOVER"));
    mover.set_category_for_test(EntityCategory::Unit);
    mover.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Drive));
    sim.substrate.entities.insert(mover);
    sim.substrate
        .mission_assign_exact(90, crate::sim::mission::MissionId::from_raw(5), 100)
        .unwrap();
    let mut gate = GameEntity::test_default(91, "GATE", "Russians", 11, 10);
    gate.set_owner_for_test(sim.intern("Russians"));
    gate.set_type_ref_for_test(sim.intern("GATE"));
    gate.set_category_for_test(EntityCategory::Structure);
    gate.building.building_gate = Some(Default::default());
    sim.substrate.entities.insert(gate);
    sim.substrate.occupancy.add(
        11,
        10,
        91,
        MovementLayer::Ground,
        None,
        CellListInsertion::AppendBuilding,
    );
    let cell = sim
        .map
        .resolved_terrain
        .as_ref()
        .unwrap()
        .native_cell_identity((11, 10));
    let classify = |sim: &Simulation| {
        let live = EntryReadContext {
            playfield_bounds: sim.playfield_bounds(),
            object_placement_scope_depth: sim.object_placement_scope_depth(),
            occupancy: &sim.substrate.occupancy,
            raw_occupation: &sim.substrate.raw_cell_occupation,
            entities: &sim.substrate.entities,
            interner: &sim.interner,
            terrain_objects: &sim.terrain_objects,
            session: &sim.session,
            debug_tools: &sim.debug_tools,
            fog: &sim.fog,
            alliances: &sim.house_alliances,
            teams: &sim.team_script_vm,
            houses: &sim.houses,
            terrain: sim.map.resolved_terrain.as_ref(),
            overlays: sim.map.overlay_grid.as_ref(),
            ares_firestorm: &sim.ares_firestorm,
            rules: &rules,
            facts: None,
        };
        let args = InfantryEntryArgs {
            direction: -1,
            height: -1,
            previous_cell: None,
        };
        classify_entry(&live, CellObjectMember::Entity(90), cell, args)
    };
    let one_way = |asker: &str, other: &str| {
        HouseAllianceAdmission::Admitted(HouseAllianceMap::from([(
            asker.to_ascii_uppercase(),
            [other.to_ascii_uppercase()].into(),
        )]))
    };
    install_house_alliances(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &sim.interner,
        &mut sim.terrain_objects,
        &sim.session,
        &mut sim.fog,
        &mut sim.house_alliances,
        &mut sim.houses,
        &mut sim.reveal_viewers,
        &sim.map.path_grid,
        &sim.map.resolved_terrain,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        one_way("Russians", "Americans"),
        &rules,
    );
    assert_eq!(classify(&sim), Ok(3));
    install_house_alliances(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &sim.interner,
        &mut sim.terrain_objects,
        &sim.session,
        &mut sim.fog,
        &mut sim.house_alliances,
        &mut sim.houses,
        &mut sim.reveal_viewers,
        &sim.map.path_grid,
        &sim.map.resolved_terrain,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        one_way("Americans", "Russians"),
        &rules,
    );
    assert_eq!(classify(&sim), Ok(7));
}

/// An unarmed `IsTrain=` Unit answers 5 where an unarmed Unit answers 7, both
/// over an enemy infantryman in the cell's list, which the walk refuses only
/// for a non-train (`0x0073FB71..0x0073FB90`) and otherwise raises to 5
/// (`0x0073FBE3`), and over an enemy's raw infantry bit with no object, which
/// the tail answers after its Crusher test (`0x0073FC91`). No retail type sets
/// `IsTrain=`.
#[test]
fn an_unarmed_train_answers_five_where_an_unarmed_unit_answers_seven() {
    for (train, expected) in [("no", 7), ("yes", 5)] {
        for listed in [false, true] {
            let (mut sim, rules, _registry) =
                crate::sim::world::entry_test_fixture::fixture_with_rules(&format!(
                    "[VehicleTypes]\n0=MOVER\n[MOVER]\nSpeedType=Track\nIsTrain={train}\n"
                ));
            sim.session.set_binary_frame_for_test(100);
            let mut mover = GameEntity::test_default(90, "MOVER", "Americans", 10, 10);
            mover.set_owner_for_test(sim.intern("Americans"));
            mover.set_type_ref_for_test(sim.intern("MOVER"));
            mover.set_category_for_test(EntityCategory::Unit);
            mover.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Drive));
            sim.substrate.entities.insert(mover);
            sim.substrate
                .mission_assign_exact(90, crate::sim::mission::MissionId::from_raw(5), 100)
                .unwrap();
            let enemy = sim.intern("Russians");
            if listed {
                let mut infantry = GameEntity::test_default(91, "ENGINEER", "Russians", 11, 10);
                infantry.set_owner_for_test(enemy);
                infantry.set_type_ref_for_test(sim.intern("ENGINEER"));
                infantry.set_category_for_test(EntityCategory::Infantry);
                sim.substrate.entities.insert(infantry);
                sim.substrate.occupancy.add(
                    11,
                    10,
                    91,
                    MovementLayer::Ground,
                    None,
                    CellListInsertion::AppendBuilding,
                );
            } else {
                sim.substrate
                    .raw_cell_occupation
                    .mark_ground_infantry(11, 10, 0x04, enemy);
            }
            let cell = sim
                .map
                .resolved_terrain
                .as_ref()
                .unwrap()
                .native_cell_identity((11, 10));
            // A path batch's kept facts walk the infantryman's list too.
            let kept =
                EntryFacts::fitted(&sim.substrate.entities, sim.map.resolved_terrain.as_ref());
            for facts in [None, Some(&kept)] {
                let live = EntryReadContext {
                    playfield_bounds: sim.playfield_bounds(),
                    object_placement_scope_depth: sim.object_placement_scope_depth(),
                    occupancy: &sim.substrate.occupancy,
                    raw_occupation: &sim.substrate.raw_cell_occupation,
                    entities: &sim.substrate.entities,
                    interner: &sim.interner,
                    terrain_objects: &sim.terrain_objects,
                    session: &sim.session,
                    debug_tools: &sim.debug_tools,
                    fog: &sim.fog,
                    alliances: &sim.house_alliances,
                    teams: &sim.team_script_vm,
                    houses: &sim.houses,
                    terrain: sim.map.resolved_terrain.as_ref(),
                    overlays: sim.map.overlay_grid.as_ref(),
                    ares_firestorm: &sim.ares_firestorm,
                    rules: &rules,
                    facts,
                };
                let args = InfantryEntryArgs {
                    direction: -1,
                    height: -1,
                    previous_cell: None,
                };
                assert_eq!(
                    classify_entry(&live, CellObjectMember::Entity(90), cell, args),
                    Ok(expected),
                    "IsTrain={train}, listed={listed}, kept={}",
                    facts.is_some()
                );
            }
        }
    }
}

fn row_entry_input(
    branch: VehicleBuildingEntryBranch,
    candidate_x: u16,
) -> LiveVehicleBuildingEntry {
    LiveVehicleBuildingEntry {
        branch,
        checked_building_id: 100,
        candidate_building_id: Some(100),
        candidate_x,
        building_origin_x: 10,
        number_impassable_rows: 1,
        is_unit_repair: false,
        is_bunker: false,
        bunker_occupied: false,
    }
}

/// The live vehicle-building entry decision: a contacted mover skips the
/// east columns but keeps the west, an empty bunker skips where an occupied
/// one blocks, and the row skip needs the same candidate building and a rows
/// value.
#[test]
fn live_vehicle_building_entry_rows_contact_and_bunker_occupancy() {
    let contacted = VehicleBuildingEntryBranch::RadioContact {
        mover_has_contact: true,
    };
    assert_eq!(
        decide_live_vehicle_building_entry(row_entry_input(contacted, 10,)),
        BuildingOccupantEntryDecision::KeepBlocker
    );
    assert_eq!(
        decide_live_vehicle_building_entry(row_entry_input(contacted, 11,)),
        BuildingOccupantEntryDecision::SkipBlocker
    );
    assert_eq!(
        decide_live_vehicle_building_entry(row_entry_input(
            VehicleBuildingEntryBranch::RadioContact {
                mover_has_contact: false,
            },
            11,
        )),
        BuildingOccupantEntryDecision::KeepBlocker
    );

    let mut empty = row_entry_input(VehicleBuildingEntryBranch::UnitRepairOrBunker, 10);
    empty.number_impassable_rows = 0;
    empty.is_bunker = true;

    assert_eq!(
        decide_live_vehicle_building_entry(empty),
        BuildingOccupantEntryDecision::SkipBlocker
    );

    let occupied = LiveVehicleBuildingEntry {
        bunker_occupied: true,
        ..empty
    };
    assert_eq!(
        decide_live_vehicle_building_entry(occupied),
        BuildingOccupantEntryDecision::KeepBlocker
    );

    let mut other_building = row_entry_input(VehicleBuildingEntryBranch::UnitRepairOrBunker, 11);
    other_building.is_unit_repair = true;
    other_building.candidate_building_id = Some(200);
    assert_eq!(
        decide_live_vehicle_building_entry(other_building),
        BuildingOccupantEntryDecision::KeepBlocker
    );

    assert_eq!(
        decide_live_vehicle_building_entry(LiveVehicleBuildingEntry {
            branch: VehicleBuildingEntryBranch::RadioContact {
                mover_has_contact: true
            },
            ..other_building
        }),
        BuildingOccupantEntryDecision::SkipBlocker,
        "73F5A2 consumes false458A00 as skip even for a different first Building"
    );
    let no_rows = LiveVehicleBuildingEntry {
        candidate_building_id: Some(100),
        number_impassable_rows: -1,
        ..other_building
    };
    assert_eq!(
        decide_live_vehicle_building_entry(no_rows),
        BuildingOccupantEntryDecision::KeepBlocker
    );
}
