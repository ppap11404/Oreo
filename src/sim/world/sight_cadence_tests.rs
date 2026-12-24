//! Sight moves at reveal events only: a mover keeps the footprint its last
//! `UpdateReveal @ 0x0070AF50` stored until its next cell arrival (Unit
//! `0x0073AC74`, Infantry `0x0051A8EB`), not as the frame pass sees it
//! cross into a new cell.

use super::*;
use crate::sim::command::{Command, CommandEnvelope};
use crate::sim::house_diplomacy::make_ally;
use crate::sim::house_diplomacy::make_enemy;
use crate::sim::pathfinding::PathGrid;
use crate::sim::world::FrameEffects;
use crate::sim::world::command_schedule::take_due_commands;
use crate::sim::world::sim_frame_upkeep::install_fixture_path_grid;
use crate::sim::world::sim_map_services::set_input_delay_ticks;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::sim_state_access::set_playfield_size_height_for_test;

/// Retail rules on the flat arena, with a human Americans House.
fn retail_arena() -> Option<(Simulation, RuleSet, PathGrid)> {
    let rules = crate::rules::retail_ini_fixture::retail_unlayered_rules_with_art()?;
    let mut sim = Simulation::new();
    let grid = crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
    let owner = sim.intern("Americans");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 0, 10,
        ));
    sim.session.set_current_house_for_test(Some(owner));
    Some((sim, rules, grid))
}

/// Foot4DA710..4DA7AA refreshes ground edges after the sight pair, using
/// a full disc when physical height changed and an annulus otherwise.
#[test]
fn retail_harrier_flight_refreshes_sight_edges_and_retains_height_across_save() {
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
            .expect("stock power plants keep both skirmish houses alive");
    }
    let grid = sim.map.path_grid.clone();
    sim.advance_tick(&[], Some(&rules), grid.as_deref(), None, 33);
    let plane = sim
        .spawn_object("ORCA", "Americans", 50, 64, 0, &rules)
        .expect("a stock Harrier on open ground");
    let mut commands = vec![CommandEnvelope::new(
        owner,
        sim.session.tick(),
        Command::Move {
            entity_id: plane,
            target_rx: 100,
            target_ry: 64,
        },
    )];
    let mut previous_height = 0;
    let mut saw_changed_height = false;
    let mut saved_at_cruise = false;
    let mut repaired_ground_edge = false;
    for _ in 0..1200 {
        let entity = sim.entities().get(plane).expect("the Harrier stays alive");
        let timer = entity.seldom.sight_refresh_timers.timer(owner);
        let height = crate::sim::movement::air_movement::current_fly_height(
            entity,
            sim.map.resolved_terrain.as_ref(),
        );
        let before_ground = {
            let view = &sim.fog.by_owner_mut_for_test()[&owner];
            (0..128u16)
                .flat_map(|y| {
                    (0..128u16).map(move |x| view.map_cell_edge_cache_for_test((x, y)).0[0])
                })
                .collect::<Vec<_>>()
        };
        let grid = sim.map.path_grid.clone();
        let ((), trace) = trace_reveal_calls(|| {
            sim.advance_tick(&commands, Some(&rules), grid.as_deref(), None, 33);
        });
        commands = take_due_commands(&sim.session, &mut sim.pending_commands);
        if sim
            .entities()
            .get(plane)
            .unwrap()
            .seldom
            .sight_refresh_timers
            .timer(owner)
            == timer
        {
            continue;
        }
        assert!(height > 0, "the periodic high-flight refresh ran");
        let radius = sim.fog.source_sight(plane, owner).unwrap().radius;
        assert_eq!(radius, 8, "stock Harrier sight at this flight level");
        let inner = if previous_height == height { 5 } else { 0 };
        previous_height = height;
        assert_eq!(
            trace.border_scans.len(),
            1,
            "the Foot sight suffix must run"
        );
        let (origin, outer) = trace.border_scans[0];
        assert_eq!(outer, 11);
        let expected = vision::sight_border_cells(origin, outer, inner);
        assert_eq!(expected.len(), if inner == 0 { 369 } else { 308 });
        assert_eq!(trace.border_receivers, expected);
        assert_eq!(trace.walks.len(), 2);
        let walked: std::collections::BTreeSet<_> = trace.walks.iter().flatten().copied().collect();
        repaired_ground_edge |= trace.edge_visits == 0
            && expected
                .iter()
                .zip(&trace.border_ground_after)
                .any(|(cell, after)| {
                    !walked.contains(cell)
                        && before_ground[usize::from(cell.1) * 128 + usize::from(cell.0)] != *after
                });
        saw_changed_height |= inner == 0;
        if height == rules.general.flight_level && !saved_at_cruise {
            let retained = sim
                .entities()
                .get(plane)
                .unwrap()
                .seldom
                .sight_refresh_timers
                .clone();
            let bytes =
                crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "foot-flight-height", 0);
            sim = crate::sim::snapshot::GameSnapshot::load(&bytes)
                .unwrap()
                .sim;
            sim.restore_after_snapshot_load().unwrap();
            assert_eq!(
                sim.entities()
                    .get(plane)
                    .unwrap()
                    .seldom
                    .sight_refresh_timers,
                retained
            );
            saved_at_cruise = true;
        } else if saved_at_cruise && inner == 5 {
            assert!(saw_changed_height);
            assert!(
                repaired_ground_edge,
                "the border stored an edge outside both reveal walks"
            );
            return;
        }
    }
    panic!("the real Move flight must reach a stable-height refresh after save/load");
}

