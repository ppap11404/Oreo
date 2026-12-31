use super::*;
use crate::map::entities::EntityCategory;
use crate::map::resolved_terrain::test_flat_ground_grid;
use crate::sim::entity_store::{EntitySlot, HotRow};
use crate::sim::game_entity::GameEntity;
use crate::sim::occupancy::CellListInsertion::{AppendBuilding, PrependNonBuilding};
use std::hash::Hasher;

fn house(index: u32) -> InternedId {
    InternedId::from_index(index)
}

fn unit(id: u64, owner: u32, x: u16, y: u16) -> GameEntity {
    let mut actor = GameEntity::test_default(id, "TANK", "Blue", x, y);
    actor.set_owner_for_test(house(owner));
    actor
}

fn fixture() -> (EntityStore, OccupancyGrid, ResolvedTerrainGrid) {
    let mut entities = EntityStore::new();
    let mut grid = OccupancyGrid::new();
    // Exactly ten complete rows in a 64-cell allocation.
    for i in 0..640u16 {
        let (x, y) = (i % 64, i / 64);
        let id = u64::from(i) + 1;
        entities.insert(unit(id, 1, x, y));
        grid.add(x, y, id, MovementLayer::Ground, None, PrependNonBuilding);
    }
    (entities, grid, test_flat_ground_grid(128))
}

fn publish(grid: &mut OccupancyGrid, entities: &EntityStore, terrain: &ResolvedTerrainGrid) {
    grid.prepare_threat_scans(entities, Some(terrain), MIN_BATCH);
    assert!(grid.threat_filter(entities, |_| false).is_some());
}

fn digest(grid: &OccupancyGrid) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    grid.hash_memberships(&mut hash);
    hash.finish()
}

type Hit = (u16, u16, u64);

/// Independent oracle: ask every coordinate in the native interleaving,
/// walking the retained layer and stable ids, never a mask or slot hint.
fn oracle(
    grid: &OccupancyGrid,
    entities: &EntityStore,
    ally: impl Fn(InternedId) -> bool,
    center: (u16, u16),
    radius: u16,
) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut visit = |x, y| {
        let Some(cell) = grid.get(x, y) else { return };
        let plane = if cell.is_empty_on(MovementLayer::Bridge) {
            MovementLayer::Ground
        } else {
            MovementLayer::Bridge
        };
        if let Some(member) = cell.iter_layer(plane).find(|member| {
            entities
                .get(member.entity_id)
                .is_some_and(|e| !ally(e.owner()))
        }) {
            out.push((x, y, member.entity_id));
        }
    };
    let (cx, cy) = center;
    for r in 1..=radius {
        for x in cx - r..=cx + r {
            visit(x, cy - r);
            visit(x, cy + r);
        }
        for y in cy - r + 1..cy + r {
            visit(cx - r, y);
            visit(cx + r, y);
        }
    }
    out
}

/// Same occupied-cell callback for baseline and filtered measurements.
/// No sorting or set comparison: even a repeated foundation hit is visible.
fn rings(
    grid: &OccupancyGrid,
    filter: Option<&ThreatFilter<'_>>,
    center: (u16, u16),
    radius: u16,
    mut visit: impl FnMut(u16, u16, &CellOccupancy),
) {
    let (side, shift, filled) = grid.dense_filled().unwrap();
    let (cx, cy) = center;
    assert!(radius <= cx.min(cy) && usize::from(cx.max(cy) + radius) < side);
    for r in 1..=radius {
        let (w, e, n, s) = (cx - r, cx + r, cy - r, cy + r);
        if let Some(filter) = filter {
            filter.rows([w, e], [n, s], &mut visit);
        } else {
            for x in w..=e {
                for y in [n, s] {
                    let slot = (usize::from(x) << shift) | usize::from(y);
                    if filled[slot >> 6] & (1 << (slot & 63)) != 0 {
                        visit(x, y, grid.get_dense_slot(slot).unwrap());
                    }
                }
            }
        }
        let left = usize::from(w) << shift;
        let right = usize::from(e) << shift;
        for (word, clip) in
            crate::util::bit_span::span_words(usize::from(n) + 1, usize::from(s) - 1)
        {
            let mut a = filled[(left >> 6) + word] & clip;
            let mut b = filled[(right >> 6) + word] & clip;
            if let Some(filter) = filter {
                a = filter.column(w, word, a);
                b = filter.column(e, word, b);
            }
            let mut both = a | b;
            while both != 0 {
                let bit = both.trailing_zeros() as usize;
                both &= both - 1;
                let y = word * 64 + bit;
                if a & (1 << bit) != 0 {
                    visit(w, y as u16, grid.get_dense_slot(left | y).unwrap());
                }
                if b & (1 << bit) != 0 {
                    visit(e, y as u16, grid.get_dense_slot(right | y).unwrap());
                }
            }
        }
    }
}

