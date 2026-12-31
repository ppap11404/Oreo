//! Check the complete ordered candidate list against a walk of stored records.
//! The reference uses the original 8-cell plan, independently of index keys.

use super::*;
use crate::map::entities::EntityCategory;
use crate::sim::intern::test_intern;
use crate::sim::passenger::{add_cargo_members, pop_cargo_head};
use crate::sim::world::{ObjectSubstrate, Simulation};
use crate::util::fixed_math::SimFixed;
use crate::util::save_codec;

fn unit(id: u64, x: u16, y: u16) -> GameEntity {
    GameEntity::test_default(id, "MTNK", "Americans", x, y)
}

fn area(lo: Bucket, hi: Bucket) -> BucketRange {
    BucketRange::bounded(lo, hi, 4096).unwrap()
}

fn scan(store: &EntityStore, area: BucketRange, after: u64) -> Vec<u64> {
    store
        .iter_sorted()
        .filter_map(|(id, entity)| {
            let p = &entity.position;
            let cell = (i64::from(p.rx() / 8), i64::from(p.ry() / 8));
            let [x, y] = position_world_xy(p).map(|v| i64::from(v).div_euclid(2048));
            (id >= after && (area.contains(cell) || area.contains((x, y)))).then_some(id)
        })
        .collect()
}

fn check(store: &mut EntityStore, range: BucketRange, after: u64) -> Vec<u64> {
    let expected = scan(store, range, after);
    let actual = store.stored_pose_candidates(range, after);
    assert_eq!(actual, expected, "{range:?} from {after}");
    actual
}

fn at(store: &mut EntityStore, key: Bucket) -> Vec<u64> {
    check(store, area(key, key), 0)
}

#[test]
fn cross_bucket_offsets_use_both_poses_and_inclusive_stable_ids() {
    const LARGE: u64 = (1 << 40) + 5;
    let mut store = EntityStore::new();
    let mut outside = unit(LARGE, 0, 0);
    outside.position.put_world_xy([-1, -2049]);
    store.insert(outside);
    let mut crossing = unit(7, 7, 7);
    crossing
        .position
        .put_cell_offset(SimFixed::from_num(256), SimFixed::from_num(-1793));
    store.insert(crossing);
    store.insert(unit(4, 2, 2));

    let frozen = at(&mut store, (0, 0));
    assert_eq!(frozen, [4, 7, LARGE]);
    assert_eq!(at(&mut store, (1, -1)), [7]);
    assert_eq!(at(&mut store, (-1, -2)), [LARGE]);
    let both = area((-1, -2), (1, 0));
    assert_eq!(check(&mut store, both, 7), [7, LARGE]);
    assert_eq!(check(&mut store, both, LARGE), [LARGE]);
    assert!(check(&mut store, both, LARGE + 1).is_empty());

    // Preserve one membership across a cell change, then collapse two to one.
    store.get_mut(7).unwrap().position.put_world_xy([2048, -1]);
    assert_eq!(at(&mut store, (0, 0)), [4, LARGE]);
    assert_eq!(at(&mut store, (1, -1)), [7]);
    assert_eq!(at(&mut store, (1, 0)), [7]);
    store.get_mut(7).unwrap().position.put_world_xy([2048, 1]);
    assert_eq!(at(&mut store, (1, 0)), [7]);
    assert!(at(&mut store, (1, -1)).is_empty());
    assert!(
        !store
            .spatial
            .as_ref()
            .unwrap()
            .buckets
            .contains_key(&(1, -1))
    );
    assert_eq!(frozen, [4, 7, LARGE]);
}

