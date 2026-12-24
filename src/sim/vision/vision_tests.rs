//! Tests for the fog/shroud visibility system.

use super::*;
use crate::map::entities::EntityCategory;
use crate::sim::combat::Health;
use crate::sim::entity_store::EntityStore;
use crate::sim::game_entity::GameEntity;
use crate::sim::intern;
use crate::sim::world::prepare_fog_view_for;
use crate::sim::world::refresh_sight_sources;
use crate::sim::world::release_object_sight_with_context;
use crate::sim::world::sight_height_grid;
use crate::sim::world::update_object_sight_in_view;
/// Persistent production Simulation for source/frame regression fixtures.
/// Only fixture input construction lives here; all admission, Cell writes,
/// frame projection and synchronous discovery run through their real owners.
///
/// A store swap moves no sight by itself: a fixture that drops or adds an
/// object runs that object's sight event ([`fixture_frame_with_sight`]).
fn fixture_frame(
    world: &mut crate::sim::world::Simulation,
    fog: &mut FogState,
    entities: &EntityStore,
    path_grid: Option<&PathGrid>,
    alliances: &HouseAllianceMap,
    config: &VisionConfig,
    height_grid: Option<&[u8]>,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
    interner: &intern::StringInterner,
    rules: Option<&crate::rules::ruleset::RuleSet>,
) {
    fixture_frame_with_sight(
        world,
        fog,
        entities,
        path_grid,
        alliances,
        config,
        height_grid,
        terrain,
        interner,
        rules,
        &[],
    );
}

/// The sight event of an object a fixture's store swap drops or adds.
#[derive(Clone, Copy)]
enum FixtureSight {
    /// Its Limbo's ReReveal (`0x006F6B16`) takes its sight off the maps.
    Limbo(u64),
    /// Its Unlimbo's UpdateReveal (`0x006F6D27`) opens its sight.
    Unlimbo(u64),
}

/// [`fixture_frame`] that first runs `sight`, in order, through the sight
/// owner, after the swap installs the store.
fn fixture_frame_with_sight(
    world: &mut crate::sim::world::Simulation,
    fog: &mut FogState,
    entities: &EntityStore,
    path_grid: Option<&PathGrid>,
    alliances: &HouseAllianceMap,
    config: &VisionConfig,
    height_grid: Option<&[u8]>,
    terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
    interner: &intern::StringInterner,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    sight: &[FixtureSight],
) {
    assert!(
        height_grid.is_none(),
        "fixture heights belong in its PathGrid"
    );
    world.fog = std::mem::take(fog);
    world.substrate.entities = entities.clone();
    world.interner = interner.clone();
    *world.house_alliances_mut_for_test() = alliances.clone();
    world.map.resolved_terrain = terrain.cloned();
    world.map.path_grid = path_grid.cloned().map(std::sync::Arc::new);
    seat_fixture_clients(world, alliances, &[]);
    let mut context = crate::sim::world::UninitContext::new(
        rules.unwrap_or(crate::rules::ruleset::RuleSet::empty_for_test()),
    );
    for &event in sight {
        match event {
            FixtureSight::Limbo(id) => release_object_sight_with_context(
                world.playfield_bounds(),
                world.playfield_size_height(),
                world.object_placement_scope_depth(),
                &world.substrate.occupancy,
                &mut world.substrate.entities,
                &mut world.substrate.discovery_follow_ups,
                &world.interner,
                &world.session,
                &mut world.fog,
                &world.house_alliances,
                &mut world.houses,
                &world.reveal_viewers,
                &world.map.path_grid,
                world.map.resolved_terrain.as_ref(),
                &mut world.dirty_cells,
                &mut world.power_states,
                &world.trigger_runtime,
                id,
                context.reborrow(),
            ),
            FixtureSight::Unlimbo(id) => {
                let heights = sight_height_grid(
                    &world.fog,
                    &world.map.path_grid,
                    world.map.resolved_terrain.as_ref(),
                    config,
                );
                update_object_sight_in_view(
                    world.object_placement_scope_depth(),
                    &world.substrate.occupancy,
                    &mut world.substrate.entities,
                    &mut world.substrate.discovery_follow_ups,
                    &world.interner,
                    &world.session,
                    &mut world.fog,
                    &world.house_alliances,
                    &mut world.houses,
                    &world.reveal_viewers,
                    world.map.resolved_terrain.as_ref(),
                    &mut world.dirty_cells,
                    &mut world.power_states,
                    &world.trigger_runtime,
                    id,
                    0,
                    None,
                    config,
                    Some(&heights),
                    context.reborrow(),
                );
            }
        }
    }
    refresh_sight_sources(
        world.object_placement_scope_depth(),
        &world.substrate.occupancy,
        &mut world.substrate.entities,
        &mut world.substrate.discovery_follow_ups,
        &world.interner,
        &world.session,
        &mut world.fog,
        &world.house_alliances,
        &mut world.houses,
        &mut world.reveal_viewers,
        &world.map.path_grid,
        world.map.resolved_terrain.as_ref(),
        &mut world.dirty_cells,
        &mut world.power_states,
        &world.trigger_runtime,
        config,
        rules.unwrap_or(crate::rules::ruleset::RuleSet::empty_for_test()),
    );
    *fog = std::mem::take(&mut world.fog);
}