fn check(
    grid: &OccupancyGrid,
    entities: &EntityStore,
    center: (u16, u16),
    radius: u16,
    ally: impl Fn(InternedId) -> bool,
) -> Vec<Hit> {
    let expected = oracle(grid, entities, &ally, center, radius);
    let filter = grid.threat_filter(entities, &ally).unwrap();
    let mut actual = Vec::new();
    rings(grid, Some(&filter), center, radius, |x, y, cell| {
        let plane = if cell.is_empty_on(MovementLayer::Bridge) {
            MovementLayer::Ground
        } else {
            MovementLayer::Bridge
        };
        if let Some(entry) = cell.iter_layer(plane).find(|entry| {
            entities
                .get(entry.entity_id)
                .is_some_and(|e| !ally(e.owner()))
        }) {
            actual.push((x, y, entry.entity_id));
        }
    });
    assert_eq!(actual, expected, "center {center:?}, radius {radius}");
    actual
}

#[test]
fn split_planes_mixed_cells_and_foundations_preserve_full_order_and_multiplicity() {
    use MovementLayer::{Bridge, Ground};
    let (mut entities, mut grid, terrain) = fixture();
    for (id, owner, x, y, layer) in [
        (641, 2, 7, 63, Ground),
        (642, 1, 7, 63, Bridge),
        (643, 1, 8, 63, Ground),
        (644, 2, 8, 63, Bridge),
        (645, 2, 63, 7, Ground),
        (646, 1, 63, 7, Ground),
        (647, 2, 64, 8, Ground),
        (648, 3, 64, 8, Ground),
        (649, 2, 65, 9, Ground),
    ] {
        entities.insert(unit(id, owner, x, y));
        grid.add(x, y, id, layer, None, PrependNonBuilding);
    }
    let mut structure =
        GameEntity::test_default_of_category(650, "YARD", "Red", 63, 63, EntityCategory::Structure);
    structure.set_owner_for_test(house(2));
    entities.insert(structure);
    for x in 63..=65 {
        for y in 63..=65 {
            grid.add(x, y, 650, Ground, None, AppendBuilding);
        }
    }
    // Unlisted passengers and aircraft must not be invented from positions.
    entities.insert(unit(651, 2, 16, 16));
    entities.insert(GameEntity::test_default_of_category(
        652,
        "JET",
        "Red",
        17,
        17,
        EntityCategory::Aircraft,
    ));
    let before = digest(&grid);
    publish(&mut grid, &entities, &terrain);
    let hits = check(&grid, &entities, (36, 36), 35, |o| o == house(1));
    assert!(!hits.contains(&(7, 63, 641)));
    assert!(hits.contains(&(8, 63, 644)));
    assert!(hits.contains(&(63, 7, 645)));
    assert!(hits.contains(&(64, 8, 648)));
    assert_eq!(hits.iter().filter(|e| e.2 == 650).count(), 9);
    assert!(hits.iter().all(|e| e.2 <= 650));
    assert_eq!(digest(&grid), before);

    // A new one-way alliance affects the answer without any tile edit.
    let allied = check(&grid, &entities, (36, 36), 35, |o| {
        o == house(1) || o == house(3)
    });
    assert!(allied.contains(&(64, 8, 647)));
    let index = grid.scan.index.as_ref().unwrap();
    let tile = &index.tiles[index.tile_index(7, 63)];
    assert_ne!(tile.ground.rows[7], tile.bridge.as_ref().unwrap().rows[7]);
    grid.remove_on_layer(7, 63, 642, Bridge);
    assert!(grid.threat_filter(&entities, |_| false).is_none());
    publish(&mut grid, &entities, &terrain);
    let index = grid.scan.index.as_ref().unwrap();
    assert!(index.tiles[index.tile_index(7, 63)].bridge.is_none());
    assert!(check(&grid, &entities, (36, 36), 35, |o| o == house(1)).contains(&(7, 63, 641)));
    // Boarding, disembarkation and landing are changes to the actual lists.
    grid.add(16, 16, 651, Ground, None, PrependNonBuilding);
    grid.add(17, 17, 652, Ground, None, PrependNonBuilding);
    publish(&mut grid, &entities, &terrain);
    let hits = check(&grid, &entities, (36, 36), 35, |o| o == house(1));
    assert!(hits.contains(&(16, 16, 651)));
    assert!(hits.contains(&(17, 17, 652)));
}

