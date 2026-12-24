//! Bridge tests: spawn height on bridges, destroyed bridge arms, structural and
//! concrete bridge collapse (damage dispatch, fallout, determinism, navigation and
//! snapshot) and water movers passing under a structural bridge.

use super::*;
use crate::sim::mission::mega_mission::foot_continue_mega_mission;
use crate::sim::world::sim_construction::resolve_type_handles;
use crate::sim::world::sim_navigation_rebuild::finish_terrain_navigation_changes;
use crate::sim::world::sim_navigation_rebuild::rebuild_caches_after_load;
use crate::sim::world::sim_navigation_rebuild::rebuild_dynamic_navigation;
use crate::sim::world::sim_state_access::install_resolved_terrain_for_new_map;

fn single_bridge_cell(rx: u16, ry: u16, deck_level: u8) -> ResolvedTerrainGrid {
    let mut cells = Vec::new();
    for y in 0..=ry {
        for x in 0..=rx {
            cells.push(crate::map::resolved_terrain::ResolvedTerrainCell {
                has_bridge_deck: x == rx && y == ry,
                bridge_walkable: x == rx && y == ry,
                bridge_transition: x == rx && y == ry,
                bridge_deck_level: if x == rx && y == ry { deck_level } else { 0 },
                ..crate::map::resolved_terrain::test_flat_cell(x, y)
            });
        }
    }
    ResolvedTerrainGrid::from_cells(rx + 1, ry + 1, cells)
}

/// Structural deck fixture for the576BA0 ->47E040 damage path, matching
/// bridge_body_publication's native anchor25/state15 collapse input.
/// All four deck slots come from the actual direction6 flag stamp; their
/// overlay fields come back in the returned grid.
fn structural_bridge_for_damage_dispatch() -> (
    ResolvedTerrainGrid,
    BridgeRuntimeState,
    crate::sim::overlay_grid::OverlayGrid,
) {
    use crate::map::bridge_facts::{BridgeFlagStamp, BridgeStampFamily};
    let mut terrain = ResolvedTerrainGrid::from_cells(
        10,
        10,
        (0..10)
            .flat_map(|y| (0..10).map(move |x| common_raw_test_terrain_cell(x, y, 0, false)))
            .collect(),
    );
    terrain.apply_runtime_bridge_mark_stamp(
        BridgeFlagStamp::new((5, 5), 6, true),
        BridgeStampFamily::Nesw,
    );
    // The constructing setter's four slot visits store state 9 (direction
    // 6); the anchor then carries overlay 25 at state 15.
    let mut overlays = crate::sim::overlay_grid::OverlayGrid::new(10, 10);
    for x in [3, 4, 6] {
        overlays.cell_mut_for_test(x, 5).overlay_data = 9;
    }
    let anchor = overlays.cell_mut_for_test(5, 5);
    anchor.overlay_id = Some(25);
    anchor.overlay_data = 15;
    let state = BridgeRuntimeState::from_resolved_terrain(&terrain, true, 15);
    for x in 3..=6 {
        assert!(
            terrain
                .cell(x, 5)
                .unwrap()
                .bridge_facts
                .has_structural_bridge()
        );
    }
    (terrain, state, overlays)
}

/// Supplied structural47DD70 callback input with a real direction6 stamp.
/// Ground variants exercise DropIn without selecting a concrete overlay driver.
fn structural_bridge_for_fallout(
    ground_level: u8,
    water_below: bool,
) -> (ResolvedTerrainGrid, BridgeRuntimeState) {
    use crate::rules::terrain_rules::{LandType, SpeedCostProfile};
    let (mut terrain, _, _) = structural_bridge_for_damage_dispatch();
    for x in 3..=6 {
        let cell = terrain.cell_mut_for_test(x, 5).unwrap();
        cell.level = ground_level;
        cell.bridge_deck_level = ground_level + 4;
        if water_below {
            let costs = SpeedCostProfile {
                float: Some(crate::util::native_x87::NativeF32Bits::ONE),
                winged: Some(crate::util::native_x87::NativeF32Bits::ONE),
                ..Default::default()
            };
            cell.land_type = LandType::Water.as_index();
            cell.speed_costs = costs;
            cell.zone_type = 4;
            cell.ground_walk_blocked = true;
            cell.base_ground_walk_blocked = true;
            cell.base_build_blocked = true;
            cell.base_land_type = LandType::Water.as_index();
            cell.base_speed_costs = costs;
        }
    }
    let state = BridgeRuntimeState::from_resolved_terrain(&terrain, true, 15);
    (terrain, state)
}

