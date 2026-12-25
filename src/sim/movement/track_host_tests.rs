use super::*;
use crate::sim::movement::{DriveLocomotionRuntime, ShipLocomotionRuntime};

use crate::sim::world::rng_state;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::set_next_stable_object_id_for_test;
use crate::util::fixed_math::SimFixed;

fn fixture(family: TrackFamily, budget: i32) -> (Simulation, TrackInvocation, i32) {
    let mut sim = Simulation::new();
    let mut entity = GameEntity::test_default(1, "MTNK", "Americans", 10, 10);
    entity.set_category_for_test(EntityCategory::Unit);
    entity.locomotor = Some(super::super::locomotor::LocomotorState::for_test_kind(
        if family == TrackFamily::Drive {
            crate::rules::locomotor_type::LocomotorKind::Drive
        } else {
            crate::rules::locomotor_type::LocomotorKind::Ship
        },
    ));
    entity.lifecycle.set_object_alive_for_test(true);
    entity.lifecycle.set_in_limbo_for_test(false);
    entity.lifecycle.set_cell_marked_for_test(true);
    let head = DriveCoord {
        x: 10 * 256 + 128,
        y: 9 * 256 + 128,
        z: 0,
    };
    let track = TrackProgress::for_test(0, 0, false, 0);
    match family {
        TrackFamily::Drive => {
            assert!(
                entity
                    .locomotor
                    .as_mut()
                    .unwrap()
                    .install_drive_state_for_test(Some(
                        DriveLocomotionRuntime::default()
                            .with_head_to_for_test(Some(head))
                            .with_track_for_test(track)
                            .with_track_valid_for_test(true)
                    ))
            )
        }
        TrackFamily::Ship => {
            assert!(
                entity
                    .locomotor
                    .as_mut()
                    .unwrap()
                    .install_ship_state_for_test(Some(
                        ShipLocomotionRuntime::default()
                            .with_head_to_for_test(Some(head))
                            .with_track_for_test(track)
                            .with_track_valid_for_test(true)
                    ))
            )
        }
    }
    sim.interner = crate::sim::intern::test_interner();
    sim.substrate.entities.insert(entity);
    sim.substrate.occupancy =
        crate::sim::occupancy::OccupancyGrid::rebuild(&sim.substrate.entities);
    (
        sim,
        TrackInvocation {
            entity_id: 1,
            family,
            active_gate: false,
            retry: false,
        },
        budget,
    )
}

fn valid(entity: &GameEntity, family: TrackFamily) -> bool {
    match family {
        TrackFamily::Drive => entity
            .locomotor
            .as_ref()
            .and_then(|l| l.selected_drive_runtime())
            .and_then(|r| r.retained())
            .unwrap()
            .track_valid(),
        TrackFamily::Ship => entity
            .locomotor
            .as_ref()
            .and_then(|l| l.selected_ship_runtime())
            .and_then(|r| r.retained())
            .unwrap()
            .track_valid(),
    }
}

#[test]
fn terminal_saved_reached_clears_callback_navcom_and_only_live_queue_head() {
    use crate::sim::components::{FootPathQueue, NavTargetRef};
    let (mut sim, invocation, budget) = fixture(TrackFamily::Drive, 8);
    let entity = sim.substrate.entities.get_mut(1).unwrap();
    entity
        .navigation
        .set_nav_com_for_test(Some(NavTargetRef::cell(10, 9)));
    let drive = entity.locomotor.as_mut().unwrap();
    assert!(drive.store_track_destination(
        crate::sim::movement::track_process::TrackFamily::Drive,
        drive.track_head(crate::sim::movement::track_process::TrackFamily::Drive)
    ));
    {
        let mut progress = drive
            .track_progress(crate::sim::movement::track_process::TrackFamily::Drive)
            .unwrap();
        progress.set_cursor(super::super::drive_track::raw_track_points(1).len() as i32);
        assert!(drive.store_track_progress(
            crate::sim::movement::track_process::TrackFamily::Drive,
            progress
        ));
    };
    sim.run_track_points_observed(invocation, budget, None, None, &mut |sim, id, event| {
        if event == TrackWorldEvent::PerCell {
            let entity = sim.substrate.entities.get_mut(id).unwrap();
            assert_eq!(entity.navigation.nav_com(), Some(NavTargetRef::cell(10, 9)));
            assert!(
                entity
                    .locomotor
                    .as_ref()
                    .and_then(|l| l.selected_drive_runtime())
                    .and_then(|r| r.retained())
                    .unwrap()
                    .destination()
                    .is_none()
            );
            entity
                .navigation
                .set_nav_com_for_test(Some(NavTargetRef::cell(25, 25)));
            entity
                .navigation
                .set_path_replay_for_test(FootPathQueue::for_test(vec![1, 2, 3], 1, Some((7, 8))));
        }
    });
    let entity = sim.substrate.entities.get(1).unwrap();
    assert!(entity.navigation.nav_com().is_none());
    assert_eq!(
        entity.navigation.path_replay().directions(),
        vec![1, 255, 3]
    );
    assert_eq!(entity.navigation.path_replay().cursor(), 1);
    assert_eq!(
        entity.navigation.path_replay().reference_cell(),
        Some((7, 8))
    );
}