#[test]
fn publication_expires_on_write_or_owner_change_and_survives_neither_clone_nor_mirror() {
    let (mut entities, mut grid, terrain) = fixture();
    for (map, count) in [(None, 128), (Some(&terrain), 0), (Some(&terrain), 1)] {
        grid.prepare_threat_scans(&entities, map, count);
        assert!(grid.threat_filter(&entities, |_| false).is_none());
    }
    publish(&mut grid, &entities, &terrain);
    assert!(grid.scan.index.as_ref().unwrap().work.0);
    grid.finish_threat_scans();
    assert!(grid.threat_filter(&entities, |_| false).is_none());
    publish(&mut grid, &entities, &terrain);
    assert_eq!(grid.scan.index.as_ref().unwrap().work, (false, 0));
    let mut mirror = grid.clone();
    assert!(mirror.scan.index.is_none());
    publish(&mut mirror, &entities, &terrain);
    grid.sync_into(&mut mirror);
    assert!(mirror.scan.index.is_none());
    assert_eq!(digest(&grid), digest(&mirror));
    entities.change_owner(1, house(2));
    assert!(grid.threat_filter(&entities, |_| false).is_none());
    publish(&mut grid, &entities, &terrain);
    assert!(grid.scan.index.as_ref().unwrap().work.0);
    assert_eq!(
        check(&grid, &entities, (16, 16), 16, |o| o == house(1)),
        vec![(0, 0, 1)]
    );
    // Replacement can change the owner without going through change_owner.
    entities.insert(unit(1, 1, 0, 0));
    assert!(grid.threat_filter(&entities, |_| false).is_none());
    publish(&mut grid, &entities, &terrain);
    assert!(check(&grid, &entities, (16, 16), 16, |o| o == house(1)).is_empty());
    let version = entities.slot_layout_version();
    for id in 1..=170 {
        entities.remove(id);
    }
    assert_ne!(version, entities.slot_layout_version());
    publish(&mut grid, &entities, &terrain);
    assert!(grid.scan.index.as_ref().unwrap().work.0);
    assert!(
        grid.threat_filter(&entities, |_| true)
            .unwrap()
            .may_hit::<false>(0, 0)
    );
    entities.insert(unit(1, 2, 0, 0));
    publish(&mut grid, &entities, &terrain);
    assert_eq!(
        check(&grid, &entities, (16, 16), 16, |o| o == house(1)),
        vec![(0, 0, 1)]
    );
}

#[test]
fn repeated_same_frame_moves_are_coalesced_without_consuming_entry_or_mirror_dirt() {
    use MovementLayer::{Bridge, Ground};
    let (mut entities, mut grid, terrain) = fixture();
    entities.change_owner(1, house(2));
    publish(&mut grid, &entities, &terrain);
    grid.drain_entry_dirty(|_| {});
    grid.move_entity(0, 0, 8, 10, 1, Ground, None, PrependNonBuilding);
    for _ in 0..4_300 {
        grid.move_entity(8, 10, 9, 10, 1, Ground, None, PrependNonBuilding);
        grid.move_entity(9, 10, 8, 10, 1, Ground, None, PrependNonBuilding);
    }
    let mut mirror = OccupancyGrid::new();
    grid.sync_into(&mut mirror);
    publish(&mut grid, &entities, &terrain);
    assert_eq!(grid.scan.index.as_ref().unwrap().work, (false, 2));
    assert_eq!(
        check(&grid, &entities, (16, 16), 16, |o| o == house(1)),
        vec![(8, 10, 1)]
    );
    assert!(grid.drain_entry_dirty(|_| {}));
    grid.remove_on_layer(8, 10, 1, Ground);
    grid.add(8, 10, 1, Bridge, None, PrependNonBuilding);
    publish(&mut grid, &entities, &terrain);
    assert_eq!(grid.scan.index.as_ref().unwrap().work, (false, 1));
    let mut marks = Vec::new();
    grid.drain_entry_dirty(|cell| marks.push(cell));
    assert!(marks.contains(&(8, 10)));
    grid.remove_on_layer(8, 10, 1, Bridge);
    grid.add(64, 64, 1, Ground, None, PrependNonBuilding);
    publish(&mut grid, &entities, &terrain);
    assert!(grid.scan.index.as_ref().unwrap().work.0);
    assert_eq!(
        check(&grid, &entities, (32, 32), 32, |o| o == house(1)),
        vec![(64, 64, 1)]
    );
    // A sparse external key disables all dense walks. Changes inside that
    // window still need to be included when the last external key leaves.
    grid.add(1200, 3, 2, Ground, None, PrependNonBuilding);
    grid.prepare_threat_scans(&entities, Some(&terrain), 128);
    assert!(grid.threat_filter(&entities, |_| false).is_none());
    grid.move_entity(64, 64, 5, 21, 1, Ground, None, PrependNonBuilding);
    grid.remove(1200, 3, 2);
    publish(&mut grid, &entities, &terrain);
    assert_eq!(
        check(&grid, &entities, (32, 32), 32, |o| o == house(1)),
        vec![(5, 21, 1)]
    );
}