/// The cell source `id`'s own sight was last revealed around.
fn sight_origin(sim: &Simulation, id: u64) -> (u16, u16) {
    let owner = sim.substrate.entities.get(id).unwrap().owner();
    let admission = &sim.fog.sight_admissions_for_test()[&(id, owner)];
    (admission.origin.0, admission.origin.1)
}

/// A tank and an infantryman sent three cells east keep their sight where
/// it was while they cross into each next cell, and take it there when they
/// arrive: once per cell, in path order.
#[test]
fn a_movers_sight_moves_at_each_cell_arrival() {
    for kind in ["MTNK", "E1"] {
        let Some((mut sim, rules, grid)) = retail_arena() else {
            return;
        };
        let id = sim
            .spawn_object(kind, "Americans", 10, 10, 0, &rules)
            .unwrap();
        let owner = sim.substrate.entities.get(id).unwrap().owner();
        let order = CommandEnvelope::new(
            owner,
            sim.session.tick() + 1,
            Command::Move {
                entity_id: id,
                target_rx: 13,
                target_ry: 10,
            },
        );
        let _ = sim.advance_tick(&[order], Some(&rules), Some(&grid), None, 67);
        let mut origins = vec![sight_origin(&sim, id)];
        let mut trailed = false;
        for _ in 0..400 {
            let _ = sim.advance_tick(&[], Some(&rules), Some(&grid), None, 67);
            let entity = sim.substrate.entities.get(id).unwrap();
            let origin = sight_origin(&sim, id);
            trailed |= origin != (entity.position.rx(), entity.position.ry());
            if origins.last() != Some(&origin) {
                origins.push(origin);
            }
        }
        let entity = sim.substrate.entities.get(id).unwrap();
        assert_eq!(
            (entity.position.rx(), entity.position.ry()),
            (13, 10),
            "{kind}: precondition, it arrived"
        );
        assert!(trailed, "{kind}: its sight trails it into each next cell");
        assert_eq!(
            origins,
            [(10, 10), (11, 10), (12, 10), (13, 10)],
            "{kind}: one reveal per arrival"
        );
    }
}

