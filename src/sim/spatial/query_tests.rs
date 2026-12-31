use super::*;
use crate::sim::entity_store::EntityStore;

fn point(region: Region, value: &GameEntity) -> Point {
    match region {
        Region::Cells(_) => [
            i32::from(value.position.rx()),
            i32::from(value.position.ry()),
        ],
        Region::World(_) => position_world_xy(&value.position),
    }
}

fn compare(store: &mut EntityStore, query: Region) {
    let shape = match query {
        Region::Cells(shape) | Region::World(shape) => shape,
    };
    let mut expected = Vec::new();
    for (id, value) in store.iter_sorted() {
        if id % 7 == 0 {
            continue;
        }
        if let Some(distance) = query.point_hit(value) {
            expected.push(((id % 3) as i32, distance, id));
        }
    }
    expected.sort_unstable();
    let broad = query.buckets(256);
    let ids = broad
        .map(|area| store.stored_pose_candidates(area, 0))
        .unwrap_or_else(|| store.keys_sorted());
    let select = |reverse: bool| {
        let mut work = ids.clone();
        if reverse {
            work.reverse();
        }
        let candidates = work.iter().map(|&id| {
            let entity = store.get(id).unwrap();
            (id, point(query, entity), id)
        });
        let results = ranked(shape, candidates, |&id| {
            (id % 7 != 0).then_some((id % 3) as i32)
        });
        let mut results: Vec<_> = results
            .map(|(key, _)| (key.priority, key.distance, key.id))
            .collect();
        let nearest = results.iter().min().copied();
        assert_eq!(nearest, expected.first().copied());
        results.sort_unstable();
        assert_eq!(results, expected, "{query:?}");
    };
    select(false);
    select(true);
}

#[test]
fn bounded_queries_follow_committed_movement_and_use_stable_business_order() {
    let mut store = EntityStore::new();
    for i in (0..1024u64).rev() {
        let x = (i % 32) as u16;
        let y = (i / 32) as u16;
        store.insert(GameEntity::test_default(i + 1, "MTNK", "Americans", x, y));
    }
    for pass in 0..20i32 {
        // Keep cell and world pose distinct, including negative XY offsets.
        for n in 0..41 {
            let id = (n * 193 + pass * 151) % 1024 + 1;
            if pass % 5 == 0 {
                store.remove(id as u64);
                store.insert(GameEntity::test_default(
                    id as u64,
                    "MTNK",
                    "Americans",
                    pass as u16,
                    1,
                ));
            }
            let p = &mut store.get_mut(id as u64).unwrap().position;
            p.put_world_xy([pass * 928 - 4096, n * 223 - 1024]);
        }
        let center = [pass - 7, 15];
        let end = [24, 13 - pass];
        for shape in [
            Shape::Circle { center, radius: 11 },
            Shape::Circle {
                center,
                radius: i32::MAX,
            },
            Shape::Rect {
                corner: center,
                size: [7, 16],
            },
            Shape::Segment {
                from: center,
                to: end,
                half_width: 3,
            },
            Shape::Cone {
                from: center,
                through: end,
                radius: 13,
                angle: 60,
            },
        ] {
            compare(&mut store, Region::Cells(shape));
        }
        let from = [pass * 512 - 2048, 1024];
        let to = [4096, 4096 - pass * 161];
        for shape in [
            Shape::Circle {
                center: from,
                radius: 600,
            },
            Shape::Segment {
                from,
                to,
                half_width: 257,
            },
            Shape::Rect {
                corner: from,
                size: [2048, 512],
            },
            Shape::Cone {
                from,
                through: to,
                radius: 2048,
                angle: 180,
            },
        ] {
            compare(&mut store, Region::World(shape));
        }
    }
}

#[test]
fn nearest_uses_priority_then_distance_then_stable_id_and_never_opens_the_roster() {
    let area = Shape::Circle {
        center: [0, 0],
        radius: 6,
    };
    let offered = [
        (4, [0, 0], 2),
        (3, [-4, 0], 0),
        (2, [0, 4], 0),
        (8, [6, 0], 0),
        (1, [7, 0], -1),
    ];
    let mut seen = Vec::new();
    let mut found: Vec<_> = ranked(area, offered, |&priority| {
        seen.push(priority);
        Some(priority)
    })
    .map(|(k, _)| k)
    .collect();
    assert_eq!(seen, vec![2, 0, 0, 0]);
    found.sort_unstable();
    assert_eq!(found.iter().map(|k| k.id).collect::<Vec<_>>(), [2, 3, 8, 4]);
    assert!(ranked(area, offered, |_| None).next().is_none());
}
