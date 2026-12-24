//! Display and layer tests: production air wrappers, Fly cross-level moves,
//! display lifecycle across save and restore, jumpjet layer queries and the
//! cell tracking of missiles and barrel elevation at unlimbo.

use super::*;
use crate::sim::movement::foot_navigation_coordinate;
use crate::sim::world::display_registry::entity_display_layer;
use crate::sim::world::display_registry::ground_draw_order;
use crate::sim::world::sim_state_access::retain_process_state_for_load;

#[test]
fn production_air_wrapper_keeps_fly_exact_producer_and_reads_live_dummy() {
    let mut sim = Simulation::new();
    sim.map.resolved_terrain = Some(ResolvedTerrainGrid::from_cells(1, 1, Vec::new()));
    sim.map
        .resolved_terrain
        .as_ref()
        .unwrap()
        .test_set_dummy_cell_level_slope(3, 1);
    install_fly_aircraft(&mut sim, 1, SimFixed::from_num(125));
    let e = sim.substrate.entities.get_mut(1).unwrap();
    e.position.set_sub_x_for_test(SimFixed::from_num(64));
    e.position.set_sub_y_for_test(SimFixed::from_num(192));
    e.position.set_z_for_test(99);
    e.position.set_exact_z_leptons_for_test(Some(731));
    e.set_on_bridge(true);
    let xy = crate::sim::movement::ground_pose::position_world_xy(&e.position);
    let ground = crate::util::lepton::ground_height_leptons(3, 1, xy[0], xy[1]).unwrap();
    // Keep the physical height steady despite the stale controller cache.
    e.locomotor
        .as_mut()
        .unwrap()
        .set_fly_target_height(731 - ground - 416);
    sim.tick_air_movement_with_cell_lists_one(
        1,
        crate::rules::ruleset::RuleSet::empty_for_test(),
        None,
        &mut crate::sim::world::FrameEffects::default(),
    )
    .unwrap();
    let e = sim.substrate.entities.get(1).unwrap();
    assert_eq!(e.position.exact_z_leptons(), Some(731));
    assert_eq!(
        foot_navigation_coordinate(
            &sim.substrate.entities,
            sim.map.resolved_terrain.as_ref(),
            1
        )
        .unwrap()
        .z,
        731
    );
    let dummy = sim
        .map
        .resolved_terrain
        .as_ref()
        .unwrap()
        .shared_cell_dummy()
        .snapshot();
    assert_eq!(dummy.level, 3);
    assert_eq!(dummy.slope_type, 1);
}