/// The exact raw Type Sight zero test70AF87 precedes the admission latch;
/// it differs from a nonzero raw value even when VERA's safe map walk is empty.
/// The synthetic negative radius tests cache admission, not native traversal:
/// native567A63 indexes before its count table for a negative radius.
#[test]
fn exact_zero_sight_gate_differs_from_empty_walk_and_override() {
    let rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(
        "[VehicleTypes]\n0=ZERO\n1=NEGATIVE\n[ZERO]\nStrength=100\nSight=0\nSpeed=0\n\
         [NEGATIVE]\nStrength=100\nSight=-1\nSpeed=0\n",
    ))
    .unwrap();
    let mut sim = Simulation::new();
    crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
    sim.fog = vision::FogState::new(32, 32);
    let owner = sim.intern("Americans");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 0, 10,
        ));
    let zero = sim
        .spawn_object("ZERO", "Americans", 16, 16, 0, &rules)
        .unwrap();
    assert!(!sim.fog.sight_is_latched(zero, owner));
    assert!(!sim.fog.is_cell_revealed(owner, 16, 16));
    let negative = sim
        .spawn_object("NEGATIVE", "Americans", 24, 24, 0, &rules)
        .unwrap();
    let admission = &sim.fog.sight_admissions_for_test()[&(negative, owner)];
    assert!(admission.latched);
    assert_eq!(admission.radius, -1);
    assert!(admission.cells.is_empty());
    sim.refresh_object_sight(
        zero,
        &rules,
        3,
        &mut crate::sim::world::FrameEffects::default(),
    );
    assert!(sim.fog.sight_is_latched(zero, owner));
    assert_eq!(
        sim.fog.sight_admissions_for_test()[&(zero, owner)].radius,
        3
    );
    assert!(sim.fog.is_cell_revealed(owner, 16, 16));
    let held = sim.fog.sight_admissions_for_test()[&(zero, owner)].clone();
    let config = sight_reveal_config(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        &sim.houses,
        &rules,
    );
    refresh_sight_sources(
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &mut sim.substrate.discovery_follow_ups,
        &sim.interner,
        &sim.session,
        &mut sim.fog,
        &sim.house_alliances,
        &mut sim.houses,
        &mut sim.reveal_viewers,
        &sim.map.path_grid,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        &config,
        &rules,
    );
    assert_eq!(
        sim.fog.sight_admissions_for_test()[&(zero, owner)],
        held,
        "rawSight0 override remains active across projection frames"
    );
}

/// Native releases a Techno's sight only at its Limbo (`TechnoClass::Limbo`,
/// `0x006F6B06`, `0x006F6B16`): an infantry corpse keeps its sight through
/// its death sequence until the sequencer's UnInit.
#[test]
fn an_infantry_corpse_keeps_its_sight_until_its_uninit() {
    let art = crate::rules::ini_parser::IniFile::from_str(
        &crate::rules::retail_ini_fixture::GI_ART_EXCERPT.replace("Die1=134,15,0", "Die1=134,3,0"),
    );
    let ini = crate::sim::arena_fixture::clear_ground_ini(
        "[InfantryTypes]\n0=E1\n[VehicleTypes]\n[AircraftTypes]\n[BuildingTypes]\n\
         [E1]\nImage=GI\nStrength=100\nSpeed=4\nSight=5\n",
    );
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
    rules.install_art_data(crate::rules::art_data::ArtRegistry::from_ini(&art));
    let mut sim = Simulation::new();
    crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
    sim.fog = vision::FogState::new(32, 32);
    let owner = sim.intern("Americans");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 0, 10,
        ));
    let id = sim
        .spawn_object("E1", "Americans", 16, 16, 0, &rules)
        .unwrap();
    assert!(sim.fog.sight_is_latched(id, owner));
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .health
        .set_for_test(0);
    sim.begin_infantry_death_sequence(id, crate::sim::world::InfantryDeathSequence::Die1, &rules);
    let mut visits = 0;
    while sim
        .substrate
        .entities
        .get(id)
        .is_some_and(|corpse| corpse.lifecycle.object_alive())
    {
        assert!(
            sim.fog.sight_is_latched(id, owner),
            "visit {visits}: the corpse holds its sight"
        );
        sim.advance_tick(&[], Some(&rules), None, None, 100);
        visits += 1;
        assert!(visits < 10, "the three-frame Die1 ends");
    }
    assert!(visits > 1, "the corpse took visits");
    assert!(!sim.fog.sight_is_latched(id, owner));
}

/// A computer House added to the arena's House array.
fn add_computer_house(sim: &mut Simulation, name: &str) -> crate::sim::intern::InternedId {
    let id = sim.intern(name);
    let side = sim.houses.order().len() as u8;
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            id, side, None, false, 0, 10,
        ));
    id
}

