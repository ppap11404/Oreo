//! Exercise the same Host and Reader as gameplay callbacks, including their
//! scan limits. Compare the whole page, not just its matching objects.

use super::super::{
    FrameEffects, GameEntity, Host, IniFile, ModuleSource, RuleSet, SimRng, Simulation, cell_ref,
};
use super::*;
use crate::util::fixed_math::SimFixed;
use vera20k_wasm_ext::{FindPage, MAX_SCAN, SCOPE_CELLS, SimHost, Status};

fn unit(id: u64, x: u16, y: u16) -> GameEntity {
    let mut entity = GameEntity::test_default(id, "MTNK", "Americans", x, y);
    entity
        .position
        .put_cell_offset(SimFixed::from_num(128), SimFixed::from_num(128));
    entity
}

fn query() -> Query {
    Query {
        scope: SCOPE_OBJECTS,
        area: Area::Rect {
            cell: cell_ref(7, 7),
            width: 1,
            height: 1,
        },
        type_ref: 0,
        owner: 0,
        viewpoint: 0,
        after: 0,
        clauses: Vec::new(),
        max_scan: MAX_SCAN,
    }
}

fn with_host(f: impl FnOnce(&mut Host<'_, '_>)) {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=MTNK\n[MTNK]\nStrength=300\n",
    ))
    .unwrap();
    f(&mut Host {
        spatial: Spatial::new(true),
        sim: &mut Simulation::default(),
        rules: &rules,
        overlay_registry: None,
        frame_effects: &mut FrameEffects::default(),
        rng: &mut SimRng::new(0),
        source: ModuleSource::Mod,
        orders: &mut Vec::new(),
        rules_ini: None,
    });
}

#[test]
fn ineligible_queries_do_not_consume_an_export_build() {
    let mut store = EntityStore::new();
    let mut plan = Spatial::new(true);
    let mut q = query();
    for id in 1..128 {
        store.insert(unit(id, 3000, 3000));
    }
    assert_eq!(plan.select(&mut store, &q), None);
    store.insert(unit(128, 7, 7));
    assert_eq!(Spatial::new(false).select(&mut store, &q), None);
    q.owner = 1;
    assert_eq!(plan.select(&mut store, &q), None);
    q.owner = 0;
    q.scope = SCOPE_CELLS;
    assert_eq!(plan.select(&mut store, &q), None);
    q.scope = SCOPE_OBJECTS;
    let rect = |width| Area::Rect {
        cell: cell_ref(0, 0),
        width,
        height: 1,
    };
    for area in [
        Area::Map,
        rect(0),
        rect(2049),
        rect(i32::MAX),
        Area::Circle { cell: 0, radius: 1 },
        Area::Circle {
            cell: cell_ref(u16::MAX, u16::MAX),
            radius: i32::MAX,
        },
    ] {
        q.area = area;
        assert_eq!(plan.select(&mut store, &q), None);
    }
    assert_eq!(plan.builds, 0);
    q.area = Area::Rect {
        cell: cell_ref(0, 0),
        width: 2048,
        height: 8,
    };
    assert_eq!(plan.select(&mut store, &q), Some((vec![128], 128)));
    q.after = 128;
    assert_eq!(plan.select(&mut store, &q), Some((vec![128], 0)));
    q.after = 129;
    assert_eq!(plan.select(&mut store, &q), Some((vec![], 0)));
}

/// Replay the old per-export bucket candidates through the same exact reader.
/// The supplied list includes misses, which cost work before the shape test.
fn page(
    host: &mut Host<'_, '_>,
    q: &Query,
    cap: usize,
    candidates: &[u64],
    charge: u64,
) -> FindPage {
    let (mut expected, rc) = host
        .reader()
        .find_objects(q, cap, Some(candidates))
        .unwrap();
    expected.skipped += charge;
    assert_eq!(rc, Status::Ok);
    let (actual, status) = host.find(q, cap).unwrap();
    assert_eq!(status, rc);
    assert_eq!(actual, expected);
    actual
}

