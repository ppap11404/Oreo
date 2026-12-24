//! Bounded original Building44D880/Techno6FA5BE and Unit739EC0 comparisons.
//! The saved UnitUnlimboControls continuation executes nine producer Unload
//! leaves, two shared Door completion callers and two miner primary controls.
//! UnitAI, AStar setup and subsequent harvesting are separate boundaries.
//! The stock transport-order regression below also joins paid production,
//! local Strip publication, UnitAI, movement, clearance and real boarding.

use super::{ObjectAiCtx, RuleSet, Simulation};
use crate::rules::ini_parser::IniFile;
use crate::rules::retail_ini_fixture::retail_rules_and_art;
use crate::sim::components::{DriveCoord, NavTargetRef};
use crate::sim::mission::state::MissionTestFixture;
use crate::sim::mission::{MissionDispatchTimer, MissionId};
use crate::sim::movement::{factory_exit_track_coordinate, ground_pose};
use crate::sim::world::command_schedule::take_due_commands;
use crate::sim::world::sim_construction::intern_rule_type_ids;
use crate::sim::world::sim_construction::resolve_type_handles;
use crate::sim::world::sim_navigation_rebuild::path_grid_snapshot;
use crate::sim::world::world_spawn::construct_object_limbo_at_height;
use serde_json::Value;

/// ClearBib449540 with a busy exit: the head's occupant takes the null
/// Scatter, then each object beside the head scatters away from the head
/// Cell's centre (`0x004495AD..0x0044968F`). The track sits in the head's
/// north-east corner, where the octants to the neighbours would turn, so for
/// every jitter draw a computer tank east of the head heads further east and
/// one north of it further north, each with a queued Move.
#[test]
fn a_busy_factory_exit_pushes_its_neighbours_away_from_the_head() {
    use crate::sim::mission::MissionType;
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=MTNK\n[MTNK]\nStrength=200\nSpeed=6\nSpeedType=Track\n\
         Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n",
    ))
    .unwrap();
    for seed in 0..16 {
        let mut sim = crate::sim::arena_fixture::rival_arena(&rules, seed);
        let spawn = |sim: &mut Simulation, x, y| {
            let id = sim
                .spawn_object("MTNK", "Russians", x, y, 0, &rules)
                .unwrap();
            sim.substrate
                .entities
                .get_mut(id)
                .unwrap()
                .mission
                .set_current_for_test(MissionId::from_known(MissionType::Guard), 0);
            id
        };
        spawn(&mut sim, 15, 15);
        let east = spawn(&mut sim, 16, 15);
        let north = spawn(&mut sim, 15, 14);
        let producer = sim.next_stable_object_id();
        let track = DriveCoord {
            x: 15 * 256 + 255,
            y: 15 * 256 + 1,
            z: 0,
        };
        assert!(super::clear_factory_exit_bib(
            &sim.substrate.occupancy,
            &sim.substrate.entities,
            &mut sim.substrate.call_follow_ups,
            &sim.interner,
            &sim.houses,
            producer,
            track,
            &rules,
        ));
        // The world caller's drain: the head's Scatters, then the
        // neighbours' pass.
        sim.apply_call_follow_ups_for_test(&rules);
        let cell = |id: u64| match sim.substrate.entities.get(id).unwrap().navigation.nav_com() {
            Some(NavTargetRef::Cell { rx, ry }) => (rx, ry),
            other => panic!("seed {seed}: tank {id} took no cell: {other:?}"),
        };
        assert_eq!(
            cell(east).0,
            17,
            "seed {seed}: east of the head, further east"
        );
        assert_eq!(
            cell(north).1,
            13,
            "seed {seed}: north of the head, further north"
        );
        for id in [east, north] {
            assert_eq!(
                sim.substrate.entities.get(id).unwrap().mission.queued(),
                MissionId::from_known(MissionType::Move)
            );
        }
    }
}