#[test]
fn fly_cross_level_move_lands_on_destination_surface_after_restore() {
    use crate::util::fixed_math::{SIM_ONE, SIM_ZERO};

    // Fly4CDD07/4CDD1A: XY integration precedes physical-height feedback.
    // Speed 100 is the 255-lepton cap (`0x0071465F`), one cell in a frame.
    let rules =
        crate::rules::ruleset::RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
            "[AircraftTypes]\n0=TEST\n[TEST]\nSpeed=100\nLandable=yes\n\
             Locomotor={4A582746-9839-11D1-B709-00A024DDAFD1}\n",
        ))
        .unwrap();
    for (origin_level, destination_level) in [(0, 2), (2, 0)] {
        let mut sim = Simulation::with_seed(0);
        assert_eq!(sim.substrate.allocate_stable_id(), 1);
        install_common_raw_terrain(&mut sim, 8, 8, origin_level, None);
        sim.map
            .resolved_terrain
            .as_mut()
            .unwrap()
            .cell_mut_for_test(2, 2)
            .unwrap()
            .level = destination_level;
        install_fly_aircraft(&mut sim, 1, SimFixed::from_num(600));
        assert!(matches!(
            sim.try_reveal_entity(1, common_raw_request(2, 3, origin_level, 128, 128)),
            RevealOutcome::Revealed { .. }
        ));
        let origin_z = i32::from(origin_level) * 104 + 600;
        let destination_ground = i32::from(destination_level) * 104;
        let entity = sim.substrate.entities.get_mut(1).unwrap();
        entity.position.set_exact_z_leptons_for_test(Some(origin_z));
        entity.body_facing.snap(0x0000, 0);
        let loco = entity.locomotor.as_mut().unwrap();
        loco.set_fly_target_height(600);

        let fly = loco.fly_runtime_mut().unwrap();
        fly.set_current_speed_for_test(SIM_ONE);
        fly.set_target_speed_for_test(SIM_ONE);
        let cells = sim
            .map
            .resolved_terrain
            .as_ref()
            .map(crate::map::resolved_terrain::NativeCellQuery::canonical);
        let coordinate = crate::sim::movement::target_cell_coord(2, 2, cells.as_ref());
        assert!(Simulation::move_air_coordinate(
            &mut sim.interner,
            &sim.session,
            &mut sim.substrate,
            &mut sim.sound_events,
            &sim.map.resolved_terrain,
            1,
            coordinate,
            None,
            &rules
        ));
        sim.tick_air_movement_with_cell_lists_one(
            1,
            &rules,
            None,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .unwrap();
        let entity = sim.substrate.entities.get_mut(1).unwrap();
        assert_eq!((entity.position.rx(), entity.position.ry()), (2, 2));
        let moved_z = entity.position.exact_z_leptons().unwrap();
        // Crossing itself does not add the ground delta. Only one bounded
        // vertical rate step adjusts the physical coordinate.
        assert!((moved_z - origin_z).abs() <= 21);
        assert_ne!(moved_z, origin_z);
        assert_eq!(
            crate::sim::movement::air_movement::current_fly_height(
                entity,
                sim.map.resolved_terrain.as_ref()
            ),
            moved_z - destination_ground,
        );
        // Stopped over its destination's cell, as the arrival leaves it, the
        // Fly lands there (`0x004CE3C0`'s Begin_Landing).
        let loco = entity.locomotor.as_mut().unwrap();
        let fly = loco.fly_runtime_mut().unwrap();
        fly.set_current_speed_for_test(SIM_ZERO);
        fly.set_target_speed_for_test(SIM_ZERO);
        loco.begin_fly_landing();
        loco.set_fly_target_height(0);

        let map_terrain = sim.map.resolved_terrain.as_ref().unwrap().clone();
        // In-scenario load reconstructs Scenario RNG from Seed0.
        sim.scenario_rng = crate::sim::rng::SimRng::new(0);
        let bytes = GameSnapshot::save(&sim, 0, 0, "Fly terrain landing", 0);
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
        restored.map.resolved_terrain = Some(map_terrain);
        restored.restore_after_snapshot_load().unwrap();
        assert_eq!(restored.state_hash(), sim.state_hash());
        let mut landed = false;
        for frame in 1..80 {
            for instance in [&mut sim, &mut restored] {
                instance.session.set_tick_for_test(frame);
                instance.session.set_binary_frame_for_test(frame as u32);
                instance
                    .tick_air_movement_with_cell_lists_one(
                        1,
                        &rules,
                        None,
                        &mut crate::sim::world::FrameEffects::default(),
                    )
                    .unwrap();
            }
            assert_eq!(restored.state_hash(), sim.state_hash());
            let entity = sim.substrate.entities.get(1).unwrap();
            let height = crate::sim::movement::air_movement::current_fly_height(
                entity,
                sim.map.resolved_terrain.as_ref(),
            );
            if entity.locomotor.as_ref().unwrap().air_phase(height) == AirMovePhase::Landed {
                assert_eq!(entity.position.exact_z_leptons(), Some(destination_ground));
                assert_eq!(
                    foot_navigation_coordinate(
                        &sim.substrate.entities,
                        sim.map.resolved_terrain.as_ref(),
                        1
                    )
                    .unwrap()
                    .z,
                    destination_ground
                );
                landed = true;
                break;
            }
        }
        assert!(landed, "Fly must finish its actual descent");
    }
}