#[test]
fn pure_movement_is_visible_without_draining_other_readers() {
    let mut store = EntityStore::new();
    store.insert(unit(10, 7, 2));
    store.insert(unit(20, 2, 7));
    for reader in [
        TouchReader::BlockerPlane,
        TouchReader::EntryBlockers,
        TouchReader::ExpiryListeners,
    ] {
        assert_eq!(store.take_touched(reader), Touched::All);
    }
    assert_eq!(store.take_looks(), Touched::All);
    assert_eq!(at(&mut store, (0, 0)), [10, 20]);
    let a = store.slot_of(10).unwrap();
    let b = store.slot_of(20).unwrap();
    store.begin_pass();
    assert!(!store.written_this_pass(10));
    store
        .with_steady_preserving_mut_at_slot(a, 10, true, None, |e| {
            e.position.set_rx_for_test(8);
            e.on_bridge.store(true);
        })
        .unwrap();
    store
        .with_non_expiry_mut_at_slot(b, 20, |e| {
            e.position.set_sub_y_for_test(SimFixed::from_num(256));
        })
        .unwrap();
    let before = (store.hand_outs(), store.lookups().0);
    assert_eq!(at(&mut store, (1, 0)), [10]);
    assert_eq!(at(&mut store, (0, 1)), [20]);
    assert_eq!(at(&mut store, (0, 0)), [20]);
    assert_eq!(store.hand_outs(), before.0);
    assert_eq!(
        store.lookups().0 - before.1,
        2,
        "one refresh per id across three queries"
    );
    assert!(store.written_this_pass(10));
    assert!(store.get(10).unwrap().on_bridge());
    for reader in [TouchReader::BlockerPlane, TouchReader::EntryBlockers] {
        assert_eq!(store.take_touched(reader), Touched::Ids(vec![10, 20]));
    }
    assert_eq!(
        store.take_touched(TouchReader::ExpiryListeners),
        Touched::Ids(vec![])
    );
    assert_eq!(store.take_looks(), Touched::Ids(vec![]));

    // Draining another reader first must not hide the next write.
    store.get_slot_mut(a).unwrap().position.set_rx_for_test(32);
    assert_eq!(
        store.take_touched(TouchReader::ExpiryListeners),
        Touched::Ids(vec![10])
    );
    assert_eq!(at(&mut store, (4, 0)), [10]);
}

#[test]
fn stored_population_keeps_layers_flight_cargo_garrison_and_limbo_distinct_from_occupancy() {
    let mut world = ObjectSubstrate::default();
    for (id, category) in [
        (1, EntityCategory::Unit),
        (2, EntityCategory::Unit),
        (3, EntityCategory::Aircraft),
        (4, EntityCategory::Infantry),
        (5, EntityCategory::Structure),
        (6, EntityCategory::Infantry),
    ] {
        world.entities.insert(GameEntity::test_default_of_category(
            id,
            "TEST",
            "Americans",
            4,
            4,
            category,
        ));
    }
    assert_eq!(at(&mut world.entities, (0, 0)), [1, 2, 3, 4, 5, 6]);

    world.entities.change_owner(2, test_intern("Russians"));
    world.entities.get_mut(2).unwrap().on_bridge.store(true);
    world.entities.set_air_membership(3, Some(12), 8);
    world.entities.get_mut(3).unwrap().position.put_z(4096);
    for id in [4, 6] {
        world
            .entities
            .get_mut(id)
            .unwrap()
            .lifecycle
            .set_in_limbo_for_test(true);
    }
    assert!(add_cargo_members(&mut world.entities, 1, &[(4, 1.0)]));
    assert_eq!(world.attach_garrison_occupant(5, 6), Some(1));
    assert_eq!(at(&mut world.entities, (0, 0)), [1, 2, 3, 4, 5, 6]);
    assert_eq!(
        world.entities.get(2).unwrap().owner(),
        test_intern("Russians")
    );
    assert!(world.entities.get(2).unwrap().on_bridge());
    assert_eq!(
        world.entities.get(3).unwrap().position.exact_z_leptons(),
        Some(4096)
    );
    for (rider, carrier) in [(4, 1), (6, 5)] {
        let entity = world.entities.get(rider).unwrap();
        assert!(entity.in_limbo());
        assert_eq!(
            entity.passenger_role().inside_transport(),
            Some((carrier, false))
        );
    }

    // Follow the stored pose, even while the tracker still names its old bucket.
    world
        .entities
        .get_mut(3)
        .unwrap()
        .position
        .put_world_xy([4096, 0]);
    world
        .entities
        .get_mut(1)
        .unwrap()
        .position
        .put_world_xy([8192, 0]);
    assert_eq!(at(&mut world.entities, (2, 0)), [3]);
    assert_eq!(at(&mut world.entities, (4, 0)), [1]);
    assert_eq!(at(&mut world.entities, (0, 0)), [2, 4, 5, 6]);
    assert_eq!(
        world.entities.get(3).unwrap().air_spatial_bucket(),
        Some(12)
    );

    assert_eq!(pop_cargo_head(&mut world.entities, 1), Some(4));
    let rider = world.entities.get_mut(4).unwrap();
    rider.passenger_role_mut().clear_carrier_relation();
    rider.lifecycle.set_in_limbo_for_test(false);
    rider.position.put_world_xy([8193, 1]);
    world.entities.set_air_membership(3, None, 0);
    world.entities.get_mut(3).unwrap().position.put_z(0);
    world.entities.get_mut(2).unwrap().on_bridge.store(false);
    world.entities.get_mut(2).unwrap().health.set_for_test(0);
    assert_eq!(at(&mut world.entities, (4, 0)), [1, 4]);
    assert_eq!(at(&mut world.entities, (2, 0)), [3]);
    assert_eq!(at(&mut world.entities, (0, 0)), [2, 5, 6]);
    assert!(!world.entities.get(2).unwrap().is_alive());
    world.entities.remove(2);
    assert_eq!(at(&mut world.entities, (0, 0)), [5, 6]);
}

