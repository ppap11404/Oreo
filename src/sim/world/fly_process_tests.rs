//! Fly Process (`0x004CCB40`) frame by frame, its map-edge admission and
//! Stop_Moving (`0x004CCFD0`) against the original executable:
//! `tools/spatial_oracle/fly_process.json`, `fly_map_edge.json` and
//! `fly_stop.json`.

use crate::sim::components::NavTargetRef;
use crate::sim::movement::ground_pose;
use crate::sim::world::Simulation;
use crate::sim::world::command_schedule::take_due_commands;
use crate::sim::world::sim_map_services::set_input_delay_ticks;
use crate::sim::world::sim_navigation_rebuild::path_grid_snapshot;
use crate::sim::world::sim_state_access::retain_process_state_for_load;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::sim_state_access::set_playfield_size_height_for_test;
/// Original grounded ORCA MoveTo4CCC80 -> Process4CCB40 -> speed4CFE20.
/// The native nonzero ramp pays 13 at its fourth step and reaches 35 at11.
#[test]
fn retail_harrier_move_preserves_native_acceleration_across_save() {
    use crate::sim::command::{Command, CommandEnvelope};
    use crate::sim::snapshot::GameSnapshot;
    let Some(rules) = crate::rules::retail_ini_fixture::retail_unlayered_rules_with_art() else {
        return;
    };
    let mut sim = crate::sim::arena_fixture::rival_arena_with_size(&rules, 17, 128);
    let owner = sim.intern("Americans");
    sim.session.set_current_house_for_test(Some(owner));
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::Skirmish);
    sim.set_playfield_bounds_for_test(Some(crate::sim::cell_rect::PlayfieldBounds {
        base: 64,
        ..crate::sim::arena_fixture::OPEN_PLAYFIELD
    }));
    set_playfield_size_height_for_test(&mut sim.playfield_size_height, Some(64));
    set_input_delay_ticks(&mut sim.input_delay_ticks, 0);
    for (kind, house, cell) in [
        ("GAPOWR", "Americans", (40, 48)),
        ("NAPOWR", "Russians", (90, 80)),
    ] {
        sim.spawn_object(kind, house, cell.0, cell.1, 0, &rules)
            .unwrap();
    }
    let plane = sim
        .spawn_object("ORCA", "Americans", 50, 64, 0, &rules)
        .unwrap();
    let type_speed = crate::util::fixed_math::ra2_speed_to_leptons_per_frame(
        rules.object("ORCA").unwrap().speed,
    );
    assert_eq!(type_speed, 35);
    let mut commands = vec![CommandEnvelope::new(
        owner,
        sim.session.tick(),
        Command::Move {
            entity_id: plane,
            target_rx: 100,
            target_ry: 64,
        },
    )];
    let native_paid = [3, 7, 10, 13, 17, 20, 24, 27, 31, 34, 35];
    let mut step = 0;
    let mut physical_step = 0;
    let mut restored = None;
    for _ in 0..160 {
        let frame = sim.session.binary_frame();
        let before = sim.entities().get(plane).unwrap();
        let before_xyz = ground_pose::object_location(before, sim.map.resolved_terrain.as_ref());
        let before_facing = before.body_facing.current(frame);
        let before_fly = before.locomotor.as_ref().unwrap().fly_runtime().unwrap();
        let before_paid = crate::sim::movement::air_movement::current_fly_speed(
            type_speed,
            before_fly.current_speed(),
        );
        if before_paid > 0 {
            assert!(!before_fly.has_phase_callback());
            assert!(before_xyz.z > 0);
            assert!(before_fly.destination().x - before_xyz.x > 0x300);
            assert_eq!(
                before_paid,
                native_paid[physical_step],
                "native pre-motion payment{}",
                physical_step + 1
            );
        }
        let grid = path_grid_snapshot(&sim.map.path_grid);
        sim.advance_tick(&commands, Some(&rules), grid.as_deref(), None, 33);
        if let Some(restored) = restored.as_mut() {
            let restored: &mut Simulation = restored;
            let grid = path_grid_snapshot(&restored.map.path_grid);
            restored.advance_tick(&commands, Some(&rules), grid.as_deref(), None, 33);
            let continued = sim.entities().get(plane).unwrap();
            let loaded = restored.entities().get(plane).unwrap();
            assert_eq!(
                ground_pose::object_location(loaded, restored.map.resolved_terrain.as_ref()),
                ground_pose::object_location(continued, sim.map.resolved_terrain.as_ref())
            );
            assert_eq!(
                loaded.locomotor.as_ref().unwrap().fly_runtime(),
                continued.locomotor.as_ref().unwrap().fly_runtime()
            );
        }
        commands = take_due_commands(&sim.session, &mut sim.pending_commands);
        let plane = sim.entities().get(plane).expect("moving Harrier survives");
        if before_paid > 0 {
            // Motion pays the retained pre-tick current before the late ramp.
            // Use the independently recorded native budget with the live
            // facing; the full-heading trig has its separate native corpus.
            let expected = crate::util::native_trig::facing_step_world_xy(
                [before_xyz.x, before_xyz.y],
                before_facing,
                native_paid[physical_step],
            );
            let actual = ground_pose::object_location(plane, sim.map.resolved_terrain.as_ref());
            assert_eq!(
                [actual.x, actual.y],
                expected,
                "admitted native movement{} facing{before_facing:04x}",
                physical_step + 1
            );
            physical_step += 1;
        }
        let speed = plane
            .locomotor
            .as_ref()
            .unwrap()
            .fly_runtime()
            .unwrap()
            .current_speed();
        let paid = crate::sim::movement::air_movement::current_fly_speed(type_speed, speed);
        if step == 0 && paid == 0 {
            continue;
        }
        if step < native_paid.len() {
            assert_eq!(paid, native_paid[step], "native ramp step{}", step + 1);
            step += 1;
        }
        if step == 3 && restored.is_none() {
            // Save the live, non-dyadic acceleration state without changing it.
            let bytes = GameSnapshot::save(&sim, 0, 0, "Fly acceleration", 0);
            let mut loaded = GameSnapshot::load(&bytes).unwrap().sim;
            retain_process_state_for_load(
                &mut loaded.substrate.raw_cell_occupation,
                &mut loaded.session,
                &mut loaded.main_rng,
                &mut loaded.mapgen_rng,
                &mut loaded.map.resolved_terrain,
                &mut loaded.map.shared_cell_dummy,
                crate::sim::world::SnapshotProcessState::Live(&sim),
            );
            loaded.map.resolved_terrain = sim.map.resolved_terrain.clone();
            loaded.restore_after_snapshot_load().unwrap();
            let loaded_plane = loaded.entities().get(plane.stable_id()).unwrap();
            assert_eq!(
                ground_pose::object_location(loaded_plane, loaded.map.resolved_terrain.as_ref()),
                ground_pose::object_location(plane, sim.map.resolved_terrain.as_ref())
            );
            assert_eq!(
                loaded
                    .entities()
                    .get(plane.stable_id())
                    .unwrap()
                    .locomotor
                    .as_ref()
                    .unwrap()
                    .fly_runtime(),
                plane.locomotor.as_ref().unwrap().fly_runtime()
            );
            restored = Some(loaded);
        }
        if step == native_paid.len() && physical_step == native_paid.len() {
            return;
        }
    }
    panic!("ordinary Move must produce the complete nonzero speed ramp");
}