fn assert_structural_bridge_collapsed(sim: &Simulation) {
    for x in 3..=6 {
        let cell = sim
            .map
            .resolved_terrain
            .as_ref()
            .unwrap()
            .cell(x, 5)
            .unwrap();
        assert_eq!(cell.bridge_facts.raw_flags, 0x400, "collapsed cell({x},5)");
        assert_eq!(
            sim.map
                .overlay_grid
                .as_ref()
                .unwrap()
                .cell(x, 5)
                .overlay_data,
            0
        );
        assert!(!cell.has_bridge_deck);
        assert!(!cell.bridge_walkable);
        assert!(!cell.bridge_transition);
        assert!(!cell.bridge_facts.has_structural_bridge());
        let published = sim.path_grid().unwrap().cell(x, 5).unwrap();
        assert!(!published.bridge_walkable);
        assert!(!published.transition);
    }
    assert_eq!(
        sim.map.overlay_grid.as_ref().unwrap().cell(5, 5).overlay_id,
        None,
        "the structural body clears its anchor overlay"
    );
}

/// ReadUnits `0x007434F3..0x00743510` writes OnBridge from HIGH and places
/// the unit at ground + `0xB1D0AC`, with or without HasBridge and independent
/// of the navigation fixture's cached deck level 3. Original controls:
/// anytown_damage/unit_unlimbo.json authored_rows.
#[test]
fn test_spawn_from_map_high_unit_uses_native_ground_plus_bridge_height() {
    let raised_corner = ResolvedTerrainGrid::from_cells(
        6,
        6,
        (0..6u16)
            .flat_map(|ry| {
                (0..6u16).map(
                    move |rx| crate::map::resolved_terrain::ResolvedTerrainCell {
                        level: u8::from((rx, ry) == (5, 5)),
                        ..crate::map::resolved_terrain::test_flat_cell(rx, ry)
                    },
                )
            })
            .collect(),
    );
    for (resolved, z, z_leptons) in [
        (single_bridge_cell(5, 5, 3), 4, 416),
        (raised_corner, 5, 520),
    ] {
        let mut sim = Simulation::new();
        install_rectangular_test_playfield(&mut sim, resolved.width(), resolved.height());
        install_resolved_terrain_for_new_map(
            &mut sim.terrain_objects,
            &mut sim.houses,
            &mut sim.movement_pass_cache,
            &mut sim.map.resolved_terrain,
            &mut sim.map.shared_cell_dummy,
            &mut sim.map.real_cell_bridge_flags_0x1180,
            &mut sim.map.dynamic_terrain_cells,
            &mut sim.map.ice_cracks,
            resolved.clone(),
        );
        let count = sim.spawn_from_map_with_resolved(
            &[MapEntity {
                cell_x: 5,
                cell_y: 5,
                high: true,
                ..make_test_entity("MTNK", EntityCategory::Unit)
            }],
            Some(&combat_test_rules()),
            Some(&resolved),
        );

        assert_eq!(count, 1);
        let e = sim.substrate.entities.get(1).expect("spawned entity");
        assert_eq!(e.position.z(), z);
        assert_eq!(e.position.exact_z_leptons(), Some(z_leptons));
        assert!(e.on_bridge());
        let loco = e.locomotor.as_ref().expect("loco");
        assert_eq!(loco.layer(), MovementLayer::Bridge);
    }
}