#[test]
fn replacement_compaction_and_multiple_writes_publish_only_the_final_pose() {
    let mut store = EntityStore::new();
    for id in 1..=192 {
        store.insert(unit(id, id as u16, 7));
    }
    let all = area((0, 0), (32, 4));
    assert_eq!(check(&mut store, all, 0).len(), 192);
    let version = store.slot_layout_version();
    for id in 1..=64 {
        store.remove(id);
    }
    assert_ne!(store.slot_layout_version(), version);
    store.insert(unit(4, 241, 1));
    store.insert(unit(88, 240, 1));
    store.remove(99);
    store.insert(unit(99, 240, 1));
    store.insert(unit(300, 240, 1));
    store.get_mut(120).unwrap().position.set_rx_for_test(253);
    store.get_mut(120).unwrap().position.set_rx_for_test(240);
    assert_eq!(at(&mut store, (30, 0)), [4, 88, 99, 120, 300]);
    assert!(at(&mut store, (31, 0)).is_empty());
    assert_eq!(check(&mut store, all, 0).len(), 130);
    assert!(!at(&mut store, (11, 0)).contains(&88));
    assert!(!at(&mut store, (12, 0)).contains(&99));
    store.for_each_entry_mut(
        |_| true,
        |entry| {
            if entry.id() % 2 == 0 {
                entry.into_mut().position.set_ry_for_test(16);
            }
        },
    );
    check(&mut store, area((0, 2), (32, 2)), 90);
    for entity in store.values_mut() {
        entity.position.set_ry_for_test(31);
    }
    assert!(check(&mut store, area((0, 0), (32, 2)), 0).is_empty());
    assert_eq!(check(&mut store, area((0, 3), (32, 3)), 0).len(), 130);
}