#[test]
fn accepted_chain_preserves_call_budget_and_reloads_callback_queue_once() {
    use super::super::drive_track;
    use crate::sim::components::FootPathQueue;
    for (family, retire_in_callback) in [
        (TrackFamily::Drive, false),
        (TrackFamily::Ship, false),
        (TrackFamily::Drive, true),
        (TrackFamily::Ship, true),
    ] {
        let (mut sim, invocation, budget) = fixture(family, 22);
        // The shared predicate observes the destination surface before its
        // object-list and raw-occupation tail. Supply passable land/water.
        let terrain = crate::map::resolved_terrain::ResolvedTerrainGrid::from_cells(
            32,
            32,
            (0..32)
                .flat_map(|y| {
                    (0..32).map(move |x| {
                        let mut cell =
                            crate::map::resolved_terrain::ResolvedTerrainCell::clear_for_test(x, y);
                        cell.speed_costs.track = Some(crate::util::native_x87::NativeF32Bits::ONE);
                        cell.speed_costs.float = Some(crate::util::native_x87::NativeF32Bits::ONE);
                        if family == TrackFamily::Ship {
                            cell.zone_type = crate::map::resolved_terrain::zone_class::WATER;
                            cell.ground_walk_blocked = true;
                            cell.land_type =
                                crate::rules::terrain_rules::LandType::Water.as_index();
                        }
                        cell
                    })
                })
                .collect(),
        );
        sim.map.path_grid = Some(std::sync::Arc::new(
            crate::sim::pathfinding::PathGrid::from_resolved_terrain(&terrain),
        ));
        sim.map.resolved_terrain = Some(terrain);
        // Supplied Passive=true exercises the admitted native arm; this is
        // not an assertion that stock MTNK can accept an in-call chain.
        let rules = RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nPassive=yes\n",
        ))
        .unwrap();
        sim.interner = crate::sim::intern::test_interner();
        let selected = drive_track::select_drive_track(32, 64, false).unwrap();
        let entity = sim.substrate.entities.get_mut(1).unwrap();
        if family == TrackFamily::Ship {
            let loco = entity.locomotor.as_mut().unwrap();
            loco.set_movement_zone_for_test(crate::rules::locomotor_type::MovementZone::Water);
            loco.set_speed_type_for_test(crate::rules::locomotor_type::SpeedType::Float);
        }
        assert!(
            entity
                .locomotor
                .as_mut()
                .unwrap()
                .store_track_progress(family, TrackProgress::for_test(1, 37, false, 0))
        );
        entity
            .navigation
            .set_path_replay_for_test(FootPathQueue::for_test(vec![2, 3], 0, Some((10, 10))));
        let saved_fraction = entity.foot_speed.applied_fraction();
        let mut callbacks = 0;
        sim.run_track_points_observed(
            invocation,
            budget,
            Some(&rules),
            None,
            &mut |sim, id, event| {
                if event == TrackWorldEvent::PerCell {
                    callbacks += 1;
                    let entity = sim.substrate.entities.get_mut(id).unwrap();
                    let loco = entity.locomotor.as_mut().unwrap();
                    let mut state = loco.track_progress(family).unwrap();
                    assert_eq!(state.turn_index(), selected.turn_track_index as i32);
                    assert_eq!(state.cursor(), i32::from(selected.entry_index) - 1);
                    state.set_cursor(state.cursor() + 1);
                    assert!(loco.store_track_progress(family, state));
                    assert_eq!(head(entity, family), DriveCoord { x: 0, y: 0, z: 0 });
                    assert!(valid(entity, family));
                    set_head(entity, family, Some(DriveCoord::cell(1, 1, 0)));
                    entity
                        .navigation
                        .set_path_replay_for_test(FootPathQueue::for_test(
                            vec![7, 3, 4],
                            0,
                            Some((6, 7)),
                        ));
                    entity
                        .foot_speed
                        .set_speed_fraction(SimFixed::from_num(0.25));
                    if retire_in_callback {
                        entity.lifecycle.set_in_limbo_for_test(true);
                    }
                }
            },
        );
        let entity = sim.substrate.entities.get(1).unwrap();
        assert_eq!(callbacks, 1);
        if retire_in_callback {
            // Drive4B1D06 / Ship6A1349 clear +63 before the limbo return.
            // That return preserves the callback's head/queue/speed writes;
            // it never reaches accepted candidate publication or restoration.
            assert!(!valid(entity, family));
            assert_eq!(head(entity, family), DriveCoord::cell(1, 1, 0));
            assert_eq!(entity.navigation.path_replay().cursor(), 0);
            assert_eq!(
                entity.navigation.path_replay().remaining_directions(),
                &[7, 3, 4]
            );
            assert_eq!(
                entity.foot_speed.applied_fraction(),
                SimFixed::from_num(0.25)
            );
            continue;
        }
        assert_eq!(head(entity, family), DriveCoord::cell(11, 9, 0));
        assert!(valid(entity, family));
        assert!(progress(entity, family).unwrap().cursor() > i32::from(selected.entry_index));
        assert_eq!(progress(entity, family).unwrap().residual(), 1);
        assert_eq!(entity.navigation.path_replay().cursor(), 1);
        assert_eq!(
            entity.navigation.path_replay().remaining_directions(),
            &[3, 4]
        );
        assert_eq!(entity.foot_speed.applied_fraction(), saved_fraction);
    }
}