/// Production spawns read the live CellClass level: a level rewritten after
/// load (bridge body, cliff collapse) is what the next object stands on.
#[test]
fn spawn_object_reads_the_live_terrain_level() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[InfantryTypes]\n0=E1\n\n[VehicleTypes]\n\n[AircraftTypes]\n\n[BuildingTypes]\n\n\
         [E1]\nStrength=125\nSpeed=4\nLocomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\n",
    ))
    .expect("GI fixture");
    let mut sim = Simulation::new();
    // Ordinary Unlimbo still requires the real Clear/Foot speed row after
    // the level changes; a flat cell with unresolved rows is not passable.
    let terrain = crate::map::resolved_terrain::test_flat_ground_grid(6);
    install_rectangular_test_playfield(&mut sim, terrain.width(), terrain.height());
    install_resolved_terrain_for_new_map(
        &mut sim.terrain_objects,
        &mut sim.houses,
        &mut sim.movement_pass_cache,
        &mut sim.map.resolved_terrain,
        &mut sim.map.shared_cell_dummy,
        &mut sim.map.real_cell_bridge_flags_0x1180,
        &mut sim.map.dynamic_terrain_cells,
        &mut sim.map.ice_cracks,
        terrain,
    );
    // The whole plateau is raised after load, as a level write would.
    for ry in 0..6 {
        for rx in 0..6 {
            let cell = sim
                .map
                .resolved_terrain
                .as_mut()
                .unwrap()
                .cell_mut_for_test(rx, ry)
                .unwrap();
            cell.level = 4;
        }
    }
    let id = sim
        .spawn_object("E1", "Americans", 3, 3, 64, &rules)
        .expect("GI spawns");
    assert_eq!(sim.entities().get(id).unwrap().position.z(), 4);
}

/// Structural47DD70 relayers its deck member and starts DropAsBomb while
/// retaining its world height. Landing death runs on the later ObjectAI visit.
#[test]
fn test_destroyed_bridge_arms_fall_over_water_below() {
    let mut sim = Simulation::new();
    let (resolved, bridge_state) = structural_bridge_for_fallout(0, true);
    install_rectangular_test_playfield(&mut sim, resolved.width(), resolved.height());
    sim.map.resolved_terrain = Some(resolved.clone());
    sim.map.bridge_state = Some(bridge_state);

    sim.spawn_from_map_with_resolved(
        &[MapEntity {
            cell_x: 5,
            cell_y: 5,
            high: true,
            ..make_test_entity("MTNK", EntityCategory::Unit)
        }],
        Some(&combat_test_rules()),
        Some(&resolved),
    );

    let rules = combat_test_rules();
    resolve_type_handles(&mut sim.interner, &mut sim.rule_handles, &rules);
    // Supplied CellClass::BlowUpBridge47DD70 callback. Ordinary concrete
    // damage57CCF0 does not enter this structural ground/deck receiver.
    blow_up_bridge_cell_fallout(&mut sim, &rules, 5, 5, None, &mut FrameEffects::default());

    // DropAsBomb leaves HP and Location intact until ObjectAI lands it.
    let e = sim
        .substrate
        .entities
        .get(1)
        .expect("deck unit remains until landing");
    assert_eq!(
        e.health.current(),
        300,
        "DropIn never harms — authored full health uses MTNK Strength300"
    );
    assert_eq!(e.position.z(), 4, "Location remains at deck height");
    assert!(e.was_dropped_as_bomb() && e.is_falling_down());
    assert!(!e.on_bridge());
    let loco = e.locomotor.as_ref().expect("locomotor");
    assert_eq!(
        loco.layer(),
        MovementLayer::Bridge,
        "DropAsBomb preserves locomotor state"
    );
    assert!(crate::sim::movement::motion_query::is_moving(&e) != Some(true));
}

