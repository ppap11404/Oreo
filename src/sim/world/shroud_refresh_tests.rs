//! Native cache→Notify→virtual discovery consumers on supplied original cells.
use super::*;
use crate::map::entities::EntityCategory;
use crate::sim::combat::Health;
use crate::sim::game_entity::GameEntity;
use crate::sim::house_state::HouseState;
use crate::sim::intern::InternedId;
use crate::sim::movement::locomotor::MovementLayer;
use crate::sim::occupancy::CellListInsertion;
use crate::sim::world::sim_map_services::install_playfield_from_map_header;
use crate::sim::world::sim_state_access::install_resolved_terrain_for_new_map;
use serde_json::{Value, json};
fn actor(
    sim: &mut Simulation,
    owner: InternedId,
    cell: (u16, u16),
    offset: (i32, i32),
    category: EntityCategory,
) -> u64 {
    let typ = sim
        .interner
        .intern(if category == EntityCategory::Structure {
            "GTGCAN"
        } else {
            "E1"
        });
    let mut entity = GameEntity::new_at_frame_for_test(
        sim.substrate.allocate_stable_id(),
        cell.0,
        cell.1,
        0,
        0,
        owner,
        Health::new(100),
        typ,
        category,
        0,
        0,
        false,
        0,
    );
    entity
        .position
        .set_sub_x_for_test(crate::util::fixed_math::SimFixed::from_num(offset.0));
    entity
        .position
        .set_sub_y_for_test(crate::util::fixed_math::SimFixed::from_num(offset.1));
    // The corpus executes original6F322F before the callback corridor.
    // This is its declared constructor prestate, not an alternative producer.
    entity
        .seldom
        .discovery
        .set_owned_by_current_house_for_test(Some(owner) == sim.session.current_house());
    sim.substrate.entities.insert(entity)
}

fn put(sim: &mut Simulation, id: u64, cell: (u16, u16), upper: bool) {
    sim.substrate.occupancy.add(
        cell.0,
        cell.1,
        id,
        if upper {
            MovementLayer::Bridge
        } else {
            MovementLayer::Ground
        },
        None,
        CellListInsertion::from_category(sim.substrate.entities.get(id).unwrap().category()),
    );
    sim.discover_by_player(id, Some(cell), UninitContext::default());
}

fn discovery(sim: &Simulation, id: u64) -> Value {
    let h = sim.substrate.entities.get(id).unwrap().seldom.discovery;
    json!([
        u8::from(h.owned_by_current_house()),
        u8::from(h.discovered_by_current_house()),
        u8::from(h.discovered_by_other_house())
    ])
}