/// Mission_Guard (`0x004496B0`) clears a weapons factory's busy bib
/// (`0x00449929..0x00449940`) before its Rate tail draws on the Scenario
/// stream (`0x004499BB..0x00449A36`), so the bib's Scatters draw first.
/// Every retail war factory keeps HasStupidGuardMode's default, yes, and
/// returns before the bib (`0x004497F4`); a mod's may not.
#[test]
fn a_guarding_war_factory_draws_its_rate_after_clearing_its_bib() {
    use crate::sim::mission::MissionType;
    let Some((mut ini, art)) = retail_rules_and_art() else {
        return;
    };
    ini.merge(&IniFile::from_str("[GAWEAP]\nHasStupidGuardMode=no\n"));
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
    rules.install_art_data(crate::rules::retail_ini_fixture::art_registry(&art));
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 0);
    let factory = sim
        .spawn_object("GAWEAP", "Russians", 12, 12, 0, &rules)
        .unwrap();
    let now = sim.session.binary_frame();
    let entity = sim.substrate.entities.get_mut(factory).unwrap();
    entity.mission.apply_test_fixture(MissionTestFixture {
        current: MissionId::from_known(MissionType::Guard),
        suspended: MissionId::NONE,
        queued: MissionId::NONE,
        movement_bypass_latch: 0,
        handler_state: 1,
        mission_start_frame: now,
        ai_counter: 0,
        dispatch_timer: MissionDispatchTimer::at_frame(now),
    });
    let track = factory_exit_track_coordinate(
        ground_pose::position_world_coord(&entity.position),
        rules.object("GAWEAP").unwrap(),
    );
    let head = ((track.x / 256) as u16, (track.y / 256) as u16);
    for (x, y) in [head, (head.0 + 1, head.1)] {
        let tank = sim
            .spawn_object("MTNK", "Russians", x, y, 0, &rules)
            .unwrap();
        sim.substrate
            .entities
            .get_mut(tank)
            .unwrap()
            .mission
            .set_current_for_test(MissionId::from_known(MissionType::Guard), 0);
    }
    let (_, draws) = crate::sim::rng::trace_draws(|| {
        super::dispatch(
            &mut sim,
            factory,
            &rules,
            &mut ObjectAiCtx::default(),
            &mut false,
        )
    });
    let from = |draw: &Value, caller: &str| draw["callers"].as_str().unwrap().contains(caller);
    let rate = draws
        .iter()
        .position(|draw| from(draw, "rate_delay"))
        .expect("the Rate tail draws");
    assert!(
        draws
            .iter()
            .any(|draw| from(draw, "apply_left_call_follow_ups")),
        "the busy exit's Scatters draw"
    );
    assert!(
        draws[rate..]
            .iter()
            .all(|draw| !from(draw, "apply_left_call_follow_ups")),
        "the Scatters draw before the Rate"
    );
}