#[test]
fn apply_one_marks_handoff_and_full_head_without_foot_enable() {
    for family in [TrackFamily::Drive, TrackFamily::Ship] {
        let (mut sim, _, _) = fixture(family, 0);
        sim.substrate
            .entities
            .set_foot_occupation_enabled_for_test(1, false);
        let entity = sim.substrate.entities.get_mut(1).unwrap();
        assert!(
            entity
                .locomotor
                .as_mut()
                .unwrap()
                .store_track_progress(family, TrackProgress::for_test(1, 0, false, 0))
        );
        crate::sim::world::Simulation::track_apply_occupation(
            &mut sim.substrate,
            &sim.map.path_grid,
            &sim.map.resolved_terrain,
            1,
            family,
            true,
            crate::rules::ruleset::RuleSet::empty_for_test().ares_form(),
        );
        // Drive/Ship Apply1 invokes raw marks directly regardless of +6B6.
        assert_eq!(
            sim.substrate.raw_cell_occupation.ground_bits(10, 9) & 0x20,
            0x20
        );
        let query = super::super::at_coord::AtCoordQuery::from_state(
            if family == TrackFamily::Drive {
                crate::rules::locomotor_type::LocomotorKind::Drive
            } else {
                crate::rules::locomotor_type::LocomotorKind::Ship
            },
            position_world_coord(&sim.substrate.entities.get(1).unwrap().position),
            Some(head(sim.substrate.entities.get(1).unwrap(), family)),
            super::super::at_coord::AtCoordTrack {
                turn_index: 1,
                cursor: 0,
                reversed: false,
            },
        )
        .unwrap();
        let handoff = query.cells().0.unwrap();
        assert_eq!(
            sim.substrate
                .raw_cell_occupation
                .ground_bits(handoff.0 as u16, handoff.1 as u16)
                & 0x20,
            0x20
        );
        assert!(!sim.substrate.entities.foot_occupation_enabled(1));
    }
}

fn factory_per_cell_fixture(
    tethered: bool,
    producer_on_bridge: bool,
    unit_reader_lines: &str,
) -> (Simulation, RuleSet) {
    per_cell_partner_fixture(
        tethered,
        producer_on_bridge,
        unit_reader_lines,
        "GAWEAP",
        "WeaponsFactory=yes",
    )
}

