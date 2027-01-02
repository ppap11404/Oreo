use super::*;
use crate::sim::projectile::{ProjectileCoord, ProjectileTarget, tests::spawn};
use crate::util::save_codec;

fn add(store: &mut ProjectileStore, id: u64, x: i32, y: i32, z: i32) {
    let mut shot = spawn(ProjectileTarget::None);
    shot.origin = ProjectileCoord::new(x, y, z);
    store.spawn(id, shot);
}

// This oracle deliberately does not use the bucket conversion routine.
fn check(store: &mut ProjectileStore, area: BucketRange) -> Vec<u64> {
    let reference: Vec<_> = store
        .iter()
        .filter_map(|(&id, p)| {
            let c = p.position();
            let x = i64::from(c.x.div_euclid(2048));
            let y = i64::from(c.y.div_euclid(2048));
            area.keys().any(|b| b == (x, y)).then_some(id)
        })
        .collect();
    let actual = store.projectiles_in(area);
    assert_eq!(actual, reference);
    actual
}

fn point(x: i32, y: i32) -> BucketRange {
    BucketRange::swept([x, y], [x, y], 0, 1).unwrap()
}

#[test]
fn committed_flight_and_expiry_have_independent_readers() {
    let mut store = ProjectileStore::default();
    add(&mut store, 100, 2047, 0, 90);
    assert_eq!(check(&mut store, point(2047, 0)), [100]);
    assert_eq!(store.take_touched(), Touched::All);
    let mut planned = store.get(100).unwrap().clone();
    planned.set_position_for_test(ProjectileCoord::new(18800, -1, 9000));
    assert!(check(&mut store, point(18800, -1)).is_empty());
    store.commit_pure_flight(100, planned);
    assert_eq!(store.take_touched(), Touched::Ids(vec![]));
    assert!(check(&mut store, point(2047, 0)).is_empty());
    assert_eq!(check(&mut store, point(18800, -1)), [100]);
    let mut another = store.get(100).unwrap().clone();
    another.set_target_for_test(ProjectileTarget::Entity(99));
    another.set_position_for_test(ProjectileCoord::new(-2049, 0, 23));
    store.commit_pure_flight(100, another);
    assert_eq!(check(&mut store, point(-2049, 0)), [100]);
    assert_eq!(store.take_touched(), Touched::Ids(vec![100]));
    let mut up = store.get(100).unwrap().clone();
    up.set_position_for_test(ProjectileCoord::new(-2049, 0, i32::MAX));
    store.commit_pure_flight(100, up);
    let local = check(&mut store, point(-2049, 0));
    assert_eq!(
        store
            .projectile_candidates(Some(&local))
            .next()
            .unwrap()
            .1
            .position()
            .z,
        i32::MAX
    );
    assert_eq!(store.take_touched(), Touched::Ids(vec![]));
}

#[test]
fn swept_candidates_include_intermediate_buckets_once_in_stable_order() {
    let mut store = ProjectileStore::default();
    for (id, x) in [
        (500, 0),
        (3, -1),
        (7, 2048),
        (29, 2050),
        (13, -4096),
        (8, 4096),
        (45, 20000),
    ] {
        add(&mut store, id, x, 0, id as i32);
    }
    let sweep = BucketRange::swept([-4096, 0], [4096, 0], 0, 8).unwrap();
    assert_eq!(check(&mut store, sweep), [3, 7, 8, 13, 29, 500]);
    // Exercise swap-remove with two members of one bucket, then remove the
    // swapped item. Stale ids from an earlier query are checked on dereference.
    let old = check(&mut store, point(2048, 0));
    store.remove(7);
    assert_eq!(check(&mut store, sweep), [3, 8, 13, 29, 500]);
    assert_eq!(
        store
            .projectile_candidates(Some(&old))
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        [29]
    );
    store
        .get_mut(29)
        .unwrap()
        .set_position_for_test(ProjectileCoord::new(30000, 33, 0));
    store.remove(500);
    add(&mut store, 212, 0, 0, 0);
    assert_eq!(check(&mut store, sweep), [3, 8, 13, 212]);
    for (_, p) in store.iter_mut() {
        p.set_position_for_test(ProjectileCoord::new(i32::MAX, i32::MIN, 9));
    }
    assert!(check(&mut store, sweep).is_empty());
    assert_eq!(
        check(&mut store, point(i32::MAX, i32::MIN)),
        [3, 8, 13, 29, 45, 212]
    );
}