#[test]
fn pre_logic_save_observes_input_and_unsorted_ground_before_first_tick() {
    use super::{FrameEffects, TickLane, display_layers::DisplayLayer};
    use crate::sim::command::{Command, CommandEnvelope};

    let mut sim = Simulation::new();
    let owner = sim.interner.intern("Player");
    sim.houses
        .register(HouseState::new(owner, 0, None, true, 0, 10));
    for id in 1..=4 {
        insert_entity(&mut sim, id, EntityCategory::Unit);
        assert!(matches!(
            sim.try_reveal_entity(id, common_raw_request(2 + id as u16, 3, 0, 128, 128)),
            RevealOutcome::Revealed { .. }
        ));
    }
    assert_eq!(
        sim.substrate.display.members(DisplayLayer::GROUND),
        [1, 2, 3, 4]
    );
    for id in 1..=4 {
        sim.remove_entity_occupancy(id);
        sim.substrate
            .entities
            .get_mut(id)
            .unwrap()
            .position
            .set_rx_for_test(7 - id as u16);
        sim.add_entity_occupancy(id);
    }
    let mut runtime = crate::sim::runtime::SimRuntime::from_simulation(sim);
    let saved = std::cell::RefCell::new(None);
    let mut save = |sim: &Simulation| {
        *saved.borrow_mut() = Some(GameSnapshot::save_validated(sim, 0, 0, "initial", 0));
    };
    runtime
        .advance_frame(
            &[CommandEnvelope::new(
                owner,
                1,
                Command::SetGameSpeed { speed: 2 },
            )],
            67,
            TickLane::Ordinary,
            &mut FrameEffects::default().with_before_logic(&mut save),
        )
        .unwrap();
    let loaded = GameSnapshot::load(&saved.into_inner().expect("reached pre-Logic save")).unwrap();
    assert_eq!(loaded.sim.session().tick(), 0);
    assert_eq!(loaded.sim.session().game_options().game_speed, 2);
    // The simulation no longer sorts Ground before Logic
    // (`DisplayLayers::submit`): the moved members keep their places.
    assert_eq!(
        loaded.sim.substrate.display.members(DisplayLayer::GROUND),
        [1, 2, 3, 4]
    );
    assert_eq!(runtime.simulation.session().tick(), 1);
}

#[test]
fn display_lifecycle_is_independent_of_logic_and_survives_production_save() {
    use super::display_layers::DisplayLayer;
    let mut sim = Simulation::new();
    for _ in 0..4 {
        let id = sim.substrate.allocate_stable_id();
        insert_entity(&mut sim, id, EntityCategory::Unit);
        let mut req = common_raw_request(2 + id as u16, 3, 0, 128, 128);
        req.logic_eligible = id != 2;
        assert!(matches!(
            sim.try_reveal_entity(id, req),
            RevealOutcome::Revealed { .. }
        ));
    }
    assert_eq!(sim.substrate.logic.as_slice(), [1, 3, 4]);
    assert_eq!(
        sim.substrate.display.members(DisplayLayer::GROUND),
        [1, 2, 3, 4]
    );
    // Coordinates change without resubmitting: the simulation's Ground
    // keeps its members where they are, and only the draw order follows
    // the keys (`Simulation::ground_draw_order`).
    for id in 1..=4 {
        sim.substrate
            .entities
            .get_mut(id)
            .unwrap()
            .position
            .set_rx_for_test(7 - id as u16);
    }
    assert_eq!(
        sim.substrate.display.members(DisplayLayer::GROUND),
        [1, 2, 3, 4]
    );
    assert_eq!(
        ground_draw_order(
            &sim.substrate.display,
            &sim.substrate.entities,
            &sim.substrate.anims,
            &sim.substrate.particle_systems,
            &sim.interner,
            &sim.terrain_objects,
            None
        ),
        [4, 3, 2, 1]
    );
    let bytes = GameSnapshot::save(&sim, 0, 0, "display-order", 0);
    let mut restored = GameSnapshot::load(&bytes).unwrap().sim;
    restored.restore_after_snapshot_load().unwrap();
    assert_eq!(
        restored.substrate.display.members(DisplayLayer::GROUND),
        [1, 2, 3, 4]
    );
    let hash = restored.state_hash();
    // A removal swaps the last member into the hole.
    restored.object_conceal(2);
    assert_eq!(
        restored.substrate.display.members(DisplayLayer::GROUND),
        [1, 4, 3]
    );
    assert_eq!(restored.substrate.logic.as_slice(), [1, 3, 4]);
    assert_ne!(hash, restored.state_hash());
    restored
        .substrate
        .display
        .submit(999, Some(DisplayLayer::TOP));
    assert!(matches!(
        restored.restore_after_snapshot_load(),
        Err(SnapshotRestoreError::MissingDisplayIdentity { object_id: 999 })
    ));
}