/// Unit 1 (MTNK) in radio contact with Building 2 (`partner`, read with
/// `partner_lines`) on its Cell (10, 10), and tethered to it when `tethered`.
fn per_cell_partner_fixture(
    tethered: bool,
    producer_on_bridge: bool,
    unit_reader_lines: &str,
    partner: &str,
    partner_lines: &str,
) -> (Simulation, RuleSet) {
    use crate::rules::ini_parser::IniFile;
    use crate::sim::mission::state::MissionTestFixture;
    use crate::sim::mission::{MissionDispatchTimer, MissionId, MissionType};
    use crate::sim::radio::{RadioMessage, RadioPayload, RadioResponse, transmit};

    let (mut sim, _, _) = fixture(TrackFamily::Drive, 0);
    sim.session.set_binary_frame_for_test(57);
    let rules = RuleSet::from_ini(&IniFile::from_str(&format!(
        "[VehicleTypes]\n0=MTNK\n[MTNK]\nStrength=300\nSpeed=6\n{unit_reader_lines}\n\
         [BuildingTypes]\n0={partner}\n[{partner}]\n{partner_lines}\n",
    )))
    .unwrap();
    let type_ref = sim.intern("MTNK");
    let owner = sim.intern("Americans");
    let guard = MissionTestFixture {
        current: MissionId::from_known(MissionType::Guard),
        suspended: MissionId::NONE,
        queued: MissionId::NONE,
        movement_bypass_latch: 0,
        handler_state: 4,
        mission_start_frame: 3,
        ai_counter: 11,
        dispatch_timer: MissionDispatchTimer::from_raw(3, 90),
    };
    sim.substrate.entities.change_owner(1, owner);
    let unit = sim.substrate.entities.get_mut(1).unwrap();
    unit.set_type_ref_for_test(type_ref);
    unit.mission.apply_test_fixture(guard);
    assert!(unit.locomotor.as_mut().unwrap().store_track_head(
        crate::sim::movement::track_process::TrackFamily::Drive,
        None
    ));
    assert!(unit.locomotor.as_mut().unwrap().store_track_valid(
        crate::sim::movement::track_process::TrackFamily::Drive,
        false
    ));
    sim.houses
        .insert_for_test(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 0, 10,
        ));
    let mut producer = GameEntity::test_default_of_category(
        2,
        partner,
        "Americans",
        10,
        10,
        EntityCategory::Structure,
    );
    producer.set_type_ref_for_test(sim.intern(partner));
    producer.set_owner_for_test(owner);
    producer
        .seldom
        .type_facts
        .set_foundation_for_test("1x1".into());
    producer.set_on_bridge(producer_on_bridge);
    producer.lifecycle.set_object_alive_for_test(true);
    producer.lifecycle.set_in_limbo_for_test(false);
    producer.lifecycle.set_cell_marked_for_test(true);
    producer.mission.apply_test_fixture(guard);
    sim.substrate.entities.insert(producer);
    sim.substrate.occupancy =
        crate::sim::occupancy::OccupancyGrid::rebuild(&sim.substrate.entities);
    assert_eq!(
        transmit(
            &mut sim,
            1,
            2,
            RadioMessage::Hello,
            RadioPayload::default(),
            &rules,
            &mut crate::sim::world::FrameEffects::default()
        ),
        RadioResponse::Roger
    );
    if tethered {
        assert_eq!(
            transmit(
                &mut sim,
                1,
                2,
                RadioMessage::Tether,
                RadioPayload::default(),
                &rules,
                &mut crate::sim::world::FrameEffects::default()
            ),
            RadioResponse::Roger
        );
    }
    crate::sim::radio::take_transmit_log();
    // No native Map Size is installed: these are gate/ordering regressions,
    // so null Scatter runs its existing missing-map boundary. The composed
    // native factory control separately supplies the whole Scatter/search.
    (sim, rules)
}

/// 73A9CA..73A9D9: a Unit holding a SlaveManager (+2D8) starts its hunt
/// (6B0CC0) at the factory clearance, where another Unit takes its archive
/// as its destination.
#[test]
fn per_cell_factory_clearance_starts_a_slave_miners_hunt() {
    use crate::sim::combat::TargetKind;
    use crate::sim::slave_manager::{ManagerState, SlaveManager};

    let (mut sim, rules) = factory_per_cell_fixture(true, false, "");
    let slave_type = sim.intern("SLAV");
    let unit = sim.substrate.entities.get_mut(1).unwrap();
    unit.set_archive_target(Some(TargetKind::Cell(12, 10)));
    unit.install_slave_manager(Box::new(SlaveManager::new(slave_type, [None; 0], 0, 0, 0)));
    sim.per_cell_process(
        1,
        super::super::PerCellReason::Arrival,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    )
    .unwrap();
    assert_eq!(
        crate::sim::radio::take_transmit_log()
            .first()
            .map(|send| send.msg),
        Some(8)
    );
    let unit = sim.substrate.entities.get(1).unwrap();
    assert_eq!(
        unit.slave_manager().unwrap().state(),
        ManagerState::Scanning
    );
    assert_eq!(unit.navigation.nav_com(), None, "no archive destination");
}

