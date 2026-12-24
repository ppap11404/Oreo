//! Rust production-route regressions for the instance lifetime documented in
//! `locomotor_owner`. These supplied states do not certify native command or
//! warp behavior beyond the constructor/transfer/reuse boundaries cited there.

use super::*;
use crate::map::entities::EntityCategory;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::Health;
use crate::sim::components::DriveCoord;
use crate::sim::movement::DriveLocomotionRuntime;
use crate::sim::movement::locomotor::LocomotorState;
use crate::sim::movement::track_host::force_track;
use crate::sim::movement::track_process::TrackFamily;
use crate::sim::world::Simulation;
use crate::util::fixed_math::SimFixed;
fn fixture() -> (Simulation, RuleSet) {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=CMIN\n[CMIN]\nStrength=400\nSpeed=4\n\
         Harvester=yes\nTeleporter=yes\nMovementZone=Normal\n\
         Locomotor={4A582747-9839-11d1-B709-00A024DDAFD1}\n\
         [BuildingTypes]\n0=GAREFN\n[GAREFN]\nStrength=900\nDockUnload=yes\n",
    ))
    .expect("CMIN fixture rules");
    let mut sim = Simulation::new();
    let owner = sim.interner.intern("Americans");
    let type_id = sim.interner.intern("CMIN");
    let mut entity = GameEntity::new_at_frame_zero_for_test(
        1,
        8,
        8,
        0,
        0,
        owner,
        Health::new(400),
        type_id,
        EntityCategory::Unit,
        0,
        5,
        true,
    );
    entity.locomotor = Some(LocomotorState::from_object_type(
        rules.object("CMIN").expect("CMIN type"),
        0,
    ));
    entity.lifecycle.set_in_limbo_for_test(false);
    sim.substrate.entities.insert(entity);
    (sim, rules)
}

fn replay_fixture() -> crate::sim::components::FootPathQueue {
    crate::sim::components::FootPathQueue::for_test(vec![2, 8, 7], 1, Some((-17, 301)))
}

fn supply_drive_state(entity: &mut GameEntity) {
    entity.navigation.set_path_replay_for_test(replay_fixture());
    entity.foot_speed.set_speed_fraction(SimFixed::lit("0.5"));
    assert!(
        entity
            .locomotor
            .as_mut()
            .unwrap()
            .install_drive_state_for_test(Some(
                DriveLocomotionRuntime::default()
                    // Is_Moving compares exact XY only. Retained Z deliberately differs
                    // from the owner's height, so retirement cannot depend on full XYZ.
                    .with_head_to_for_test(Some(DriveCoord::cell(8, 8, 731)))
                    .with_track_for_test({
                        let mut value = crate::sim::components::TrackProgress::default();
                        value.set_turn_index(1);
                        value.set_cursor(3);
                        value.set_residual(971);
                        value
                    })
            ))
    );
}

fn activate_drive(entity: &mut GameEntity) {
    assert!(begin_drive_for_teleporter(entity, 19));
    supply_drive_state(entity);
}

fn assert_retired(entity: &GameEntity) {
    let locomotor = entity.locomotor.as_ref().expect("restored locomotor");
    assert_eq!(locomotor.active_kind(), LocomotorKind::Teleport);
    assert!(locomotor.piggyback().is_none());
    assert!(!locomotor.has_track_state(TrackFamily::Drive));
}

/// The Unit setter (`0x741970`) to cell (12, 8). With `dock_contact` a
/// `DockUnload=` refinery holds radio slot 0, so the Teleporter arm keeps the
/// Teleport primary; without it the arm installs a Drive.
fn destination(sim: &mut Simulation, rules: &RuleSet, dock_contact: bool) -> bool {
    if dock_contact {
        let owner = sim.interner.intern("Americans");
        let type_id = sim.interner.intern("GAREFN");
        sim.substrate
            .entities
            .insert(GameEntity::new_at_frame_zero_for_test(
                2,
                3,
                3,
                0,
                0,
                owner,
                Health::new(900),
                type_id,
                EntityCategory::Structure,
                0,
                5,
                false,
            ));
        sim.substrate
            .entities
            .get_mut(1)
            .unwrap()
            .seldom
            .radio_contacts
            .set_slot(0, 2);
    }
    sim.set_unit_destination(
        1,
        crate::sim::components::NavTargetRef::cell(12, 8),
        rules,
        true,
        &mut crate::sim::world::FrameEffects::default(),
    )
}