/// Fly's Power_Off (`0x004CFD20`) through Deactivate, as Ares EMP reaches
/// it on an aircraft at height 0: a Harrier given a destination spins at a
/// SpinRate of 20 to 30 either way. Unpowered, each Process's spin step
/// (`0x004CE5A0`) turns its PrimaryFacing by `SpinRate << 8` and steps
/// SpinRate one toward 0; once Reactivate powers it on, the next Process
/// ends the spin.
#[test]
fn a_harrier_powered_off_while_moving_spins_until_power_returns() {
    use crate::sim::world::FrameEffects;
    let Some(rules) = crate::rules::retail_ini_fixture::retail_unlayered_rules_with_art() else {
        return;
    };
    let mut sim = crate::sim::arena_fixture::rival_arena_with_size(&rules, 17, 128);
    let plane = sim
        .spawn_object("ORCA", "Americans", 50, 64, 0, &rules)
        .unwrap();
    sim.assign_aircraft_destination(
        plane,
        Some(NavTargetRef::Cell { rx: 100, ry: 64 }),
        &rules,
        &mut FrameEffects::default(),
    );
    sim.techno_deactivate(plane, &rules, &mut FrameEffects::default());
    let spin = |sim: &Simulation| {
        let entity = sim.entities().get(plane).unwrap();
        entity
            .locomotor
            .as_ref()
            .unwrap()
            .fly_runtime()
            .unwrap()
            .spin()
    };
    let facing = |sim: &Simulation| {
        let frame = sim.session.binary_frame();
        sim.entities()
            .get(plane)
            .unwrap()
            .body_facing
            .current(frame)
    };
    let step = |sim: &mut Simulation| {
        let grid = path_grid_snapshot(&sim.map.path_grid);
        sim.advance_tick(&[], Some(&rules), grid.as_deref(), None, 33);
    };
    let rate = spin(&sim).expect("a moving Fly spins");
    assert!((20..=30).contains(&rate.abs()), "{rate}");
    for turned in [rate, rate - rate.signum()] {
        let before = facing(&sim);
        step(&mut sim);
        assert_eq!(facing(&sim), before.wrapping_add((turned << 8) as u16));
        assert_eq!(spin(&sim), Some(turned - turned.signum()));
    }
    sim.techno_reactivate(plane, &rules);
    sim.apply_call_follow_ups(&rules, &mut FrameEffects::default());
    step(&mut sim);
    assert_eq!(spin(&sim), None);
}