#[test]
fn jumpjet_process_compares_live_layer_queries_not_cached_registration() {
    use super::display_layers::DisplayLayer;
    let mut sim = Simulation::new();
    let id = sim.substrate.allocate_stable_id();
    insert_entity(&mut sim, id, EntityCategory::Unit);
    sim.substrate.entities.get_mut(id).unwrap().locomotor =
        Some(LocomotorState::for_test_kind(LocomotorKind::Jumpjet));
    sim.try_reveal_entity(id, common_raw_request(3, 3, 0, 128, 128));
    // Explicit stale display cache witness. Native compares its two +74
    // queries and leaves this history alone while the Process answer is stable.
    sim.substrate.display.submit(id, Some(DisplayLayer::TOP));
    sim.tick_air_movement_with_cell_lists_one(
        id,
        crate::rules::ruleset::RuleSet::empty_for_test(),
        None,
        &mut crate::sim::world::FrameEffects::default(),
    )
    .unwrap();
    assert_eq!(sim.substrate.display.layer_of(id), Some(DisplayLayer::TOP));

    // A real changed query re-submits even if cached membership is absent.
    sim.substrate.display.remove(id);
    let before = entity_display_layer(
        &sim.substrate.entities,
        &sim.interner,
        sim.map.resolved_terrain.as_ref(),
        id,
        crate::rules::ruleset::RuleSet::empty_for_test(),
    )
    .unwrap();
    // GetHeight reads the coordinate Z Jumpjet flight writes.
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .position
        .set_exact_z_leptons_for_test(Some(600));
    Simulation::complete_jumpjet_display_process(
        &sim.interner,
        &mut sim.substrate,
        &sim.map.resolved_terrain,
        id,
        before,
        crate::rules::ruleset::RuleSet::empty_for_test(),
    );
    assert_eq!(sim.substrate.display.layer_of(id), Some(DisplayLayer::TOP));
    // The native tail's alive gate prevents another submission after death.
    let before = entity_display_layer(
        &sim.substrate.entities,
        &sim.interner,
        sim.map.resolved_terrain.as_ref(),
        id,
        crate::rules::ruleset::RuleSet::empty_for_test(),
    )
    .unwrap();
    let entity = sim.substrate.entities.get_mut(id).unwrap();
    entity.lifecycle.set_object_alive_for_test(false);
    entity.position.set_exact_z_leptons_for_test(Some(0));
    Simulation::complete_jumpjet_display_process(
        &sim.interner,
        &mut sim.substrate,
        &sim.map.resolved_terrain,
        id,
        before,
        crate::rules::ruleset::RuleSet::empty_for_test(),
    );
    assert_eq!(sim.substrate.display.layer_of(id), Some(DisplayLayer::TOP));
}

/// Fly's phase tail (4CD4DE) resubmits Display after callbacks that may have
/// UnInit an owner (landing retry's C4 receiver). Mark5F5850 refuses the
/// Limbo owner; store removal expires the Display registration so no later
/// Ground walk meets a removed identity.
#[test]
fn display_registration_expires_with_a_resubmitted_uninit_owner() {
    use super::display_layers::DisplayLayer;
    let mut sim = Simulation::new();
    let id = sim.substrate.allocate_stable_id();
    insert_entity(&mut sim, id, EntityCategory::Unit);
    sim.try_reveal_entity(id, common_raw_request(3, 3, 0, 128, 128));
    sim.uninit(id);
    assert!(sim.substrate.entities.get(id).unwrap().lifecycle.in_limbo());
    Simulation::submit_entity_display(
        &sim.interner,
        &mut sim.substrate,
        &sim.map.resolved_terrain,
        id,
        crate::rules::ruleset::RuleSet::empty_for_test(),
        None,
    );
    assert_eq!(
        sim.substrate.display.layer_of(id),
        Some(DisplayLayer::GROUND)
    );
    sim.process_pending_delete();
    assert!(!sim.substrate.entities.contains(id));
    assert_eq!(sim.substrate.display.layer_of(id), None);
    assert_eq!(
        ground_draw_order(
            &sim.substrate.display,
            &sim.substrate.entities,
            &sim.substrate.anims,
            &sim.substrate.particle_systems,
            &sim.interner,
            &sim.terrain_objects,
            None
        ),
        Vec::<u64>::new()
    );
}