#[test]
fn mixed_missing_foreign_and_overflow_owners_can_never_become_a_friendly_segment() {
    use MovementLayer::{Air, Ground, Underground};
    let mut tags = Houses::default();
    assert_eq!(tags.bit(house(u32::MAX)), 1);
    assert_eq!(tags.bit(house(u32::MAX)), 1);
    assert!(tags.direct.is_empty());
    for n in 1..HOUSES {
        assert_eq!(tags.bit(house(n as u32)), 1u64 << n);
    }
    for n in [63, 64, 65, 100_000] {
        assert_eq!(tags.bit(house(n)), UNKNOWN);
    }
    assert_eq!(tags.by_tag.len(), HOUSES);

    let (mut entities, mut grid, terrain) = fixture();
    for i in 0..65u16 {
        let id = 641 + u64::from(i);
        entities.insert(unit(id, 2 + u32::from(i), i, 15));
        grid.add(i, 15, id, Ground, None, PrependNonBuilding);
    }
    grid.add(16, 20, 9001, Ground, None, PrependNonBuilding);
    grid.add(24, 20, 1, Air, None, PrependNonBuilding);
    grid.add(32, 20, 1, Underground, None, PrependNonBuilding);
    grid.add(40, 20, 1, Ground, None, PrependNonBuilding);
    grid.add(40, 20, 641, Ground, None, PrependNonBuilding);
    publish(&mut grid, &entities, &terrain);
    // A valid generation from another id is still not a valid hint.
    grid.add_with_slot(
        48,
        20,
        641,
        entities.slot_of(1),
        Ground,
        None,
        PrependNonBuilding,
    );
    publish(&mut grid, &entities, &terrain);
    let filter = grid.threat_filter(&entities, |_| true).unwrap();
    for x in [16, 24, 32, 40, 48] {
        assert!(filter.may_hit::<false>(x, 20));
        assert!(filter.may_hit::<true>(x, 20));
    }
    assert!(filter.may_hit::<true>(64, 15));
    assert_eq!(filter.index.houses.by_tag.len(), HOUSES);
    assert!(check(&grid, &entities, (32, 32), 32, |o| o == house(1)).contains(&(64, 15, 705)));
}

#[test]
fn seeded_incremental_masks_match_full_scan_across_word_boundaries() {
    let (mut entities, mut grid, terrain) = fixture();
    let mut next = 0x6a09e667u32;
    let mut coord = || {
        next = next.wrapping_mul(1664525).wrapping_add(1013904223);
        ((next >> 16) as u16) % 128
    };
    let mut locations = Vec::new();
    for id in 641..=992 {
        let (x, y) = (coord(), coord());
        entities.insert(unit(id, 2 + (id % 3) as u32, x, y));
        let plane = if id % 5 == 0 {
            MovementLayer::Bridge
        } else {
            MovementLayer::Ground
        };
        grid.add(x, y, id, plane, None, PrependNonBuilding);
        locations.push((x, y, plane));
    }
    for round in 0..48 {
        for _ in 0..23 {
            let i = (usize::from(coord()) * 11 + usize::from(coord())) % locations.len();
            let id = 641 + i as u64;
            let (x, y, plane) = locations[i];
            grid.remove_on_layer(x, y, id, plane);
            let (x, y) = (coord(), coord());
            let plane = if coord() % 4 == 0 {
                MovementLayer::Bridge
            } else {
                MovementLayer::Ground
            };
            grid.add(x, y, id, plane, None, PrependNonBuilding);
            locations[i] = (x, y, plane);
        }
        if round % 9 == 0 {
            entities.change_owner(641 + round, house(1));
        }
        publish(&mut grid, &entities, &terrain);
        check(&grid, &entities, (64, 64), 63, |o| {
            o == house(1) || o == house(2 + (round % 3) as u32)
        });
        check(&grid, &entities, (32, 32), 32, |o| o == house(3));
        grid.finish_threat_scans();
    }
}