#[test]
fn crowded_rows_merge_departures_arrivals_and_dual_memberships_in_one_commit() {
    let mut store = EntityStore::new();
    for id in 1..=1536 {
        store.insert(unit(id, (id % 3 * 8 + 7) as u16, 3));
    }
    let range = area((0, 0), (4, 0));
    assert_eq!(check(&mut store, range, 0).len(), 1536);

    for id in 1..=1536 {
        if id % 7 == 0 {
            store.remove(id);
            continue;
        }
        let p = &mut store.get_mut(id).unwrap().position;
        p.set_rx_for_test(((id + 1) % 3 * 8 + 7) as u16);
        if id % 5 == 0 {
            p.set_sub_x_for_test(SimFixed::from_num(256));
        }
    }
    // Tail appends can be processed while edits to lower ids are pending.
    for id in 1537..=1600 {
        store.insert(unit(id, (id % 3 * 8) as u16, 2));
    }
    for x in 0..=3 {
        at(&mut store, (x, 0));
    }
    for after in [0, 17, 1017, 1535, 1600, 1601] {
        check(&mut store, range, after);
    }

    store.for_each_entry_mut(
        |_| true,
        |entry| {
            entry.into_mut().position.put_world_xy([8192, 0]);
        },
    );
    let remaining = store.len();
    assert_eq!(at(&mut store, (4, 0)).len(), remaining);
    assert!(check(&mut store, area((0, 0), (3, 0)), 0).is_empty());
    let index = store.spatial.as_ref().unwrap();
    assert_eq!(index.buckets.len(), 1);
    assert_eq!(index.previous.len(), remaining);
}

#[test]
fn dormant_clone_restore_and_overflow_keep_derived_state_out_of_saves_and_hashes() {
    let mut sim = Simulation::default();
    let store = &mut sim.substrate.entities;
    store.insert(unit(1, 7, 7));
    store.insert(unit(2, 5, 5));
    let reader = TouchReader::Spatial as usize;
    for i in 0..128 {
        store
            .get_mut(1 + i % 2)
            .unwrap()
            .position
            .set_rx_for_test(7);
    }
    assert!(store.spatial.is_none());
    assert_eq!(store.touched.reader_capacity_bytes(reader), 0);
    let saved = save_codec::serialize(&*store).unwrap();
    let hash = sim.state_hash();
    assert_eq!(at(&mut sim.substrate.entities, (0, 0)), [1, 2]);
    assert_eq!(sim.state_hash(), hash);
    let store = &mut sim.substrate.entities;
    assert_eq!(save_codec::serialize(&*store).unwrap(), saved);
    let restored: EntityStore = save_codec::deserialize(&saved).unwrap();
    for mut copy in [store.clone(), restored] {
        assert!(copy.spatial.is_none());
        assert_eq!(copy.touched.reader_capacity_bytes(reader), 0);
        assert_eq!(at(&mut copy, (0, 0)), [1, 2]);
        copy.get_mut(2).unwrap().position.set_rx_for_test(16);
        assert_eq!(at(&mut copy, (2, 0)), [2]);
        assert!(at(store, (2, 0)).is_empty());
    }

    // Non-slot notes may overflow while no reader runs. The next access must
    // rebuild from the store, even after a further move while All is set.
    for i in 0..5000 {
        store.change_owner(1 + i % 2, test_intern("Americans"));
    }
    store.get_mut(1).unwrap().position.set_ry_for_test(24);
    let lookups = store.lookups();
    assert_eq!(at(store, (0, 3)), [1]);
    assert_eq!(at(store, (0, 0)), [2]);
    assert_eq!(store.lookups(), lookups, "full walk, then hot read");

    store.get_mut(2).unwrap().position.set_rx_for_test(32);
    assert!(store.touched.reader_capacity_bytes(reader) > 0);
    store.remove(1);
    store.remove(2);
    assert!(at(store, (4, 0)).is_empty());
    assert!(store.spatial.is_none());
    assert_eq!(store.touched.reader_capacity_bytes(reader), 0);
    store.insert(unit(2, 32, 0));
    assert_eq!(at(store, (4, 0)), [2]);
    assert!(at(store, (0, 0)).is_empty());
}