#[test]
fn index_is_lazy_reconstructible_and_releases_its_high_water_storage() {
    let mut store = ProjectileStore::default();
    for id in 1..=63 {
        add(&mut store, id, 0, 0, 0);
    }
    assert!(store.local_projectiles([0, 0], 1).is_none());
    add(&mut store, 64, 0, 8192, 0);
    assert!(store.local_projectiles([0, 0], -1).is_none());
    assert!(store.local_projectiles([0, 0], i32::MAX).is_none());
    assert_eq!(store.projectile_candidates(None).count(), 64);
    assert!(!store.spatial.active());
    assert_eq!(store.touched.reader_capacity_bytes(SPATIAL), 0);
    let bytes = save_codec::serialize(&store).unwrap();
    // This single bucket covers all but one projectile. Fall back before
    // materializing 63 sorted candidates and re-reading them by index.
    assert!(store.local_projectiles([0, 0], 0).is_none());
    assert!(!store.spatial.active());
    assert_eq!(store.touched.reader_capacity_bytes(SPATIAL), 0);
    assert_eq!(exact(&store, None, [0, 0], 0).len(), 63);
    assert_eq!(store.local_projectiles([0, 8192], 0), Some(vec![64]));
    assert!(store.spatial.active());
    assert_eq!(save_codec::serialize(&store).unwrap(), bytes);
    let restored: ProjectileStore = save_codec::deserialize(&bytes).unwrap();
    for mut cold in [store.clone(), restored] {
        assert!(!cold.spatial.active());
        assert_eq!(cold.local_projectiles([0, 8192], 0), Some(vec![64]));
        cold.remove(64);
        assert!(check(&mut cold, point(0, 8192)).is_empty());
    }
    assert_eq!(check(&mut store, point(0, 8192)), [64]);
    // Saturate a reader that has had no queries while successive flights move.
    for step in 0..5300 {
        store
            .get_mut(1 + step % 64)
            .unwrap()
            .set_position_for_test(ProjectileCoord::new(step as i32, -1, 0));
    }
    assert_eq!(check(&mut store, point(5299, -1)).len(), 64);
    for id in 1..=64 {
        store.remove(id);
    }
    assert!(!store.spatial.active());
    assert_eq!(store.touched.reader_capacity_bytes(SPATIAL), 0);
}

fn exact(store: &ProjectileStore, ids: Option<&[u64]>, at: [i32; 2], r: i32) -> Vec<(u128, u64)> {
    let mut hits = Vec::new();
    for (id, shot) in store.projectile_candidates(ids) {
        let x = i128::from(shot.position().x) - i128::from(at[0]);
        let y = i128::from(shot.position().y) - i128::from(at[1]);
        let distance = ((x * x + y * y) as u128).isqrt().min(i32::MAX as u128);
        if r < 0 || distance <= r as u128 {
            hits.push((distance, id));
        }
    }
    hits.sort_unstable();
    hits
}

#[test]
fn same_tick_birth_removal_and_homing_keep_the_full_ordered_range_hits() {
    let mut store = ProjectileStore::default();
    for id in 1..=560u64 {
        let x = (id as i32 * 211) % 73621 - 22040;
        let y = (id as i32 * 139) % 23111 - 1000;
        add(&mut store, id, x, y, id as i32);
    }
    let mut accelerated = 0;
    for i in 0..256 {
        let id = 1 + (i * 71 % 560) as u64;
        let at = [(i * 1701) % 19653 - 862, (i * 877) % 23843];
        let r = [0, 255, 2048, 3200, 257, i32::MAX, -1, 1][i as usize % 8];
        if i % 3 == 0 {
            store.remove(id);
            add(&mut store, id, at[0], at[1], i);
        } else {
            let mut flight = store.get(id).unwrap().clone();
            flight.set_position_for_test(ProjectileCoord::new(at[0] + 1, at[1], i));
            store.commit_pure_flight(id, flight);
        }
        let ids = store.local_projectiles(at, r);
        accelerated += usize::from(ids.is_some());
        assert_eq!(
            exact(&store, ids.as_deref(), at, r),
            exact(&store, None, at, r)
        );
    }
    assert!(accelerated >= 180);
}