#[test]
fn air_tracker_and_height_gates_stay_independent_of_ground_masks() {
    use crate::rules::locomotor_type::LocomotorKind;
    use crate::sim::movement::locomotor::LocomotorState;
    use crate::sim::occupancy::{air_spatial_bucket_index, cell_list_layer_for_entity};
    let (mut entities, mut grid, terrain) = fixture();
    let bucket = air_spatial_bucket_index(22, 21, 128, 128);
    let aircraft = |id, order, z| {
        let mut entity = GameEntity::test_default_of_category(
            id,
            "JET",
            "Red",
            22,
            21,
            EntityCategory::Aircraft,
        )
        .with_air_spatial_membership_for_test(Some(bucket), order);
        entity.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Fly));
        entity.lifecycle.set_cell_marked_for_test(true);
        entity.lifecycle.set_in_limbo_for_test(false);
        entity.position.set_exact_z_leptons_for_test(Some(z));
        entity
    };
    entities.insert(aircraft(641, 2, 256));
    entities.insert(aircraft(642, 1, 512));
    let query = |entities: &EntityStore| {
        let origin = crate::sim::cell_rect::get_cellclass_fallback(Some(&terrain), 22, 21);
        entities
            .airborne_in_query_order(&origin, 4, (128, 128))
            .filter(|&id| {
                cell_list_layer_for_entity(entities.get(id).unwrap(), Some(&terrain)).is_none()
            })
            .collect::<Vec<_>>()
    };
    let baseline = query(&entities);
    assert_eq!(baseline, vec![642, 641]);
    publish(&mut grid, &entities, &terrain);
    assert!(grid.get(22, 21).is_none());
    assert_eq!(query(&entities), baseline);
    grid.finish_threat_scans();
    // A retained tracker entry at height zero fails the live air gate.
    entities.insert(aircraft(642, 1, 0));
    grid.add(22, 21, 642, MovementLayer::Ground, None, PrependNonBuilding);
    publish(&mut grid, &entities, &terrain);
    assert_eq!(query(&entities), vec![641]);
    assert!(check(&grid, &entities, (23, 21), 1, |_| false).contains(&(22, 21, 642)));
}

// This test measures the occupancy portion of a scan (not whole-frame time).
// Both arms consume the exact same ordered arcs and the same hot owner column.
#[derive(Debug, Default)]
struct Sample {
    ns: u128,
    visited: usize,
    owner_reads: usize,
    offered: usize,
    signature: u64,
}

fn timed_query(
    grid: &OccupancyGrid,
    entities: &EntityStore,
    center: (u16, u16),
    radius: u16,
    friendly: InternedId,
    filtered: bool,
) -> Sample {
    let start = std::time::Instant::now();
    let selector = if filtered {
        grid.scan_filter(entities, |owner| owner == friendly)
    } else {
        None
    };
    let mut sample = Sample::default();
    rings(grid, selector.as_ref(), center, radius, |x, y, cell| {
        sample.visited += 1;
        let plane = if cell.is_empty_on(MovementLayer::Bridge) {
            MovementLayer::Ground
        } else {
            MovementLayer::Bridge
        };
        for member in cell.iter_layer(plane) {
            sample.owner_reads += 1;
            if entities
                .owner_with_slot_hint(member.slot, member.entity_id)
                .is_some_and(|owner| owner != friendly)
            {
                sample.offered += 1;
                let address = (u64::from(x) << 48) | (u64::from(y) << 32);
                sample.signature = sample
                    .signature
                    .rotate_left(11)
                    .wrapping_add(address ^ member.entity_id);
                break;
            }
        }
    });
    std::hint::black_box(&sample);
    sample.ns = start.elapsed().as_nanos();
    sample
}

fn extra_bytes(index: &Index) -> usize {
    std::mem::size_of::<Cache>()
        + std::mem::size_of::<Index>()
        + index.tiles.capacity() * std::mem::size_of::<Tile>()
        + index.tiles.iter().filter(|t| t.bridge.is_some()).count() * std::mem::size_of::<Plane>()
        + index.dirty.capacity() * std::mem::size_of::<u64>()
        + index.houses.direct.capacity()
        + index.houses.by_tag.capacity() * std::mem::size_of::<InternedId>()
}