/// `MapClass::RevealEntireMap @ 0x00577F30` on a map Size: the CellIterator
/// walk (`0x00578350`/`0x00578290`) explores exactly the Size diamond, and
/// each cell's CellChangeNotify runs before the next cell: radar terrain
/// marks in walk order and the discovery of a resident on unseen ground.
#[test]
fn reveal_entire_map_walks_the_size_diamond_and_notifies_each_cell() {
    let mut sim = Simulation::with_seed(31);
    let player = sim.interner.intern("Player");
    let other = sim.interner.intern("Other");
    sim.session.set_current_house_for_test(Some(player));
    // A campaign CellPUT discovers only on unshrouded ground, so the resident
    // stays undiscovered until the walk reaches its cell.
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(false));
    for (owner, human) in [(player, true), (other, false)] {
        sim.houses
            .register(HouseState::new(owner, 0, None, human, 0, 10));
    }
    // A Size 6x4 diamond spans rx and ry 1..=9; 10x10 storage ends the walk
    // at the first cell past it, as an allocated map does.
    let (width, height) = (6u32, 4u32);
    let side = (width + height) as u16;
    install_resolved_terrain_for_new_map(
        &mut sim.terrain_objects,
        &mut sim.houses,
        &mut sim.movement_pass_cache,
        &mut sim.map.resolved_terrain,
        &mut sim.map.shared_cell_dummy,
        &mut sim.map.real_cell_bridge_flags_0x1180,
        &mut sim.map.dynamic_terrain_cells,
        &mut sim.map.ice_cracks,
        crate::map::resolved_terrain::test_grid(
            side,
            side,
            crate::map::resolved_terrain::test_flat_cell,
        ),
    );
    sim.fog = crate::sim::vision::FogState::new(side, side);
    install_playfield_from_map_header(
        &mut sim.playfield_bounds,
        &mut sim.playfield_size_height,
        &mut sim.playfield_revision,
        &crate::map::map_file::MapHeader {
            theater: "TEMPERATE".to_string(),
            fill: "Clear".to_string(),
            level: 0,
            width,
            height,
            local_left: 0,
            local_top: 0,
            local_width: width,
            local_height: height,
        },
    );
    let walk: Vec<(u16, u16)> = sim
        .map
        .resolved_terrain
        .as_ref()
        .unwrap()
        .native_cell_iterator(width as i32)
        .map(|cell| (cell.rx, cell.ry))
        .collect();
    assert_eq!(walk.len(), 4 * (2 * 6 - 1));
    let resident = actor(
        &mut sim,
        other,
        walk[20],
        (128, 128),
        EntityCategory::Infantry,
    );
    put(&mut sim, resident, walk[20], false);
    assert_eq!(discovery(&sim, resident), json!([0, 0, 0]));
    assert!(sim.dirty_cells.radar().is_empty());

    let ((), calls) = trace_reveal_calls(|| {
        reveal_entire_map(
            sim.playfield_bounds(),
            sim.playfield_size_height(),
            sim.object_placement_scope_depth(),
            &sim.substrate.occupancy,
            &mut sim.substrate.entities,
            &mut sim.substrate.discovery_follow_ups,
            &sim.interner,
            &sim.session,
            &mut sim.fog,
            &mut sim.houses,
            sim.map.resolved_terrain.as_ref(),
            &mut sim.map.native_allocated_cell_cursor,
            &mut sim.dirty_cells,
            &mut sim.power_states,
            &sim.trigger_runtime,
            Some(player),
            UninitContext::default(),
        )
    });

    for &(rx, ry) in &walk {
        assert!(sim.fog.is_cell_revealed(player, rx, ry), "{rx},{ry}");
    }
    for (rx, ry) in [(0, 0), (9, 0), (0, 9), (9, 9)] {
        assert!(!sim.fog.is_cell_revealed(player, rx, ry), "{rx},{ry}");
    }
    // On flat ground only CellChangeNotify's first diagonal rung, the cell
    // itself, passes the height test.
    assert_eq!(
        calls.discovery_queries,
        walk.iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
    );
    let (_, marks) = sim
        .dirty_cells
        .take_radar_visibility()
        .take_for(Some(player));
    assert!(sim.fog.take_radar_refreshes().contains(&player));
    assert_eq!(marks, walk.iter().copied().collect());
    assert_eq!(discovery(&sim, resident), json!([0, 1, 0]));
}