#[test]
#[ignore = "diagnostic benchmark; run single-threaded, without debug full-scan assertions"]
fn measure_bullet_candidates() {
    use std::time::Instant;
    use std::mem::size_of;
    for (count, dense) in [(64u64, false), (4096, false), (20000, false), (20000, true)] {
        let mut store = ProjectileStore::default();
        for id in 1..=count {
            let xy = if dense {
                [0, 0]
            } else {
                [(id * 17 % 1024) as i32 * 256, (id * 113 % 997) as i32 * 256]
            };
            add(&mut store, id, xy[0], xy[1], 0);
        }
        let probe = BucketRange::swept([0, 0], [0, 0], 2048, 256).unwrap();
        let start = Instant::now();
        let built = store.projectiles_in(probe);
        let build_us = start.elapsed().as_micros();
        assert_eq!(check(&mut store, probe), built);
        let start = Instant::now();
        for id in 1..=count.min(512) {
            store
                .get_mut(id)
                .unwrap()
                .set_position_for_test(ProjectileCoord::new(-10, 0, 1));
        }
        let ids = store.projectiles_in(probe);
        let delta_us = start.elapsed().as_micros();
        assert_eq!(check(&mut store, probe), ids);
        let mut indexed_ns = Vec::with_capacity(400);
        let mut scan_ns = Vec::with_capacity(400);
        let mut fallback_scans = 0;
        for step in 0..424 {
            let start = Instant::now();
            let local = store.local_projectiles([0, 0], 2048);
            let next = std::hint::black_box(exact(&store, local.as_deref(), [0, 0], 2048));
            let indexed = start.elapsed().as_nanos();
            let start = Instant::now();
            let full = std::hint::black_box(exact(&store, None, [0, 0], 2048));
            let scan = start.elapsed().as_nanos();
            assert_eq!(next, full);
            if step >= 24 {
                fallback_scans += usize::from(local.is_none());
                indexed_ns.push(indexed);
                scan_ns.push(scan);
            }
        }
        indexed_ns.sort_unstable();
        scan_ns.sort_unstable();
        let grid = store.spatial.grid.as_ref().unwrap();
        let capacity_bytes = size_of::<Grid>()
            + grid.rows.capacity() * size_of::<(Bucket, Vec<u64>)>()
            + grid
                .rows
                .values()
                .map(|row| row.capacity() * size_of::<u64>())
                .sum::<usize>()
            + grid.slots.capacity() * size_of::<(u64, (Bucket, usize))>();
        println!(
            "projectile count={count} dense={dense} candidates={} updates={} bucket_payload_capacity_bytes={capacity_bytes} build_us={build_us} update_us={delta_us} queries=400 fallback_scans={fallback_scans} query_p95_ns={} query_p99_ns={} scan_p95_ns={} scan_p99_ns={}",
            ids.len(),
            count.min(512),
            indexed_ns[379],
            indexed_ns[395],
            scan_ns[379],
            scan_ns[395]
        );
    }
}

#[test]
fn concentrated_cold_queries_can_skip_a_build_without_changing_real_hits() {
    use std::time::Instant;
    for count in [64u64, 2000, 20_000] {
        let mut store = ProjectileStore::default();
        for id in 1..=count {
            let xy = if id <= 6 || id > count - 6 { 0 } else { 8192 };
            add(&mut store, id, xy, 0, 0);
        }
        // A deliberately unrepresentative sample must still find every id.
        let start = Instant::now();
        let ids = store.local_projectiles([0, 0], 0);
        assert!(ids.is_none());
        let actual = exact(&store, ids.as_deref(), [0, 0], 0);
        let first_cost = start.elapsed().as_nanos();
        assert_eq!(actual.len(), 12);
        assert!(!store.spatial.active());
        assert_eq!(actual, exact(&store, None, [0, 0], 0));
        let start = Instant::now();
        let warm_grid = store.local_projectiles([0, 0], 0).expect("defer only once");
        let found = exact(&store, Some(&warm_grid), [0, 0], 0);
        let index_cost = start.elapsed().as_nanos();
        assert_eq!(actual, found);
        assert_eq!(store.local_projectiles([0, 0], 0), Some(warm_grid));
        eprintln!(
            "COLD_SALVO count={count} full_with_sample_ns={first_cost} force_build_ns={index_cost}"
        );
    }
}