fn percentile(mut data: Vec<u128>, percent: usize) -> u128 {
    data.sort_unstable();
    data[(data.len() * percent).div_ceil(100) - 1]
}

fn measure_queries(
    grid: &OccupancyGrid,
    entities: &EntityStore,
    side: u16,
    owners: u32,
    round: usize,
    scenario: &str,
    prep_ns: u128,
) {
    let mut samples = [Vec::new(), Vec::new()];
    let before = entities.lookups();
    let radius = 10;
    let span = usize::from(side - 2 * radius);
    for q in 0..(512 + 64) {
        let x = radius + ((q * 139 + 17) % span) as u16;
        let y = radius + ((q * 47 + 23) % span) as u16;
        let friendly = house(1 + u32::from(x) * owners / u32::from(side));
        let start = (q + round) % 2;
        let first = timed_query(grid, entities, (x, y), radius, friendly, start == 1);
        let last = timed_query(grid, entities, (x, y), radius, friendly, start == 0);
        assert_eq!(
            (first.offered, first.signature),
            (last.offered, last.signature)
        );
        if q >= 64 {
            samples[start].push(first);
            samples[1 - start].push(last);
        }
    }
    let after = entities.lookups();
    let index = grid.scan.index.as_ref().unwrap();
    for (mode, data) in ["original", "mask"].into_iter().zip(samples) {
        let times: Vec<_> = data.iter().map(|s| s.ns).collect();
        println!(
            "OCC_QUERY mode={mode} selective={} scenario={scenario} round={round} side={side} n={} owners={owners} queries={} radius={radius} offered={} visits={} candidates_p99={} owner_reads={} query_p50_ns={} query_p95_ns={} query_p99_ns={} shared_prep_ns={prep_ns} full_build={} updated_tiles={} index_bytes={} index_bytes_per_live={:.2} checked_pair_id_lookups={} checked_pair_index_lookups={}",
            index.selective,
            entities.len(),
            data.len(),
            data.iter().map(|s| s.offered).sum::<usize>(),
            data.iter().map(|s| s.visited).sum::<usize>(),
            percentile(data.iter().map(|s| s.visited as u128).collect(), 99),
            data.iter().map(|s| s.owner_reads).sum::<usize>(),
            percentile(times.clone(), 50),
            percentile(times.clone(), 95),
            percentile(times, 99),
            index.work.0,
            index.work.1,
            extra_bytes(index),
            extra_bytes(index) as f64 / entities.len() as f64,
            after.0 - before.0,
            after.1 - before.1
        );
    }
}

#[test]
#[ignore = "run in an optimized build with --ignored --nocapture --test-threads=1"]
fn measure_occupancy_owner_masks() {
    use std::mem::{align_of, size_of};
    use std::time::Instant;
    macro_rules! layout {
        ($($ty:ty),+)=>{$(
            println!("OCC_LAYOUT type={} bytes={} align={}",stringify!($ty),size_of::<$ty>(),align_of::<$ty>());
        )+};
    }
    layout!(
        GameEntity,
        CellOccupant,
        CellOccupancy,
        EntitySlot,
        HotRow,
        InternedId,
        EntityCategory,
        Option<std::num::NonZeroU32>,
        Tile,
        Plane,
        OccupancyGrid
    );
    for (n, side, owners) in [
        (1_000usize, 64u16, 2u32),
        (5_000, 128, 2),
        (10_000, 256, 2),
        (20_000, 256, 30),
    ] {
        let terrain = test_flat_ground_grid(side);
        for round in 0..3 {
            let mut grid = OccupancyGrid::new();
            let mut entities = EntityStore::new();
            let mut positions = Vec::with_capacity(n);
            for i in 0..n {
                let cell = (i * 40503 + 187) % (usize::from(side) * usize::from(side));
                let (x, y) = (
                    (cell / usize::from(side)) as u16,
                    (cell % usize::from(side)) as u16,
                );
                let id = i as u64 + 1;
                let owner = 1 + u32::from(x) * owners / u32::from(side);
                entities.insert(unit(id, owner, x, y));
                let layer = if x % 97 == 0 {
                    MovementLayer::Bridge
                } else {
                    MovementLayer::Ground
                };
                grid.add_with_slot(
                    x,
                    y,
                    id,
                    entities.slot_of(id),
                    layer,
                    None,
                    PrependNonBuilding,
                );
                positions.push((x, y, layer));
            }
            grid.sync_entity_slots(&entities);

            for scenario in ["cold", "stationary", "movement", "transfer", "mixed"] {
                if scenario == "movement" {
                    for (i, (x, y, layer)) in positions.iter_mut().enumerate().step_by(10) {
                        let id = i as u64 + 1;
                        grid.remove_on_layer(*x, *y, id, *layer);
                        *x = (*x + 1) % side;
                        grid.add_with_slot(
                            *x,
                            *y,
                            id,
                            entities.slot_of(id),
                            *layer,
                            None,
                            PrependNonBuilding,
                        );
                    }
                } else if scenario == "transfer" {
                    for i in (0..n).step_by(113) {
                        let id = i as u64 + 1;
                        let current = entities.get(id).unwrap().owner().index();
                        entities.change_owner(id, house(1 + current % owners));
                    }
                }
                if scenario == "mixed" {
                    for i in 0..n {
                        entities.change_owner(
                            i as u64 + 1,
                            house(1 + ((i as u32).wrapping_mul(2654435761) >> 8) % owners),
                        );
                    }
                }
                let start = Instant::now();
                grid.prepare_threat_scans(&entities, Some(&terrain), n);
                let ns = start.elapsed().as_nanos();
                measure_queries(&grid, &entities, side, owners, round, scenario, ns);
                grid.finish_threat_scans();
            }
        }
    }
}