/// Structural47DD70 callback: the ground-list receiver takes its copied HP
/// through C4Warhead damage before the deck DropIn pass. This checks immediate
/// death/target cleanup at that supplied callback boundary.
#[test]
fn test_bridge_collapse_kills_ground_unit_under_destroyed_cell() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=MTNK\n[MTNK]\nStrength=300\nArmor=heavy\nSpeed=6\n\
         [CombatDamage]\nC4Warhead=Super\n\
         [Warheads]\n0=Super\n[Super]\nInfDeath=2\nPenetratesBunker=yes\n\
         Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
    ))
    .unwrap();
    let mut sim = Simulation::new();
    let (resolved, bridge_state) = structural_bridge_for_fallout(0, false);
    install_rectangular_test_playfield(&mut sim, resolved.width(), resolved.height());
    sim.map.resolved_terrain = Some(resolved.clone());
    sim.map.bridge_state = Some(bridge_state);

    // Spawn at (5, 5), then explicitly model the native lower object-list
    // occupant below the structural bridge deck. Constructor admission rightly
    // selects the deck on this cell; the collapse path itself needs a ground-list
    // witness.
    sim.spawn_from_map_with_resolved(
        &[MapEntity {
            cell_x: 5,
            cell_y: 5,
            ..make_test_entity("MTNK", EntityCategory::Unit)
        }],
        Some(&rules),
        Some(&resolved),
    );
    let id = sim
        .substrate
        .entities
        .iter_sorted()
        .next()
        .map(|(id, _)| id)
        .expect("ground unit spawned");
    sim.remove_entity_occupancy(id);
    let unit = sim.substrate.entities.get_mut(id).unwrap();
    unit.set_on_bridge(false);
    if let Some(locomotor) = unit.locomotor.as_mut() {
        locomotor.set_layer_for_test(MovementLayer::Ground);
    }
    sim.add_entity_occupancy(id);
    assert!(
        !sim.substrate.entities.get(id).unwrap().on_bridge(),
        "ground layer"
    );

    resolve_type_handles(&mut sim.interner, &mut sim.rule_handles, &rules);
    // Supplied CellClass::BlowUpBridge47DD70 callback. Ordinary concrete
    // damage57CCF0 does not enter this structural ground/deck receiver.
    blow_up_bridge_cell_fallout(&mut sim, &rules, 5, 5, None, &mut FrameEffects::default());

    let e = sim
        .substrate
        .entities
        .get(id)
        .expect("ground unit retained until pending deletion drains");
    assert_eq!(e.health.current(), 0, "kill_ground_occupants_at zeroed HP");
    assert!(
        e.death.is_dying(),
        "direct receiver completed death before returning"
    );
    assert!(e.attack_target.target().is_none());
    assert!(crate::sim::movement::motion_query::is_moving(&e) != Some(true));
}