/// Mission_Unload state 2 for a Teleport product (`0x0044DFAD..0x0044E163`):
/// the retail Chrono Miner takes a Drive piggyback over its Teleport and
/// leaves the bay on track 0x42, as a Drive product does
/// (`0x0044DF72..0x0044DFA4`); once it stops past the bay the Drive ends and
/// its Teleport is back.
#[test]
fn a_chrono_miner_leaves_the_war_factory_on_the_bay_track() {
    use crate::rules::locomotor_type::LocomotorKind;
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = retail.rules;
    let mut sim = crate::sim::arena_fixture::rival_arena_with_size(&rules, 0x0044_DFAD, 48);
    intern_rule_type_ids(&mut sim.interner, &rules);
    resolve_type_handles(&mut sim.interner, &mut sim.rule_handles, &rules);
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    sim.session
        .set_current_house_for_test(sim.interner.get("Americans"));
    let grid = path_grid_snapshot(&sim.map.path_grid)
        .map(|grid| (*grid).clone())
        .unwrap();
    let factory = sim
        .spawn_object("GAWEAP", "Americans", 20, 20, 0, &rules)
        .unwrap();
    // A rival building keeps the skirmish from ending in victory.
    sim.spawn_object("NAPOWR", "Russians", 14, 30, 0, &rules)
        .unwrap();
    // ExitObject's War Factory arm (`0x00444492`) places the product in the
    // bay, makes the factory its contact and queues the factory's Unload.
    let miner = sim
        .construct_object_limbo_at_height(
            "CMIN",
            "Americans",
            0,
            0,
            0,
            0,
            &rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .unwrap();
    assert!(matches!(
        crate::sim::production::exit_produced_object(
            &mut sim,
            &rules,
            factory,
            miner,
            (0, 0),
            None,
            &mut crate::sim::world::FrameEffects::default(),
        ),
        crate::sim::ai_base_building::BuildingExit::Placed
    ));
    let active = |sim: &Simulation| {
        sim.substrate
            .entities
            .get(miner)
            .unwrap()
            .locomotor
            .as_ref()
            .unwrap()
            .active_kind()
    };
    let bay_track = |sim: &Simulation| {
        sim.substrate
            .entities
            .get(miner)
            .unwrap()
            .locomotor
            .as_ref()
            .and_then(|loco| loco.selected_drive_runtime())
            .and_then(|drive| drive.retained())
            .is_some_and(|drive| drive.track().turn_index() == 0x42)
    };
    assert_eq!(active(&sim), LocomotorKind::Teleport);

    let mut on_track = false;
    for _ in 0..600 {
        let commands = take_due_commands(&sim.session, &mut sim.pending_commands);
        sim.advance_tick(&commands, Some(&rules), Some(&grid), None, 33);
        if active(&sim) == LocomotorKind::Drive && bay_track(&sim) {
            on_track = true;
            break;
        }
    }
    assert!(on_track, "the Chrono Miner runs the bay track on a Drive");

    // Past the bay the Drive stops and ends back onto the Teleport.
    let mut teleport_again = false;
    for _ in 0..600 {
        let commands = take_due_commands(&sim.session, &mut sim.pending_commands);
        sim.advance_tick(&commands, Some(&rules), Some(&grid), None, 33);
        if active(&sim) == LocomotorKind::Teleport {
            teleport_again = true;
            break;
        }
    }
    assert!(teleport_again, "the Drive piggyback ends past the bay");
    let unit = sim.substrate.entities.get(miner).unwrap();
    let (rx, ry) = (unit.position.rx(), unit.position.ry());
    assert!(
        sim.substrate.occupancy.first_building_on_layer(
            rx,
            ry,
            crate::sim::movement::locomotor::MovementLayer::Ground
        ) != Some(factory),
        "out of the bay at ({rx}, {ry})"
    );
}

/// #3593, a VERA deviation from gamemd: a factory captured while its door is
/// still opening keeps Unload, so the product drives out for the new owner
/// instead of staying in the bay forever.
#[test]
fn a_factory_captured_while_its_door_opens_still_lets_the_product_out() {
    use crate::sim::mission::MissionType;
    use crate::sim::world::FrameEffects;
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = retail.rules;
    for capture_after in [1usize, 20] {
        let mut sim = crate::sim::arena_fixture::rival_arena_with_size(&rules, 0x0044_8260, 48);
        intern_rule_type_ids(&mut sim.interner, &rules);
        resolve_type_handles(&mut sim.interner, &mut sim.rule_handles, &rules);
        sim.session.set_game_mode(
            crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true),
        );
        sim.session
            .set_current_house_for_test(sim.interner.get("Americans"));
        sim.session.game_options_mut_for_test().short_game = false;
        let grid = path_grid_snapshot(&sim.map.path_grid)
            .map(|grid| (*grid).clone())
            .unwrap();
        let factory = sim
            .spawn_object("GAWEAP", "Russians", 20, 20, 0, &rules)
            .unwrap();
        // A plant each keeps both houses in the game.
        sim.spawn_object("NAPOWR", "Russians", 14, 30, 0, &rules)
            .unwrap();
        sim.spawn_object("GAPOWR", "Americans", 34, 30, 0, &rules)
            .unwrap();
        let tank = construct_object_limbo_at_height(
            &mut sim.substrate,
            &mut sim.interner,
            &sim.session,
            &sim.object_placement_scope,
            &mut sim.scenario_rng,
            &mut sim.native_unique_ids,
            &mut sim.houses,
            &mut sim.planning,
            "HTNK",
            "Russians",
            0,
            0,
            0,
            0,
            &rules,
            &mut FrameEffects::default(),
        )
        .unwrap();
        assert!(matches!(
            crate::sim::production::exit_produced_object(
                &mut sim,
                &rules,
                factory,
                tank,
                (0, 0),
                None,
                &mut FrameEffects::default(),
            ),
            crate::sim::ai_base_building::BuildingExit::Placed
        ));
        let tick = |sim: &mut Simulation| {
            let commands = take_due_commands(&sim.session, &mut sim.pending_commands);
            sim.advance_tick(&commands, Some(&rules), Some(&grid), None, 33);
        };
        for _ in 0..capture_after {
            tick(&mut sim);
        }
        let producer = sim.substrate.entities.get(factory).unwrap();
        assert_eq!(
            producer.mission.current().known(),
            Some(MissionType::Unload)
        );
        assert!(
            producer.mission.handler_state() <= 2,
            "the capture lands before the product starts driving"
        );
        let americans = sim.interner.get("Americans").unwrap();
        sim.change_owner_with_rules(
            factory,
            americans,
            &rules,
            None,
            &mut FrameEffects::default(),
        );
        let left = (0..600).any(|_| {
            tick(&mut sim);
            let unit = sim.substrate.entities.get(tank).unwrap();
            sim.substrate.occupancy.first_building_on_layer(
                unit.position.rx(),
                unit.position.ry(),
                crate::sim::movement::locomotor::MovementLayer::Ground,
            ) != Some(factory)
        });
        assert!(
            left,
            "captured after {capture_after} frames, the tank stayed in the bay"
        );
        let finished = (0..300).any(|_| {
            tick(&mut sim);
            sim.substrate
                .entities
                .get(factory)
                .unwrap()
                .mission
                .current()
                .known()
                != Some(MissionType::Unload)
        });
        assert!(finished, "the captured factory never finished unloading");
        assert_eq!(sim.substrate.entities.get(tank).unwrap().owner(), americans);
    }
}