/// Seat every house the fixture names, by its objects or its alliances, as a
/// human player's house, so each has the client map
/// (`Simulation::fog_viewers`) these fixtures read. A computer house has none
/// ([`direct_reveal_viewers`]); `computers` stay unseated as humans.
fn seat_fixture_clients(
    world: &mut crate::sim::world::Simulation,
    alliances: &HouseAllianceMap,
    computers: &[InternedId],
) {
    let mut houses: Vec<InternedId> = world
        .substrate
        .entities
        .values()
        .map(|entity| entity.owner())
        .collect();
    for (house, allies) in alliances {
        for name in std::iter::once(house).chain(allies) {
            houses.push(world.interner.intern(name));
        }
    }
    for house in houses {
        if world.houses.get(&house).is_none() {
            let human = !computers.contains(&house);
            world
                .houses
                .register(crate::sim::house_state::HouseState::new(
                    house, 0, None, human, 0, 10,
                ));
        }
    }
}

fn fixture_visibility(
    entities: &EntityStore,
    grid: Option<&PathGrid>,
    alliances: &HouseAllianceMap,
    config: &VisionConfig,
    interner: &intern::StringInterner,
) -> FogState {
    fixture_visibility_with_rules(entities, grid, alliances, config, interner, None)
}

fn fixture_visibility_with_rules(
    entities: &EntityStore,
    grid: Option<&PathGrid>,
    alliances: &HouseAllianceMap,
    config: &VisionConfig,
    interner: &intern::StringInterner,
    rules: Option<&crate::rules::ruleset::RuleSet>,
) -> FogState {
    let mut world = crate::sim::world::Simulation::default();
    let mut fog = FogState::default();
    fixture_frame(
        &mut world, &mut fog, entities, grid, alliances, config, None, None, interner, rules,
    );
    fog
}

fn spawn_with_vision(store: &mut EntityStore, id: u64, owner: &str, rx: u16, ry: u16, range: u16) {
    let mut entity = GameEntity::new_at_frame_zero_for_test(
        id,
        rx,
        ry,
        0,
        0,
        intern::test_intern(owner),
        Health::new(100),
        intern::test_intern("E1"),
        EntityCategory::Infantry,
        0,
        range,
        false,
    );
    entity.lifecycle.set_in_limbo_for_test(false);
    store.insert(entity);
}

fn ti() -> intern::StringInterner {
    intern::test_interner()
}

/// Helper: default VisionConfig for tests.
fn default_config() -> VisionConfig {
    VisionConfig::default()
}

// -- Flat grid unit tests --