#[test]
fn initial_house_sight_pending_survives_snapshot_and_current_house_change() {
    use crate::sim::snapshot::GameSnapshot;
    let mut sim = Simulation::new();
    let player = sim.interner.intern("Player");
    let other = sim.interner.intern("Other");
    for owner in [player, other] {
        sim.houses
            .register(HouseState::new(owner, 0, None, true, 0, 10));
    }
    sim.session.set_current_house_for_test(Some(player));
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    for consumed in [false, true] {
        if consumed {
            update_initial_house_sight(
                sim.playfield_bounds(),
                sim.playfield_size_height(),
                sim.object_placement_scope_depth(),
                &mut sim.substrate,
                &sim.interner,
                &sim.session,
                &mut sim.fog,
                &sim.house_alliances,
                &mut sim.houses,
                &sim.reveal_viewers,
                &sim.map.path_grid,
                &sim.map.resolved_terrain,
                &mut sim.dirty_cells,
                &mut sim.power_states,
                &sim.trigger_runtime,
                player,
                UninitContext::default(),
            );
        }
        let before = sim.state_hash();
        let bytes = GameSnapshot::save(&sim, 0, 0, "initial-house-sight", 0);
        let mut restored = GameSnapshot::load(&bytes).unwrap().sim;
        assert_eq!(restored.state_hash(), before);
        assert_eq!(
            restored.houses[&player].initial_sight_refresh_pending(),
            !consumed
        );
        assert!(restored.houses[&other].initial_sight_refresh_pending());
        update_initial_house_sight(
            restored.playfield_bounds(),
            restored.playfield_size_height(),
            restored.object_placement_scope_depth(),
            &mut restored.substrate,
            &restored.interner,
            &restored.session,
            &mut restored.fog,
            &restored.house_alliances,
            &mut restored.houses,
            &restored.reveal_viewers,
            &restored.map.path_grid,
            &restored.map.resolved_terrain,
            &mut restored.dirty_cells,
            &mut restored.power_states,
            &restored.trigger_runtime,
            other,
            UninitContext::default(),
        );
        assert_eq!(
            restored.state_hash(),
            before,
            "nonlocal House cannot consume its flag"
        );
        update_initial_house_sight(
            restored.playfield_bounds(),
            restored.playfield_size_height(),
            restored.object_placement_scope_depth(),
            &mut restored.substrate,
            &restored.interner,
            &restored.session,
            &mut restored.fog,
            &restored.house_alliances,
            &mut restored.houses,
            &restored.reveal_viewers,
            &restored.map.path_grid,
            &restored.map.resolved_terrain,
            &mut restored.dirty_cells,
            &mut restored.power_states,
            &restored.trigger_runtime,
            player,
            UninitContext::default(),
        );
        if !consumed {
            assert_ne!(restored.state_hash(), before, "pending flag is hashed");
        }
        restored.session.set_current_house_for_test(Some(other));
        update_initial_house_sight(
            restored.playfield_bounds(),
            restored.playfield_size_height(),
            restored.object_placement_scope_depth(),
            &mut restored.substrate,
            &restored.interner,
            &restored.session,
            &mut restored.fog,
            &restored.house_alliances,
            &mut restored.houses,
            &restored.reveal_viewers,
            &restored.map.path_grid,
            &restored.map.resolved_terrain,
            &mut restored.dirty_cells,
            &mut restored.power_states,
            &restored.trigger_runtime,
            other,
            UninitContext::default(),
        );
        assert!(!restored.houses[&other].initial_sight_refresh_pending());
        let after = restored.state_hash();
        update_initial_house_sight(
            restored.playfield_bounds(),
            restored.playfield_size_height(),
            restored.object_placement_scope_depth(),
            &mut restored.substrate,
            &restored.interner,
            &restored.session,
            &mut restored.fog,
            &restored.house_alliances,
            &mut restored.houses,
            &restored.reveal_viewers,
            &restored.map.path_grid,
            &restored.map.resolved_terrain,
            &mut restored.dirty_cells,
            &mut restored.power_states,
            &restored.trigger_runtime,
            other,
            UninitContext::default(),
        );
        assert_eq!(restored.state_hash(), after, "repeat is inert");
    }
}

/// `0x005678E0`'s house gate (`0x00567AB0..0x00567B12`) still receives the
/// source's reveal even when it rejects the Owner: the call returns at
/// `0x00567D88` before any cell, so the client's map is entered once and
/// changes nothing (vera20k#3900).
#[test]
fn a_rejected_owner_still_enters_the_client_map_once() {
    use crate::rules::ini_parser::IniFile;
    let rules = crate::rules::ruleset::RuleSet::from_ini(&IniFile::from_str(
        "[General]\n[VehicleTypes]\n0=TANK\n[InfantryTypes]\n[BuildingTypes]\n\
         [AircraftTypes]\n[TANK]\nStrength=300\nSight=6\n",
    ))
    .expect("rejected-owner fixture rules");
    let mut sim = Simulation::with_seed(7);
    let player = sim.interner.intern("Player");
    let enemy = sim.interner.intern("Enemy");
    sim.session.set_current_house_for_test(Some(player));
    for (owner, human) in [(player, true), (enemy, false)] {
        sim.houses
            .register(HouseState::new(owner, 0, None, human, 0, 10));
    }
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    sim.fog = crate::sim::vision::FogState::new(32, 32);
    let id = sim
        .spawn_object("TANK", "Enemy", 8, 8, 0, &rules)
        .expect("the computer house's tank");
    let ((), trace) = trace_reveal_calls(|| {
        reveal_uncached_object_sight(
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
            &mut sim.reveal_viewers,
            &sim.map.path_grid,
            &sim.map.resolved_terrain,
            &mut sim.dirty_cells,
            &mut sim.power_states,
            &sim.trigger_runtime,
            id,
            false,
            false,
            None,
            UninitContext::new(&rules),
        );
    });
    assert_eq!(trace.map_calls, 1, "the rejected call still happens");
    assert!(trace.notifications.is_empty(), "and writes no cell");
    assert!(
        !sim.fog.is_cell_visible(player, 8, 8),
        "a computer house opens no client map"
    );
}