#[test]
fn neutral_head_is_offered_before_enemy_filter_and_departures_cannot_hide_the_next_member() {
    let (mut entities, mut grid, terrain) = fixture();
    let (x, y) = (31, 20);
    // The selected enemy is 2. Neutral 0 is not allied, so house gates
    // evaluate that first offer. They do not continue to the desired enemy.
    for (id, owner) in [(641, 2), (642, 0)] {
        entities.insert(unit(id, owner, x, y));
        grid.add(x, y, id, MovementLayer::Ground, None, PrependNonBuilding);
    }
    publish(&mut grid, &entities, &terrain);
    let picks = |grid: &OccupancyGrid, entities: &EntityStore| {
        check(grid, entities, (30, 20), 1, |o| o == house(1))
    };
    assert_eq!(picks(&grid, &entities), vec![(x, y, 642)]);
    assert_eq!(
        check(&grid, &entities, (30, 20), 1, |o| o == house(0)
            || o == house(1)),
        vec![(x, y, 641)]
    );

    let layout = entities.slot_layout_version();
    entities.remove(642);
    assert_eq!(layout, entities.slot_layout_version());
    assert!(grid.threat_filter(&entities, |_| true).is_none());
    publish(&mut grid, &entities, &terrain);
    assert_eq!(picks(&grid, &entities), vec![(x, y, 641)]);
    // Reuse the same stable id. Its slot generation changes, although the
    // retained cell list still contains both ids in exactly the old order.
    entities.insert(unit(642, 1, x, y));
    publish(&mut grid, &entities, &terrain);
    assert_eq!(picks(&grid, &entities), vec![(x, y, 641)]);
    grid.remove(x, y, 641);
    publish(&mut grid, &entities, &terrain);
    assert!(picks(&grid, &entities).is_empty());
    grid.remove(x, y, 642);
    publish(&mut grid, &entities, &terrain);
    assert!(
        !grid
            .threat_filter(&entities, |_| false)
            .unwrap()
            .may_hit::<false>(31, 20)
    );
}

#[test]
fn mixed_occupation_does_not_pay_the_per_scanner_alliance_walk() {
    let (mut entities, mut grid, terrain) = fixture();
    publish(&mut grid, &entities, &terrain);
    assert!(grid.scan_filter(&entities, |_| true).is_some());
    for id in (1..=640).step_by(2) {
        entities.change_owner(id, house(2));
    }
    publish(&mut grid, &entities, &terrain);
    let mut visited = 0;
    assert!(
        grid.scan_filter(&entities, |_| {
            visited += 1;
            true
        })
        .is_none()
    );
    assert_eq!(visited, 0);
    for id in (1..=640).step_by(2) {
        entities.change_owner(id, house(1));
    }
    publish(&mut grid, &entities, &terrain);
    assert!(grid.scan_filter(&entities, |_| true).is_some());
}