/// #1886: an Unlimbo before `ScenarioClass::Post_Map_Init` publishes the
/// path grid tests its cells' line of sight against the levels the map read
/// gave them (`Cell+0x11B`, `0x00567CB5`), as one after it does, so the
/// first release after publication walks the cells the reveal walked and
/// leaves none of them in sight.
#[test]
fn a_reveal_before_navigation_publication_tests_the_cell_heights() {
    let Some((mut sim, rules, _)) = retail_arena() else {
        return;
    };
    sim.fog = vision::FogState::new(32, 32);
    let owner = sim.intern("Americans");
    let id = sim
        .spawn_object("MTNK", "Americans", 12, 16, 0, &rules)
        .unwrap();
    let flat = sim.fog.sight_admission(id, owner).unwrap().cells.clone();
    sim.techno_limbo_with_rules(id, &rules);
    // A cliff east of the tank, read with the map, before navigation is
    // published.
    let terrain = sim.map.resolved_terrain.as_mut().unwrap();
    for y in 0..32 {
        terrain.cell_mut_for_test(15, y).unwrap().level = 8;
    }
    sim.map.path_grid = None;
    sim.reveal_entity_with_context(id, UninitContext::new(&rules));
    assert!(!sim.substrate.entities.get(id).unwrap().lifecycle.in_limbo());
    let early = sim.fog.sight_admission(id, owner).unwrap().cells.clone();
    assert_ne!(early, flat, "the cliff hides cells before publication");
    let grid = PathGrid::from_resolved_terrain(sim.map.resolved_terrain.as_ref().unwrap());
    install_fixture_path_grid(&mut sim.map.path_grid, Some(&grid));
    sim.refresh_object_sight(
        id,
        &rules,
        0,
        &mut crate::sim::world::FrameEffects::default(),
    );
    assert_eq!(
        sim.fog.sight_admission(id, owner).unwrap().cells,
        early,
        "the same cells after publication"
    );
    sim.techno_limbo_with_rules(id, &rules);
    let config = sight_reveal_config(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        &sim.houses,
        &rules,
    );
    refresh_sight_sources(
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &mut sim.substrate.discovery_follow_ups,
        &sim.interner,
        &sim.session,
        &mut sim.fog,
        &sim.house_alliances,
        &mut sim.houses,
        &mut sim.reveal_viewers,
        &sim.map.path_grid,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        &config,
        &rules,
    );
    for y in 0..32 {
        for x in 0..32 {
            assert!(!sim.fog.is_cell_visible(owner, x, y), "({x}, {y})");
        }
    }
}

/// `TechnoClass::ChangeOwner @ 0x007014A0` moves an object's sight within
/// the call: its ReReveal before the owner store (`0x0070172F`) takes it
/// off the old owner's map, and its UpdateReveal (`0x0070187B`) would open
/// it on the new owner's, which a computer house does not have.
#[test]
fn an_owner_change_moves_the_sight_to_the_new_owner_within_the_call() {
    let Some((mut sim, rules, _)) = retail_arena() else {
        return;
    };
    sim.fog = vision::FogState::new(32, 32);
    let americans = sim.intern("Americans");
    let russians = add_computer_house(&mut sim, "Russians");
    let id = sim
        .spawn_object("MTNK", "Americans", 16, 16, 0, &rules)
        .unwrap();
    assert!(sim.fog.sight_is_latched(id, americans));
    sim.change_owner_with_rules(id, russians, &rules, None, &mut FrameEffects::default());
    assert!(!sim.fog.sight_is_latched(id, americans), "0x0070172F");
    assert!(!sim.fog.is_cell_visible(americans, 16, 16));
    // 0x0070187B's UpdateReveal passes the computer owner to RevealArea,
    // whose gate opens no map for it: it is no client.
    assert!(!sim.fog.sight_is_latched(id, russians));
    assert!(!sim.fog.by_owner().contains_key(&russians));
}