#[test]
fn spatial_launch_lookup_excludes_existing_rounds_and_selects_the_first_live_match() {
    use crate::sim::spatial::SpatialUse;
    use crate::sim::spatial::observation::measure;

    let mut initial = ProjectileStore::default();
    for id in 1..=512 {
        add(&mut initial, id, 1, 0, 0);
    }
    for id in (3..=510).step_by(3) {
        initial.remove(id);
    }
    // Synthetic injections beyond the cursor, including an existing
    // same-source, same-kind shot ahead of the real allocation.
    add(&mut initial, 701, 1, 0, 0);
    add(&mut initial, 900, 1, 0, 0);
    for fire in [false, true] {
        let run = |reference| {
            let mut store = initial.clone();
            measure(reference, || {
                let probe = SpatialQuery::new(SpatialUse::Launch);
                let window = probe.before_launch(&store, 700, 7);
                if fire {
                    // Wrong source, wrong type, removed before return, then
                    // two eligible launches in reverse insertion order.
                    add(&mut store, 700, 1, 0, 0);
                    store.get_mut(700).unwrap().set_source_id_for_test(8);
                    add(&mut store, 702, 2, 0, 0);
                    add(&mut store, 703, 1, 0, 0);
                    add(&mut store, 711, 1, 0, 0);
                    add(&mut store, 705, 1, 0, 0);
                    store.remove(703);
                }
                window.first_match(&store, |p| p.position().x == 1)
            })
        };
        let (full, all) = run(true);
        let (indexed, sample) = run(false);
        assert_eq!(indexed, full);
        assert_eq!(full, fire.then_some(705));
        assert_eq!(sample[0].candidates, if fire { 6 } else { 4 });
        assert!(all[0].candidates > 680);
    }
}

#[test]
fn spatial_launch_window_handles_empty_first_and_last_possible_ids() {
    use crate::sim::spatial::SpatialUse;
    for first in [0, 1, u64::MAX - 1, u64::MAX] {
        let mut store = ProjectileStore::default();
        let probe = SpatialQuery::new(SpatialUse::Launch);
        let before = probe.before_launch(&store, first, 7);
        add(&mut store, first, 1, 0, 0);
        assert_eq!(before.first_match(&store, |_| true), Some(first));
        let before = probe.before_launch(&store, first, 7);
        assert_eq!(before.first_match(&store, |_| true), None);
        if first != u64::MAX {
            let before = probe.before_launch(&store, first, 7);
            add(&mut store, u64::MAX, 1, 0, 0);
            assert_eq!(before.first_match(&store, |_| true), Some(u64::MAX));
        }
    }
}

#[test]
#[ignore = "measure the search around synchronous fire, including insertion"]
fn measure_spatial_launch_lookup() {
    use crate::sim::spatial::SpatialUse;
    use crate::sim::spatial::observation::{measure, report};
    const TICKS: usize = 128;
    let mut store = ProjectileStore::default();
    for id in 1..=2048 {
        add(&mut store, id, 0, 0, 0);
    }
    let mut run = |reference| {
        measure(reference, || {
            for tick in 0..TICKS as u64 {
                let first = 3000 + tick;
                let probe = SpatialQuery::new(SpatialUse::Launch);
                let window = probe.before_launch(&store, first, 7);
                add(&mut store, first, 0, 0, 0);
                assert_eq!(window.first_match(&store, |_| true), Some(first));
                drop(probe);
                store.remove(first);
            }
        })
        .1
    };
    let local = run(false);
    let full = run(true);
    assert!(local.iter().all(|s| s.candidates == 1));
    assert!(full.iter().all(|s| s.candidates == 4097));
    report("suffix", &local, TICKS);
    report("full", &full, TICKS);
}