/// Reactivate (`0x0070FBE0`) resets orders to Guard before Power_On, so the
/// re-target its null destination makes through Fly's Stop_Moving
/// (`0x004CCFD0`) reaches Move_To while the Fly is still unpowered, and
/// Move_To refuses it (`0x004CCD35`): a Fly heading elsewhere keeps its
/// destination.
#[test]
fn a_fly_reactivated_while_heading_elsewhere_keeps_its_destination() {
    use crate::sim::world::FrameEffects;
    let Some(rules) = crate::rules::retail_ini_fixture::retail_unlayered_rules_with_art() else {
        return;
    };
    let mut sim = crate::sim::arena_fixture::rival_arena_with_size(&rules, 17, 128);
    let plane = sim
        .spawn_object("ORCA", "Americans", 50, 64, 0, &rules)
        .unwrap();
    sim.assign_aircraft_destination(
        plane,
        Some(NavTargetRef::Cell { rx: 100, ry: 64 }),
        &rules,
        &mut FrameEffects::default(),
    );
    let destination = |sim: &Simulation| {
        sim.entities()
            .get(plane)
            .unwrap()
            .locomotor
            .as_ref()
            .unwrap()
            .fly_runtime()
            .unwrap()
            .destination()
    };
    let heading_for = destination(&sim);
    // Unpowered while it heads there: the base's flag (`0x0055A910`).
    sim.substrate
        .entities
        .get_mut(plane)
        .unwrap()
        .locomotor
        .as_mut()
        .unwrap()
        .power_off();
    sim.techno_reactivate(plane, &rules);
    sim.apply_call_follow_ups(&rules, &mut FrameEffects::default());
    assert_eq!(destination(&sim), heading_for);
    assert!(
        sim.entities()
            .get(plane)
            .unwrap()
            .locomotor
            .as_ref()
            .unwrap()
            .is_powered()
    );
}