/// MakeAlly and MakeEnemy bracket their ally-bit write with the map
/// callbacks (`0x004ADEE0` before it, at `0x004F9B9A`/`0x004F9FD8`;
/// `0x004ADCD0` after it, at `0x004F9F4F`/`0x004FA1E3`), whose
/// allied-Building arm alone takes another House's object (`0x004ADDA6`,
/// `0x004ADF7D`). A Building's sight leaves the map of a House an alliance
/// break stops counting as an ally within the call, and opens there again
/// within the next alliance's call, that release having cleared its latch
/// (`0x0070B202`). A mobile takes no sight callback: its sight reaches the
/// ally's map at its next reveal event, and no frame pass replaces the
/// footprint its last one stored.
#[test]
fn an_alliance_moves_the_allys_building_sight_within_the_call() {
    let Some((mut sim, rules, _)) = retail_arena() else {
        return;
    };
    sim.fog = vision::FogState::new(32, 32);
    let americans = sim.intern("Americans");
    let russians = add_computer_house(&mut sim, "Russians");
    // Can_Ally refuses an alliance that leaves no live enemy.
    add_computer_house(&mut sim, "Confederation");
    let standing = sim
        .spawn_object("NAPOWR", "Russians", 22, 8, 0, &rules)
        .unwrap();
    let tank = sim
        .spawn_object("MTNK", "Russians", 8, 22, 0, &rules)
        .unwrap();
    // The Spy Plane's kind of reveal: a radius that replaces its Sight=.
    sim.refresh_object_sight(
        tank,
        &rules,
        7,
        &mut crate::sim::world::FrameEffects::default(),
    );
    let tank_source = sim
        .fog
        .source_sight(tank, americans)
        .expect("the American logical client ran UpdateReveal before its map gate");
    assert_eq!(tank_source.radius, 7);
    assert!(
        !sim.fog.by_owner().contains_key(&russians),
        "a computer house has no map (0x00567AB0..0x00567B12)"
    );
    assert!(!sim.fog.sight_is_latched(standing, americans));
    let american_source = sim
        .fog
        .source_sight(standing, americans)
        .expect("the American logical client ran UpdateReveal before its map gate");
    assert!(american_source.latched);
    assert!(sim.fog.sight_admission(standing, americans).is_none());
    let owner_origin = american_source.origin;

    make_ally(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        &mut sim.substrate,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.object_placement_scope,
        &mut sim.fog,
        &mut sim.house_alliances,
        &mut sim.sound_events,
        &sim.projectiles,
        &sim.team_script_vm,
        &mut sim.houses,
        &mut sim.reveal_viewers,
        &sim.map,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        russians,
        americans,
        &rules,
        None,
        &mut FrameEffects::default(),
        false,
    );
    sim.apply_call_follow_ups_for_test(&rules);
    assert_eq!(
        sim.fog.source_sight(standing, americans),
        Some(american_source),
        "MakeAlly cannot reopen a source already latched for that client"
    );
    assert!(
        sim.fog.sight_admission(standing, americans).is_none(),
        "UpdateReveal @0x0070AF50 returns at +0x250 before RevealArea"
    );
    assert!(
        !sim.fog
            .is_cell_visible(americans, owner_origin.0, owner_origin.1)
    );
    // The re-admission gives a computer House's non-Building only its gap
    // callback (`0x004ADE2D..0x004ADEBF`).
    assert!(!sim.fog.sight_is_latched(tank, americans));
    let config = sight_reveal_config(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        &sim.houses,
        &rules,
    );
    refresh_sight_sources(
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &mut sim.substrate.discovery_follow_ups,
        &sim.interner,
        &sim.session,
        &mut sim.fog,
        &sim.house_alliances,
        &mut sim.houses,
        &mut sim.reveal_viewers,
        &sim.map.path_grid,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        &config,
        &rules,
    );
    assert!(
        !sim.fog.sight_is_latched(tank, americans),
        "the frame pass reveals nothing"
    );
    assert_eq!(
        sim.fog.source_sight(tank, americans),
        Some(tank_source),
        "the frame pass keeps the last reveal's source"
    );

    // A plant placed while the alliance stands opens on the ally's map at
    // its Unlimbo: RevealArea's house gate admits the ally under
    // `AllyReveal=` (`0x00567AEF`).
    let plant = sim
        .spawn_object("NAPOWR", "Russians", 22, 22, 0, &rules)
        .unwrap();
    let origin = sim.fog.sight_admission(plant, americans).unwrap().origin;
    assert!(sim.fog.sight_is_latched(plant, americans));
    assert!(sim.fog.is_cell_visible(americans, origin.0, origin.1));

    let ((), release_trace) = trace_reveal_calls(|| {
        make_enemy(
            sim.playfield_bounds(),
            sim.playfield_size_height(),
            sim.object_placement_scope_depth(),
            &mut sim.substrate,
            &sim.interner,
            &sim.session,
            &mut sim.fog,
            &mut sim.house_alliances,
            &mut sim.sound_events,
            &sim.projectiles,
            &sim.team_script_vm,
            &mut sim.houses,
            &mut sim.reveal_viewers,
            &sim.map.path_grid,
            &sim.map.resolved_terrain,
            &sim.map.shared_cell_dummy,
            &mut sim.dirty_cells,
            &mut sim.power_states,
            &sim.trigger_runtime,
            russians,
            americans,
            &rules,
            &mut FrameEffects::default(),
            false,
        );
    });
    assert!(
        release_trace
            .walks
            .iter()
            .any(|cells| cells.contains(&(owner_origin.0, owner_origin.1))),
        "the latched American source releases its cached area even without an American contribution receipt"
    );
    assert!(!sim.fog.source_sight_is_latched(standing, americans));
    assert!(
        !sim.fog.sight_is_latched(plant, americans),
        "0x004F9FD8's release precedes the bit write"
    );
    assert!(!sim.fog.is_cell_visible(americans, origin.0, origin.1));

    make_ally(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        &mut sim.substrate,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.object_placement_scope,
        &mut sim.fog,
        &mut sim.house_alliances,
        &mut sim.sound_events,
        &sim.projectiles,
        &sim.team_script_vm,
        &mut sim.houses,
        &mut sim.reveal_viewers,
        &sim.map,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        russians,
        americans,
        &rules,
        None,
        &mut FrameEffects::default(),
        false,
    );
    sim.apply_call_follow_ups_for_test(&rules);
    assert!(
        sim.fog.sight_is_latched(plant, americans),
        "0x004ADDE4 passes UpdateReveal's latch test"
    );
    assert!(sim.fog.is_cell_visible(americans, origin.0, origin.1));
    assert!(!sim.fog.sight_is_latched(tank, americans));
}