#[test]
fn owner_visibility_ground_bits_outlive_the_sight_that_set_them() {
    let mut vis = OwnerVisibility::new(2, 2);
    assert_eq!(vis.ground_flags_raw()[3], 0);
    vis.mark_visible(1, 1);
    vis.mark_visible(1, 1);
    assert_eq!(vis.ground_flags_raw()[3], 0x18);

    vis.clear_all_visible();

    assert_eq!(vis.ground_flags_raw()[3], 0x18);
    assert_eq!(vis.ground_flags_raw()[0], 0, "an unseen cell keeps none");
    assert!(!vis.is_visible(1, 1));
    assert!(
        vis.is_revealed(1, 1),
        "clearing sight never clears exploration"
    );
}

// -- In-place recompute tests --

#[test]
fn test_in_place_preserves_revealed() {
    let mut sight_world = crate::sim::world::Simulation::default();
    let mut store = EntityStore::new();
    spawn_with_vision(&mut store, 1, "Americans", 5, 5, 2);
    let grid = PathGrid::new(16, 16);
    let cfg = default_config();
    let alliances = HouseAllianceMap::default();

    // First compute: reveals cells around (5,5).
    let mut fog = FogState::default();
    fixture_frame(
        &mut sight_world,
        &mut fog,
        &store,
        Some(&grid),
        &alliances,
        &cfg,
        None,
        None,
        &ti(),
        None,
    );
    assert!(fog.is_cell_revealed(intern::test_intern("Americans"), 5, 5));
    assert!(fog.is_cell_visible(intern::test_intern("Americans"), 5, 5));

    // Move unit: remove old, spawn at (10, 10).
    store.remove(1);
    spawn_with_vision(&mut store, 2, "Americans", 10, 10, 2);

    // Second compute in-place: (5,5) should still be revealed but not visible.
    fixture_frame_with_sight(
        &mut sight_world,
        &mut fog,
        &store,
        Some(&grid),
        &alliances,
        &cfg,
        None,
        None,
        &ti(),
        None,
        &[FixtureSight::Limbo(1), FixtureSight::Unlimbo(2)],
    );
    assert!(fog.is_cell_revealed(intern::test_intern("Americans"), 5, 5));
    assert!(!fog.is_cell_visible(intern::test_intern("Americans"), 5, 5));
    assert!(fog.is_cell_visible(intern::test_intern("Americans"), 10, 10));
}

/// A ground viewer sees from its Location Z (`0x0070AF9D`), not its stored
/// level: raised four levels over level-0 ground, its disc lifts like a
/// level-4 viewer's.
#[test]
fn a_ground_viewer_sees_from_its_location_z() {
    let (w, h) = (64u16, 64u16);
    let mut store = EntityStore::new();
    spawn_with_vision(&mut store, 1, "Americans", 30, 30, 1);
    store
        .get_mut(1)
        .unwrap()
        .position
        .set_exact_z_leptons_for_test(Some(4 * 104));
    let fog = fixture_visibility(
        &store,
        Some(&PathGrid::new(w, h)),
        &Default::default(),
        &default_config(),
        &ti(),
    );
    let owner = intern::test_intern("Americans");
    let expected = super::collect_reveal_cells(30, 30, 1, 4 * 104, false, None, (w, h), None);
    assert_ne!(
        expected,
        super::collect_reveal_cells(30, 30, 1, 0, false, None, (w, h), None),
        "precondition: the lift moves the disc"
    );
    for ry in 0..h {
        for rx in 0..w {
            assert_eq!(
                fog.is_cell_visible(owner, rx, ry),
                expected.contains(&(rx, ry)),
                "({rx}, {ry})"
            );
        }
    }
}

// -- Reveal centre height shift --

/// F10: view-cache builds are presentation-only — repeated rebuilds, for the
/// same or different owners, cannot alter the deterministic state hash.
#[test]
fn repeated_fog_view_builds_leave_state_hash_unchanged() {
    use crate::sim::world::Simulation;

    let mut sim = Simulation::with_seed(0xF10);
    let owner = sim.interner.intern("Americans");
    let other = sim.interner.intern("Russians");
    sim.fog.width = 8;
    sim.fog.height = 8;
    sim.fog.by_owner.insert(owner, OwnerVisibility::new(8, 8));
    sim.fog.by_owner.insert(other, OwnerVisibility::new(8, 8));

    let before = sim.state_hash();
    for _ in 0..5 {
        assert!(prepare_fog_view_for(
            &sim.interner,
            &mut sim.fog,
            "Americans"
        ));
        assert!(prepare_fog_view_for(
            &sim.interner,
            &mut sim.fog,
            "Russians"
        ));
    }
    assert_eq!(
        sim.state_hash(),
        before,
        "fog view preparation is invisible to the deterministic hash"
    );
}