fn idle_base_fixture(category: EntityCategory) -> Simulation {
    let mut sim = Simulation::with_seed(0x6B3);
    let type_id = match category {
        EntityCategory::Unit => "MTNK",
        EntityCategory::Infantry => "E1",
        EntityCategory::Aircraft => "ORCA",
        _ => panic!("the idle base fixture supplies only Foot categories"),
    };
    let mut actor = GameEntity::test_default_of_category(1, type_id, "Americans", 10, 10, category);
    sim.interner = crate::sim::intern::test_interner();
    // Original fixture end=none, +687=0 and no planning/Archive work. No
    // active controller or class tail is supplied by this comparison.
    actor.locomotor = None;
    actor.lifecycle.set_object_alive_for_test(true);
    actor.lifecycle.set_in_limbo_for_test(false);
    actor.lifecycle.set_cell_marked_for_test(false);
    sim.substrate.entities.insert(actor);
    set_next_stable_object_id_for_test(&mut sim.substrate.next_stable_object_id, 2);
    sim
}

/// The inherited byte is saved by VERA snapshot286 and contributes to the
/// canonical world hash for Unit, Infantry and Aircraft. This is a Rust
/// persistence/hash regression, not original gamemd save-file equivalence.
#[test]
fn inherited_foot_idle_latch_roundtrips_and_hashes_for_every_foot_category() {
    use crate::sim::snapshot::GameSnapshot;
    for category in [
        EntityCategory::Unit,
        EntityCategory::Infantry,
        EntityCategory::Aircraft,
    ] {
        let mut sim = idle_base_fixture(category);
        // The production deserializer resets Scenario RNG; isolate this byte
        // by normalizing that independent load behavior before whole hashes.
        sim.scenario_rng = crate::sim::rng::SimRng::new(0);
        let clear_hash = sim.state_hash();
        assert_eq!(
            sim.substrate
                .entities
                .get(1)
                .unwrap()
                .mission_leaf
                .foot_idle_entry_latch(),
            0
        );
        sim.substrate
            .entities
            .get_mut(1)
            .unwrap()
            .mission_leaf
            .set_foot_idle_entry_latch(1);
        let entered_hash = sim.state_hash();
        assert_ne!(
            entered_hash, clear_hash,
            "inherited6B3 category {category:?}"
        );
        let bytes = GameSnapshot::save(&sim, 0, 0, "foot-idle-entry-latch", 0);
        let mut restored = GameSnapshot::load(&bytes).unwrap().sim;
        let actor = restored.substrate.entities.get(1).unwrap();
        assert_eq!(actor.category(), category);
        assert_eq!(actor.mission_leaf.foot_idle_entry_latch(), 1);
        assert_eq!(restored.state_hash(), entered_hash);
        let rng = rng_state(
            &restored.scenario_rng,
            &restored.main_rng,
            &restored.mapgen_rng,
        );
        assert!(!restored.foot_enter_idle_base(
            1,
            crate::rules::ruleset::RuleSet::empty_for_test(),
            None,
            &mut crate::sim::world::FrameEffects::default(),
            true,
        ));
        assert_eq!(
            rng_state(
                &restored.scenario_rng,
                &restored.main_rng,
                &restored.mapgen_rng
            ),
            rng
        );
        assert_eq!(restored.state_hash(), entered_hash);
        restored
            .substrate
            .entities
            .get_mut(1)
            .unwrap()
            .mission_leaf
            .set_foot_idle_entry_latch(0);
        assert_eq!(
            restored.state_hash(),
            clear_hash,
            "only inherited6B3 changed"
        );
    }
}

#[test]
fn crush_slowdown_is_foot_owned_saved_and_hashed() {
    use crate::sim::snapshot::GameSnapshot;
    let mut sim = Simulation::new();
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    sim.interner = crate::sim::intern::test_interner();
    sim.substrate
        .entities
        .insert(GameEntity::test_default(1, "BFRT", "Americans", 10, 10));
    let clear = sim.state_hash();
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .foot_speed
        .set_crush_slowdown_for_test(true);
    assert_ne!(sim.state_hash(), clear);
    let actor = sim.substrate.entities.get_mut(1).unwrap();
    actor.locomotor = Some(super::super::locomotor::LocomotorState::for_test_kind(
        crate::rules::locomotor_type::LocomotorKind::Ship,
    ));
    assert!(
        actor.foot_speed.crush_slowdown(),
        "a locomotor replacement does not own Foot+6B5"
    );
    let hash = sim.state_hash();
    let bytes = GameSnapshot::save(&sim, 0, 0, "crush-slowdown", 0);
    let restored = GameSnapshot::load(&bytes).unwrap().sim;
    assert_eq!(restored.state_hash(), hash);
    assert!(
        restored
            .substrate
            .entities
            .get(1)
            .unwrap()
            .foot_speed
            .crush_slowdown()
    );
}