/// The map release at a mobile's next arrival still passes through
/// `RevealArea @ 0x005678E0`; after MakeEnemy its former ally fails that
/// house gate, so the previous footprint remains counted there.
#[test]
fn an_ex_ally_keeps_a_mobile_footprint_after_its_next_cell_arrival() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = retail.rules;
    assert!(rules.general.allies_allowed);
    assert!(rules.general.ally_reveal);
    let mut sim = Simulation::new();
    let grid = crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
    let americans = sim.intern("Americans");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            americans, 0, None, true, 0, 10,
        ));
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::Skirmish);
    sim.session.set_current_house_for_test(Some(americans));
    sim.fog = vision::FogState::new(32, 32);
    let russians = add_computer_house(&mut sim, "Russians");
    add_computer_house(&mut sim, "Confederation");

    let tank = sim
        .spawn_object("MTNK", "Russians", 10, 10, 0, &rules)
        .unwrap();
    make_ally(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        &mut sim.substrate,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.object_placement_scope,
        &mut sim.fog,
        &mut sim.house_alliances,
        &mut sim.sound_events,
        &sim.projectiles,
        &sim.team_script_vm,
        &mut sim.houses,
        &mut sim.reveal_viewers,
        &sim.map,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        russians,
        americans,
        &rules,
        None,
        &mut FrameEffects::default(),
        false,
    );
    sim.apply_call_follow_ups_for_test(&rules);
    let arrive = |sim: &mut Simulation| {
        let entity = sim.substrate.entities.get_mut(tank).unwrap();
        entity
            .position
            .set_rx_for_test(entity.position.rx().saturating_add(1));
        sim.per_cell_process(
            tank,
            crate::sim::movement::PerCellReason::Arrival,
            &rules,
            None,
            &mut FrameEffects::default(),
        )
        .unwrap();
    };
    let _ = sim.advance_tick(&[], Some(&rules), Some(&grid), None, 67);
    arrive(&mut sim);
    let old_sight = sim
        .fog
        .sight_admission(tank, americans)
        .expect("the allied mobile's arrival reveals to the human map")
        .clone();
    let old_cell = (old_sight.origin.0, old_sight.origin.1);
    assert!(sim.fog.source_sight_is_latched(tank, americans));
    assert!(sim.fog.is_cell_visible(americans, old_cell.0, old_cell.1));

    make_enemy(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &sim.interner,
        &sim.session,
        &mut sim.fog,
        &mut sim.house_alliances,
        &mut sim.sound_events,
        &sim.projectiles,
        &sim.team_script_vm,
        &mut sim.houses,
        &mut sim.reveal_viewers,
        &sim.map.path_grid,
        &sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        russians,
        americans,
        &rules,
        &mut FrameEffects::default(),
        false,
    );
    assert!(
        sim.fog.is_cell_visible(americans, old_cell.0, old_cell.1),
        "MakeEnemy's mobile arm leaves the prior map footprint"
    );
    assert!(sim.fog.source_sight_is_latched(tank, americans));

    let owner_plane = &sim.fog.by_owner()[&americans];
    let old_index =
        usize::from(old_cell.1) * usize::from(sim.fog.width()) + usize::from(old_cell.0);
    let old_allied_sources = owner_plane.shroud_knowledge_raw()[old_index].allied_sources();
    assert!(old_allied_sources > 0);

    arrive(&mut sim);
    assert!(sim.fog.source_sight_is_latched(tank, americans));
    assert!(
        sim.fog.sight_admission(tank, americans).is_none(),
        "the rejected release retires its contribution index while the next UpdateReveal still latches"
    );
    assert!(
        sim.fog.is_cell_visible(americans, old_cell.0, old_cell.1),
        "native ReReveal's rejected former-ally area walk leaves old sight counted"
    );
    let config = sight_reveal_config(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        &sim.houses,
        &rules,
    );
    refresh_sight_sources(
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &mut sim.substrate.discovery_follow_ups,
        &sim.interner,
        &sim.session,
        &mut sim.fog,
        &sim.house_alliances,
        &mut sim.houses,
        &mut sim.reveal_viewers,
        &sim.map.path_grid,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        &config,
        &rules,
    );
    assert!(sim.fog.is_cell_visible(americans, old_cell.0, old_cell.1));
    assert_eq!(
        sim.fog.by_owner()[&americans].shroud_knowledge_raw()[old_index].allied_sources(),
        old_allied_sources,
        "the abandoned map contribution survives frame rebuilds without another source count"
    );
}