#[test]
fn shroud_current_sight_provenance_changes_future_conceal_and_hash() {
    let owner = intern::test_intern("Americans");
    let gapper = intern::test_intern("Soviet");
    let mut store = EntityStore::new();
    spawn_with_vision(&mut store, 1, "Americans", 10, 10, 3);
    let mut sim = crate::sim::world::Simulation::with_seed(142);
    sim.interner = ti();
    sim.fog = fixture_visibility(
        &store,
        Some(&PathGrid::new(32, 32)),
        &Default::default(),
        &default_config(),
        &sim.interner,
    );
    let sight_hash = sim.state_hash();
    let mut mapped = sim.fog.clone();
    // Keep the public observation identical, but replace the source's selected
    // state with a past mapping receipt.
    mapped.sight_admissions.clear();
    for state in &mut mapped.by_owner.get_mut(&owner).unwrap().shroud_knowledge {
        if state.local_sources() > 0 {
            state.set_local_sources_for_test(0);
            state.set_counter_for_test(0);
            state.set_transient_visible_for_test(true);
        }
    }
    let sight = std::mem::replace(&mut sim.fog, mapped);
    assert_ne!(sim.state_hash(), sight_hash);
    apply_gap_generators(
        &mut sim.fog,
        &sim.house_alliances,
        &[(gapper, 10, 10, 3)],
        &sim.interner,
    );
    assert!(!sim.fog.is_cell_revealed(owner, 10, 10));
    sim.fog = sight;
    apply_gap_generators(
        &mut sim.fog,
        &sim.house_alliances,
        &[(gapper, 10, 10, 3)],
        &sim.interner,
    );
    assert!(sim.fog.is_cell_revealed(owner, 10, 10));
}

/// A border's bounds from the rings' extents are its cells' bounds, whether
/// or not they wrap round the coordinates, and a reused list holds only the
/// latest border's cells, in spiral order.
#[test]
fn sight_border_bounds_are_the_bounds_of_its_cells() {
    let mut cells = vec![(7, 7); 400];
    let origins = [
        (0, 0),
        (4, 9),
        (40, 3),
        (40, 40),
        (100, 200),
        (32_760, 32_762),
        (32_767, 0),
        (32_768, 65_535),
        (65_535, 65_535),
    ];
    for (x, y) in origins {
        for z in [-2_000, 0, 1_000] {
            for radius in -1..=13 {
                for inner in -1..=9 {
                    let last = radius.clamp(3, 11) as usize;
                    let start = if inner <= 0 {
                        0
                    } else {
                        REVEAL_RING_SIZES[inner.min(8) as usize - 1]
                    };
                    if start > REVEAL_RING_SIZES[last] {
                        // The spiral has no such slice.
                        continue;
                    }
                    let origin = (x, y, z);
                    let bounds = sight_border_into(origin, radius, inner, &mut cells);
                    let center = height_shifted_cell_origin(origin);
                    let center = (center.0 as i16, center.1 as i16);
                    let expected: Vec<(u16, u16)> = REVEAL_SPIRAL[start..REVEAL_RING_SIZES[last]]
                        .iter()
                        .map(|&(dx, dy)| {
                            (
                                center.0.wrapping_add(i16::from(dx)) as u16,
                                center.1.wrapping_add(i16::from(dy)) as u16,
                            )
                        })
                        .collect();
                    assert_eq!(cells, expected, "{origin:?} {radius} {inner}");
                    assert_eq!(
                        bounds,
                        CellBounds::of(&cells),
                        "{origin:?} {radius} {inner}"
                    );
                }
            }
        }
    }
}