/// Isolated query timings only. Run with live-read assertions disabled for
/// measurements. Capacity payload excludes table controls and allocator slack.
#[test]
#[ignore = "local stored-pose index cost and capacity probe"]
fn measure_stored_pose_queries() {
    use crate::sim::entity_store::{EntitySlot, HotRow};
    use crate::sim::touch_log::TouchLogs;
    use crate::util::time::Instant;
    use std::hint::black_box;
    use std::mem::{align_of, size_of};

    fn percentile(samples: &mut [u64], p: usize) -> u64 {
        samples.sort_unstable();
        samples[(samples.len() * p).div_ceil(100) - 1]
    }
    let inline_bytes = size_of::<TouchLogs<4>>() - size_of::<TouchLogs<3>>()
        + size_of::<Option<Box<StoredPoseIndex>>>();
    eprintln!(
        "stored_pose_layout entity_bytes={} entity_align={} slot_bytes={} slot_align={} hot_row_bytes={} hot_row_align={} index_inline_delta={} live_checks={}",
        size_of::<GameEntity>(),
        align_of::<GameEntity>(),
        size_of::<EntitySlot>(),
        align_of::<EntitySlot>(),
        size_of::<HotRow>(),
        align_of::<HotRow>(),
        inline_bytes,
        live_read_check_enabled()
    );
    let range = area((0, 0), (2, 2));
    for count in [1000u64, 5000, 10_000, 20_000] {
        for dense in [false, true] {
            let mut store = EntityStore::new();
            for i in 0..count {
                let (x, y) = if dense {
                    (4, 4)
                } else {
                    ((i % 128) * 8 + 4, (i / 128 % 128) * 8 + 4)
                };
                store.insert(unit(i + 1, x as u16, y as u16));
            }
            let start = Instant::now();
            let cold = store.stored_pose_candidates(range, 0);
            let cold_ns = start.elapsed().as_nanos();
            assert_eq!(cold, scan(&store, range, 0));
            for moved in [0u64, 16] {
                let mut timings = Vec::new();
                let mut scans = Vec::new();
                let mut candidates = Vec::new();
                let mut index_updates = 0;
                let mut log_peak = 0;
                for step in 0..208 {
                    for id in 1..=moved {
                        let x = if step % 2 == 0 { 32 } else { 4 };
                        store
                            .get_mut(id)
                            .unwrap()
                            .position
                            .put_world_xy([x * 256, 1024]);
                    }
                    log_peak = log_peak.max(
                        store
                            .touched
                            .reader_capacity_bytes(TouchReader::Spatial as usize),
                    );
                    let before = store.lookups().0;
                    let start = Instant::now();
                    let result = black_box(store.stored_pose_candidates(range, 0));
                    let elapsed = start.elapsed().as_nanos() as u64;
                    let updates = store.lookups().0 - before;
                    let start = Instant::now();
                    let reference = black_box(scan(&store, range, 0));
                    let scan_ns = start.elapsed().as_nanos() as u64;
                    assert_eq!(result, reference);
                    assert_eq!(updates, moved);
                    if step >= 16 {
                        timings.push(elapsed);
                        scans.push(scan_ns);
                        candidates.push(result.len() as u64);
                        index_updates += updates;
                    }
                }
                let index = store.spatial.as_ref().unwrap();
                let reverse_bytes = index.previous.capacity() * size_of::<(u64, [Bucket; 2])>();
                let bucket_bytes = index.buckets.capacity() * size_of::<(Bucket, Vec<u64>)>()
                    + index
                        .buckets
                        .values()
                        .map(|v| v.capacity() * size_of::<u64>())
                        .sum::<usize>();
                let payload_bytes = size_of::<StoredPoseIndex>() + reverse_bytes + bucket_bytes;
                eprintln!(
                    "stored_pose n={count} dense={dense} moved={moved} cold_ns={cold_ns} queries={} candidates_p99={} index_updates={index_updates} query_p95_ns={} query_p99_ns={} scan_p95_ns={} scan_p99_ns={} buckets={} reverse_bytes={reverse_bytes} bucket_bytes={bucket_bytes} index_payload_bytes={payload_bytes} log_peak_bytes={log_peak}",
                    timings.len(),
                    percentile(&mut candidates, 99),
                    percentile(&mut timings, 95),
                    percentile(&mut timings, 99),
                    percentile(&mut scans, 95),
                    percentile(&mut scans, 99),
                    index.buckets.len()
                );
            }
        }
    }
}