#[test]
fn foot_ai_restore_retires_same_drive_fields_as_direct_destination() {
    let (mut sim, _) = fixture();
    activate_drive(sim.substrate.entities.get_mut(1).unwrap());

    assert!(try_end_piggyback(
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &sim.interner,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        sim.session.binary_frame(),
        1,
        crate::rules::ruleset::RuleSet::empty_for_test()
    ));
    assert_retired(sim.substrate.entities.get(1).unwrap());
    assert!(!try_end_piggyback(
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &sim.interner,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        sim.session.binary_frame(),
        1,
        crate::rules::ruleset::RuleSet::empty_for_test()
    ));
}

/// The arm's can't-end branch (`0x0074258C..0x007425C6`): a Drive still on
/// its head is stopped, not ended; the Foot tail keeps NavCom without a
/// Move_To and Techno+0x1F8 forces the next setter call.
#[test]
fn refused_restore_keeps_live_head_and_forced_segment() {
    for forced in [false, true] {
        let (mut sim, rules) = fixture();
        let entity = sim.substrate.entities.get_mut(1).unwrap();
        activate_drive(entity);
        // Both ordinary and forced tracks use the active class's raw head.
        entity
            .locomotor
            .as_mut()
            .unwrap()
            .store_track_head(TrackFamily::Drive, Some(DriveCoord::cell(9, 8, 731)));
        if forced {
            assert!(force_track(
                sim.playfield_bounds(),
                sim.playfield_size_height(),
                &mut sim.substrate,
                &sim.map.path_grid,
                &sim.map.resolved_terrain,
                &sim.map.shared_cell_dummy,
                sim.map.overlay_grid.as_ref(),
                1,
                0x47,
                DriveCoord::cell(9, 8, 731),
                crate::rules::ruleset::RuleSet::empty_for_test(),
                None
            ));
        }

        assert!(destination(&mut sim, &rules, true));
        assert!(!try_end_piggyback(
            &sim.substrate.occupancy,
            &mut sim.substrate.entities,
            &sim.interner,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            sim.session.binary_frame(),
            1,
            crate::rules::ruleset::RuleSet::empty_for_test()
        ));
        let entity = sim.substrate.entities.get(1).unwrap();
        let locomotor = entity.locomotor.as_ref().unwrap();
        assert_eq!(locomotor.active_kind(), LocomotorKind::Drive);
        assert!(locomotor.piggyback().is_some());
        let loco = entity.locomotor.as_ref().unwrap();
        assert_eq!(
            loco.track_head(TrackFamily::Drive),
            Some(DriveCoord::cell(9, 8, 731))
        );
        assert_eq!(
            loco.track_destination(TrackFamily::Drive),
            None,
            "Stop_Moving, no Move_To"
        );
        assert_eq!(
            entity.navigation.nav_com(),
            Some(crate::sim::components::NavTargetRef::cell(12, 8))
        );
        assert!(entity.seldom.setter_force_reassign.is_raised());
        assert_eq!(
            entity.mission.current(),
            crate::sim::mission::MissionId::NONE
        );
        assert_eq!(
            entity.mission.queued(),
            crate::sim::mission::MissionId::from_known(crate::sim::mission::MissionType::Enter)
        );
        assert!(entity.teleport_state().is_none());
    }
}