/// Structural576BA0/47E040 collapse must publish navigation immediately,
/// preserving unrelated foundations, pinned readers, order resumption and
/// the same derived projection after snapshot restoration.
#[test]
fn test_structural_bridge_collapse_preserves_dynamic_navigation_and_snapshot() {
    let mut sim = Simulation::new();
    let (resolved, bridge_state, overlays) = structural_bridge_for_damage_dispatch();
    sim.map.resolved_terrain = Some(resolved);
    sim.map.bridge_state = Some(bridge_state);
    sim.map.overlay_grid = Some(overlays);
    crate::sim::arena_fixture::supply_native_map(&mut sim);

    // This navigation fixture supplies a foundation at the native (0,0)
    // CanPlaceAt sentinel. Explicit synthetic PlaceAnywhere admits that
    // already-placed prior; its 4x3 ART and all blocker geometry stay fixed.
    // Retail Building placement admission is not what this test measures.
    let rules = combat_test_rules_with_override("[GACNST]\nPlaceAnywhere=yes\n");
    let mut building = make_test_entity("GACNST", EntityCategory::Structure);
    building.cell_x = 0;
    building.cell_y = 0;
    let mut mover = make_test_entity("MTNK", EntityCategory::Unit);
    mover.cell_x = 6;
    mover.cell_y = 0;
    assert_eq!(sim.spawn_from_map(&[building, mover], Some(&rules)), 2);
    resolve_type_handles(&mut sim.interner, &mut sim.rule_handles, &rules);
    // A Hover vehicle: the resumed order below reaches its Move_To through
    // the Unit setter.
    sim.substrate.entities.get_mut(2).unwrap().locomotor =
        Some(LocomotorState::for_test_kind(LocomotorKind::Hover));
    assert!(rebuild_dynamic_navigation(
        sim.playfield_bounds(),
        &sim.substrate.entities,
        &sim.interner,
        &mut sim.map.zone_grid,
        &mut sim.map.path_grid,
        &mut sim.map.structure_navigation_cells,
        sim.map.resolved_terrain.as_ref(),
        sim.map.bridge_state.as_ref(),
        sim.map.overlay_grid.as_ref(),
        &rules
    ));
    let before_path = path_grid_snapshot(&sim.map.path_grid).unwrap();
    for ry in 0..3 {
        for rx in 0..4 {
            assert!(sim.substrate.occupancy.contains_entity(rx, ry, 1));
            assert!(!before_path.is_walkable(rx, ry));
        }
    }
    assert!(
        crate::sim::world::bridge_orchestrator::apply_bridge_damage_events(
            &mut sim,
            &rules,
            &[BridgeDamageEvent {
                rx: 5,
                ry: 5,
                damage: 15,
                warhead_ref: crate::sim::intern::InternedId::default(),
                is_ion_cannon: true,
                impact_z_leptons: 416, // Native structural deck over level0.
            }],
        )
    );
    assert_structural_bridge_collapsed(&sim);

    // A bridge refresh must publish the complete world projection before the
    // next reader, including unrelated foundations. No end-frame repair here.
    for ry in 0..3 {
        for rx in 0..4 {
            assert!(sim.substrate.occupancy.contains_entity(rx, ry, 1));
            assert!(
                !sim.path_grid().unwrap().is_walkable(rx, ry),
                "bridge collapse lost unrelated foundation blocker at {rx},{ry}"
            );
            assert!(!before_path.is_walkable(rx, ry), "pinned reader changed");
        }
    }
    let collapsed = path_grid_snapshot(&sim.map.path_grid).unwrap();
    assert_ne!(before_path.cell(5, 5), collapsed.cell(5, 5));
    // The pinned reader predates bridge fallout. Both receipt paths must
    // return and publish the current projection without mutating that Arc.
    for changed_cells in [&[][..], &[(6, 0)][..]] {
        finish_terrain_navigation_changes(
            sim.playfield_bounds(),
            &sim.substrate.entities,
            &sim.interner,
            sim.object_placement_scope.depth(),
            &mut sim.map.zone_grid,
            &mut sim.map.path_grid,
            &mut sim.map.structure_navigation_cells,
            sim.map.resolved_terrain.as_ref(),
            sim.map.bridge_state.as_ref(),
            &mut sim.map.overlay_grid,
            &mut sim.dirty_cells,
            &rules,
            changed_cells,
        );
        let tail = path_grid_snapshot(&sim.map.path_grid).unwrap();
        assert_eq!(tail.as_ref(), collapsed.as_ref());
        if changed_cells.is_empty() {
            assert!(
                Arc::ptr_eq(&tail, &collapsed),
                "no-change readers reuse the immutable projection"
            );
        }
        assert_eq!(sim.path_grid(), Some(collapsed.as_ref()));
        assert_ne!(before_path.cell(5, 5), tail.cell(5, 5));

        // An attack-move's resume (ContinueMegaMission) reaches the Hover
        // Move_To before any frame-final projection rebuild; its Process
        // searches the live grid.
        let unit = sim.substrate.entities.get_mut(2).unwrap();
        unit.seldom.mega_mission = crate::sim::mission::mega_mission::MegaMission::attack_move(
            Some(crate::sim::combat::TargetKind::Cell(6, 3)),
        );
        assert!(foot_continue_mega_mission(
            &mut sim.substrate,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &sim.house_alliances,
            &sim.houses,
            &sim.map,
            2,
            &rules,
        ));
        sim.apply_call_follow_ups_for_test(&rules);
        let unit = sim.substrate.entities.get(2).unwrap();
        assert_eq!(
            unit.navigation.nav_com(),
            Some(crate::sim::components::NavTargetRef::cell(6, 3))
        );
        assert!(
            unit.locomotor
                .as_ref()
                .and_then(|loco| loco.hover_runtime())
                .is_some_and(|hover| hover.is_moving())
        );
    }

    // The persisted bridge/entity owners must reconstruct the same navigation
    // projection; a save/load must not be what repairs a lost foundation.
    let expected_path = path_grid_snapshot(&sim.map.path_grid).unwrap();
    let terrain_cache = sim.map.resolved_terrain.as_ref().unwrap().clone();
    let bytes = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "bridge-nav", 0);
    let mut restored = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .unwrap()
        .sim;
    restored.restore_after_snapshot_load().unwrap();
    rebuild_caches_after_load(
        &mut restored.interner,
        &restored.terrain_objects,
        &mut restored.map.resolved_terrain,
        &restored.map.shared_cell_dummy,
        &mut restored.bridge_explosions,
        &mut restored.metallic_debris,
        &mut restored.terrain_speed_config,
        terrain_cache,
        Default::default(),
        &rules,
    );
    assert!(rebuild_dynamic_navigation(
        restored.playfield_bounds(),
        &restored.substrate.entities,
        &restored.interner,
        &mut restored.map.zone_grid,
        &mut restored.map.path_grid,
        &mut restored.map.structure_navigation_cells,
        restored.map.resolved_terrain.as_ref(),
        restored.map.bridge_state.as_ref(),
        restored.map.overlay_grid.as_ref(),
        &rules
    ));
    assert_eq!(restored.path_grid(), Some(expected_path.as_ref()));
}