/// Playfield promotion (`0x006F511A`) follows the arrival's reveal (Unit
/// `0x0073AC74`), which the stored playfield byte refuses: a tank that
/// drives into the playfield opens its sight at its next arrival.
#[test]
fn a_tank_promoted_into_the_playfield_reveals_at_its_next_arrival() {
    let Some((mut sim, rules, grid)) = retail_arena() else {
        return;
    };
    sim.fog = vision::FogState::new(32, 32);
    let owner = sim.intern("Americans");
    let id = sim
        .spawn_object("MTNK", "Americans", 10, 10, 0, &rules)
        .unwrap();
    // Fixture: a tank Unlimboed off the playfield, whose stored byte refused
    // its Unlimbo reveal.
    release_object_sight_with_context(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &mut sim.substrate.discovery_follow_ups,
        &sim.interner,
        &sim.session,
        &mut sim.fog,
        &sim.house_alliances,
        &mut sim.houses,
        &sim.reveal_viewers,
        &sim.map.path_grid,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        id,
        UninitContext::new(&rules),
    );
    sim.fog.forget_sight_source(id);
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .set_in_playfield(false);
    let order = CommandEnvelope::new(
        owner,
        sim.session.tick() + 1,
        Command::Move {
            entity_id: id,
            target_rx: 13,
            target_ry: 10,
        },
    );
    let _ = sim.advance_tick(&[order], Some(&rules), Some(&grid), None, 67);
    let (mut promoted_at, mut sight_at) = (None, None);
    for _ in 0..400 {
        let _ = sim.advance_tick(&[], Some(&rules), Some(&grid), None, 67);
        let entity = sim.substrate.entities.get(id).unwrap();
        if entity.in_playfield() && promoted_at.is_none() {
            promoted_at = Some((entity.position.rx(), entity.position.ry()));
        }
        if sim.fog.sight_is_latched(id, owner) {
            sight_at = Some(sight_origin(&sim, id));
            break;
        }
    }
    assert_eq!(promoted_at, Some((11, 10)), "promoted at its first arrival");
    assert_eq!(sight_at, Some((12, 10)), "its sight opens at the next one");
}