#[test]
fn foot_speed_without_class_payload_roundtrips_and_hashes_each_field() {
    let (mut sim, _) = fixture();
    // Scenario RNG is deliberately reset by the production deserializer.
    // Normalize this fixture to that load state before comparing whole hashes.
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    let mut expected = crate::sim::components::FootSpeedState::default();
    expected.set_speed_fraction(SimFixed::lit("0.625"));
    assert!(
        expected.accept_speed_crate(crate::util::native_x87::NativeF64Bits::from_bits(
            1.2_f64.to_bits()
        ))
    );
    sim.substrate.entities.get_mut(1).unwrap().foot_speed = expected.clone();
    let bytes = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "foot_speed", 0);
    let mut loaded = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .unwrap()
        .sim;
    let entity = loaded.substrate.entities.get(1).unwrap();
    assert!(
        !entity
            .locomotor
            .as_ref()
            .unwrap()
            .has_track_state(TrackFamily::Drive)
    );
    assert!(
        !entity
            .locomotor
            .as_ref()
            .unwrap()
            .has_track_state(TrackFamily::Ship)
    );
    assert_eq!(entity.foot_speed, expected);
    assert_eq!(loaded.state_hash(), sim.state_hash());
    let original = loaded.state_hash();
    for field in 0..2 {
        let speed = &mut loaded.substrate.entities.get_mut(1).unwrap().foot_speed;
        *speed = expected.clone();
        if field == 0 {
            speed.set_speed_fraction(speed.applied_fraction() + SimFixed::lit("0.125"));
        } else {
            *speed = Default::default();
            speed.set_speed_fraction(expected.applied_fraction());
            assert!(
                speed.accept_speed_crate(crate::util::native_x87::NativeF64Bits::from_bits(
                    1.3_f64.to_bits()
                ))
            );
        }
        assert_ne!(loaded.state_hash(), original, "Foot speed field {field}");
    }
}

#[test]
fn foot_queue_without_class_payload_roundtrips_and_hashes_each_field() {
    let (mut sim, _) = fixture();
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .navigation
        .set_path_replay_for_test(replay_fixture());
    let bytes = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "foot_queue", 0);
    let mut loaded = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .unwrap()
        .sim;
    let entity = loaded.substrate.entities.get(1).unwrap();
    assert!(
        !entity
            .locomotor
            .as_ref()
            .unwrap()
            .has_track_state(TrackFamily::Drive)
    );
    assert!(
        !entity
            .locomotor
            .as_ref()
            .unwrap()
            .has_track_state(TrackFamily::Ship)
    );
    assert_eq!(entity.navigation.path_replay().clone(), replay_fixture());
    let original_hash = loaded.state_hash();
    for field in 0..3 {
        let queue = loaded
            .substrate
            .entities
            .get_mut(1)
            .unwrap()
            .navigation
            .path_replay_mut();
        *queue = replay_fixture();
        match field {
            0 => queue.set_direction_for_test(1, 6),
            1 => queue.set_cursor_for_test(2),
            _ => queue.set_reference_cell_for_test(Some((-18, 301))),
        }
        assert_ne!(
            loaded.state_hash(),
            original_hash,
            "Foot queue field {field}"
        );
    }
}

#[test]
fn drive_end_denial_flags_survive_save_and_block_generic_restore() {
    use crate::sim::snapshot::GameSnapshot;
    for permission in [false, true] {
        let (mut sim, _) = fixture();
        // Production load resets Scenario RNG; normalize the fixture before
        // comparing whole hashes, as in the Foot speed roundtrip above.
        sim.scenario_rng = crate::sim::rng::SimRng::new(0);
        let entity = sim.substrate.entities.get_mut(1).unwrap();
        activate_drive(entity);
        entity
            .locomotor
            .as_mut()
            .unwrap()
            .store_drive_end_permission(permission);
        entity.lift.set_swap_active_for_test(permission);
        let bytes = GameSnapshot::save(&sim, 0, 0, "drive_end_gate", 0);
        let mut loaded = GameSnapshot::load(&bytes).unwrap().sim;
        assert_eq!(loaded.state_hash(), sim.state_hash());
        assert!(!try_end_piggyback(
            &loaded.substrate.occupancy,
            &mut loaded.substrate.entities,
            &loaded.interner,
            &loaded.houses,
            loaded.map.resolved_terrain.as_ref(),
            loaded.session.binary_frame(),
            1,
            crate::rules::ruleset::RuleSet::empty_for_test()
        ));
        let before = loaded.state_hash();
        let entity = loaded.substrate.entities.get_mut(1).unwrap();
        entity
            .locomotor
            .as_mut()
            .unwrap()
            .store_drive_end_permission(true);
        entity.lift.set_swap_active_for_test(false);
        assert_ne!(loaded.state_hash(), before);
        assert!(try_end_piggyback(
            &loaded.substrate.occupancy,
            &mut loaded.substrate.entities,
            &loaded.interner,
            &loaded.houses,
            loaded.map.resolved_terrain.as_ref(),
            loaded.session.binary_frame(),
            1,
            crate::rules::ruleset::RuleSet::empty_for_test()
        ));
    }
}