#[test]
fn swapping_the_store_invalidates_a_mask_even_with_matching_versions() {
    let (first, mut grid, terrain) = fixture();
    publish(&mut grid, &first, &terrain);
    let mut staging = first.clone();
    staging.change_owner(1, house(2));
    let next = staging.clone();
    assert!(Stamp::read(&grid, &first) == Stamp::read(&grid, &next));
    assert!(grid.threat_filter(&next, |_| true).is_none());
    grid.finish_threat_scans();
    publish(&mut grid, &next, &terrain);
    assert_eq!(
        check(&grid, &next, (16, 16), 16, |o| o == house(1)),
        vec![(0, 0, 1)]
    );
    assert!(grid.threat_filter(&first, |_| true).is_none());
    publish(&mut grid, &first, &terrain);
    assert!(check(&grid, &first, (16, 16), 16, |o| o == house(1)).is_empty());
}

#[test]
fn only_busy_turns_build_and_resume_without_losing_deferred_changes() {
    let (mut entities, mut grid, terrain) = fixture();
    let count = entities.len();
    for answered in [0, 0, 1, 4, 1, 0, count] {
        grid.prepare_turn_scans(&entities, Some(&terrain), count);
        assert!(
            grid.scan.index.is_none(),
            "the logic list alone must not build"
        );
        grid.finish_turn_scans(answered);
    }
    grid.prepare_turn_scans(&entities, Some(&terrain), count);
    assert!(grid.scan_filter(&entities, |_| false).is_some());
    grid.finish_turn_scans(0);
    entities.change_owner(1, house(2));
    grid.prepare_turn_scans(&entities, Some(&terrain), count);
    assert!(grid.threat_filter(&entities, |_| false).is_none());
    grid.finish_turn_scans(count);
    grid.prepare_turn_scans(&entities, Some(&terrain), count);
    assert_eq!(
        check(&grid, &entities, (16, 16), 16, |o| o == house(1)),
        vec![(0, 0, 1)]
    );
    grid.finish_turn_scans(count);
    // Interleave owners, then make all but one friendly again during
    // the back-off interval. No stale masks can escape during the gap.
    for id in (1..=640).step_by(2) {
        entities.change_owner(id, house(2));
    }
    grid.prepare_turn_scans(&entities, Some(&terrain), count);
    assert!(grid.scan_filter(&entities, |_| false).is_none());
    assert_eq!(grid.scan.retry_after, MIXED_RETRY);
    grid.finish_turn_scans(count);
    for id in (3..=640).step_by(2) {
        entities.change_owner(id, house(1));
    }
    for left in (0..MIXED_RETRY).rev() {
        grid.prepare_turn_scans(&entities, Some(&terrain), count);
        assert!(grid.threat_filter(&entities, |_| false).is_none());
        assert_eq!(grid.scan.retry_after, left);
        grid.finish_turn_scans(count);
    }
    grid.prepare_turn_scans(&entities, Some(&terrain), count);
    assert!(grid.scan_filter(&entities, |_| false).is_some());
    assert_eq!(
        check(&grid, &entities, (16, 16), 16, |o| o == house(1)),
        vec![(0, 0, 1)]
    );
    grid.finish_turn_scans(count);
    let mut cloned = grid.clone();
    cloned.prepare_turn_scans(&entities, Some(&terrain), count);
    assert!(cloned.scan.index.is_none());
    assert_eq!(digest(&grid), digest(&cloned));
}

#[test]
fn sparse_turns_count_builds_and_include_preparation_in_costs() {
    let (entities, grid, terrain) = fixture();
    let n = entities.len();
    for due in [0usize, 1, 4, 64] {
        let mut totals = [0u128; 2];
        let mut built = [0usize; 2];
        for round in 0..48 {
            let mut outcomes = [0u64; 2];
            for method in [round % 2, 1 - round % 2] {
                let mut local = grid.clone();
                let timer = std::time::Instant::now();
                if method == 0 {
                    local.prepare_threat_scans(&entities, Some(&terrain), n);
                } else {
                    local.prepare_turn_scans(&entities, Some(&terrain), n);
                }
                built[method] += usize::from(local.scan.index.is_some());
                for q in 0..due {
                    let sample = timed_query(
                        &local,
                        &entities,
                        (8 + (q * 31 % 48) as u16, 8),
                        8,
                        house(1),
                        true,
                    );
                    outcomes[method] = outcomes[method]
                        .wrapping_mul(31)
                        .wrapping_add(sample.signature);
                }
                local.finish_turn_scans(due);
                totals[method] += timer.elapsed().as_nanos();
            }
            assert_eq!(outcomes[0], outcomes[1]);
        }
        assert_eq!(built, [48, 0]);
        eprintln!(
            "COLD_BATCH due={due} passes=48 original_ns={} adaptive_ns={} original_builds={} adaptive_builds={}",
            totals[0], totals[1], built[0], built[1]
        );
    }
}