#[test]
fn export_charges_and_resume_do_not_depend_on_physical_rebuilds() {
    with_host(|host| {
        let store = &mut host.sim.substrate.entities;
        for id in 5..=128 {
            store.insert(unit(id, 32, 32));
        }
        store.insert(unit(1, 7, 7));
        let mut crossing = unit(2, 8, 7);
        crossing
            .position
            .set_sub_x_for_test(SimFixed::from_num(-128));
        store.insert(crossing);
        store.insert(unit(3, 6, 7));
        store.insert(unit(4, 7, 7));

        let mut q = query();
        q.max_scan = 2;
        let first = page(host, &q, 128, &[1, 2, 3, 4], 128);
        assert_eq!(first.found, [(1, 1)]);
        assert_eq!((first.scanned, first.resume), (2, Some(3)));
        q.after = 3;
        let second = page(host, &q, 128, &[3, 4], 0);
        assert_eq!(second.found, [(4, 4)]);

        q.after = 0;
        q.max_scan = MAX_SCAN;
        q.area = Area::Circle {
            cell: cell_ref(7, 7),
            radius: 0,
        };
        let circle = page(host, &q, 128, &[1, 2, 3, 4], 0);
        assert_eq!(circle.found, [(1, 1), (2, 2), (4, 4)]);

        // A bulk walk forces a physical rebuild inside a paid logical plan.
        for entity in host.sim.substrate.entities.values_mut() {
            entity.position.put_z(300);
        }
        assert_eq!(page(host, &q, 128, &[1, 2, 3, 4], 0), circle);

        // A fresh callback pays again even on the same warm store.
        host.spatial = Spatial::new(true);
        page(host, &q, 128, &[1, 2, 3, 4], 128);
        host.spatial.invalidate();
        host.sim
            .substrate
            .entities
            .get_mut(1)
            .unwrap()
            .position
            .put_world_xy([8192, 8192]);
        page(host, &q, 128, &[2, 3, 4], 128);
        host.spatial.invalidate();
        host.sim.substrate.entities.insert(unit(129, 7, 7));
        page(host, &q, 128, &[2, 3, 4, 129], 129);
        host.spatial.invalidate();
        host.sim.substrate.entities.remove(3);
        page(host, &q, 128, &[2, 4, 129], 128);
        page(host, &q, 128, &[2, 4, 129], 0);
        host.spatial.invalidate();
        q.max_scan = 1;
        let fallback = host.reader().find(&q, 128).unwrap();
        assert_eq!(host.find(&q, 128).unwrap(), fallback);
        assert_eq!(fallback.0.resume, Some(2));
        assert_eq!(fallback.0.skipped, 0);
    });
}

#[test]
fn four_pages_and_tail_probe_keep_dense_and_truncated_results_distinct() {
    with_host(|host| {
        for id in 1..=513 {
            host.sim.substrate.entities.insert(unit(id, 7, 7));
        }
        for count in [513, 512, 511] {
            host.spatial = Spatial::new(true);
            let mut q = query();
            let mut found = Vec::new();
            for page_number in 0..4 {
                let (page, rc) = host.find(&q, 128).unwrap();
                assert_eq!(rc, Status::Ok);
                assert_eq!(page.skipped, if page_number == 0 { count } else { 0 });
                assert_eq!(page.resume, None);
                assert_eq!(page.scanned as usize, page.found.len());
                q.after = page.found.last().unwrap().0 + 1;
                found.extend(page.found);
            }
            assert_eq!(
                found,
                (1..=count.min(512) as i64)
                    .map(|id| (id, id))
                    .collect::<Vec<_>>()
            );
            if count == 513 {
                q.max_scan = 0;
                let truncated = host.find(&q, 1).unwrap().0;
                assert!(truncated.found.is_empty());
                assert_eq!(truncated.resume, Some(513));
                q.max_scan = MAX_SCAN;
            }
            let tail = host.find(&q, 1).unwrap().0;
            assert_eq!(tail.resume, None);
            assert_eq!(
                tail.found,
                if count == 513 {
                    vec![(513, 513)]
                } else {
                    vec![]
                }
            );
            host.sim.substrate.entities.remove(count);
        }
    });
}
