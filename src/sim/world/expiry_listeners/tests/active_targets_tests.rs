//! Independent full-roster oracle, plus live cursor and identity cases.

use super::*;
use crate::map::resolved_terrain::{ResolvedTerrainGrid, test_flat_cell, test_grid};

fn slow(
    stores: &Stores,
    target: TargetKind,
    terrain: Option<&ResolvedTerrainGrid>,
    below: Option<u64>,
) -> Vec<u64> {
    let mut all: Vec<_> = stores
        .entities
        .iter_sorted()
        .filter_map(|(id, entity)| {
            let held = entity.attack_target.target()?;
            let same = match (held, target, terrain) {
                (TargetKind::Cell(..), TargetKind::Cell(..), Some(grid)) => {
                    held.cell_identity(grid) == target.cell_identity(grid)
                }
                _ => held == target,
            };
            (same && below.is_none_or(|bound| id < bound)).then_some(id)
        })
        .collect();
    all.reverse();
    all
}

fn cursor(
    index: &mut ExpiryListeners,
    stores: &mut Stores,
    target: TargetKind,
    terrain: Option<&ResolvedTerrainGrid>,
    mut below: Option<u64>,
) -> Vec<u64> {
    let expected = slow(stores, target, terrain, below);
    let mut actual = Vec::new();
    while let Some(id) = index.next_targeter(
        &mut stores.entities,
        &stores.spawn_managers,
        target,
        terrain,
        below,
    ) {
        assert!(below.is_none_or(|last| id < last));
        actual.push(id);
        below = Some(id);
    }
    assert_eq!(actual, expected);
    actual
}

#[test]
fn stop_fire_follows_nested_transfers_cloak_keeps_its_snapshot() {
    let mut stores = Stores::default();
    let mut index = ExpiryListeners::default();
    let aim = TargetKind::Entity(7);
    for (id, target) in [(20, 7), (30, 7), (50, 8), (90, 7), (110, 8)] {
        stores.entities.insert(attacker(id, target));
    }
    stores
        .entities
        .get_mut(50)
        .unwrap()
        .set_archive_target(Some(aim));
    let frozen = index.targeters(&mut stores.entities, &stores.spawn_managers, 7);
    assert_eq!(frozen, [20, 30, 90]);
    assert_eq!(reach(&mut index, &mut stores, 7), [20, 30, 50, 90]);
    let first = index.next_targeter(
        &mut stores.entities,
        &stores.spawn_managers,
        aim,
        None,
        None,
    );
    assert_eq!(first, Some(90));
    // A callback exchanges current and archived pointers. Its set of
    // held names is identical. A nested expiry consumes the dirty records.
    retarget(&mut stores.entities, 50, 7);
    stores
        .entities
        .get_mut(50)
        .unwrap()
        .set_archive_target(Some(TargetKind::Entity(8)));
    retarget(&mut stores.entities, 110, 7);
    retarget(&mut stores.entities, 90, 8);
    assert!(stores.entities.remove(30).is_some());
    assert_eq!(reach(&mut index, &mut stores, 7), [20, 50, 110]);
    assert_eq!(cursor(&mut index, &mut stores, aim, None, first), [50, 20]);
    assert_eq!(frozen, [20, 30, 90]);
    let cloned = stores.entities.clone();
    stores.entities = EntityStore::new();
    assert!(cursor(&mut index, &mut stores, aim, None, None).is_empty());
    stores.entities = cloned;
    assert_eq!(
        cursor(&mut index, &mut stores, aim, None, None),
        [110, 50, 20]
    );
}

#[test]
fn cell_keys_follow_packed_stride_aliases_and_current_dummy_allocation() {
    let mut stores = Stores::default();
    let mut index = ExpiryListeners::default();
    for (id, x, y) in [
        (10, 0, 1),
        (20, 512, 0),
        (30, 1024, 0),
        (40, u16::MAX, 0),
        (50, 400, 1),
        (60, 0, 2),
    ] {
        stores.entities.insert(attacker(id, 7));
        stores
            .entities
            .get_mut(id)
            .unwrap()
            .store_attack_target(Some(TargetKind::Cell(x, y)));
    }
    stores.entities.insert(attacker(70, 7));
    let target = TargetKind::Cell(0, 1);
    let off_map = TargetKind::Cell(u16::MAX, 0);
    let small = test_grid(4, 3, test_flat_cell);
    let extended = test_grid(513, 3, test_flat_cell);
    let wider = test_grid(410, 3, test_flat_cell);
    assert_eq!(cursor(&mut index, &mut stores, target, None, None), [10]);
    assert_eq!(
        cursor(&mut index, &mut stores, target, Some(&small), None),
        [20, 10]
    );
    assert_eq!(
        cursor(&mut index, &mut stores, off_map, Some(&small), None),
        [50, 40]
    );
    // Same row stride, different allocation. Do not cache Dummy by raw word.
    assert_eq!(
        cursor(&mut index, &mut stores, off_map, Some(&wider), None),
        [40]
    );
    assert_eq!(
        cursor(&mut index, &mut stores, target, Some(&extended), None),
        [30, 10]
    );
    assert_eq!(cursor(&mut index, &mut stores, target, None, None), [10]);
    assert_eq!(
        cursor(&mut index, &mut stores, TargetKind::Entity(7), None, None),
        [70]
    );
}

#[test]
fn hut_cursor_covers_navigation_and_archive_without_visiting_other_categories() {
    use crate::map::entities::EntityCategory;
    let mut stores = Stores::default();
    let mut index = ExpiryListeners::default();
    for id in [20, 30, 50, 90, 110] {
        let category = if id == 110 {
            EntityCategory::Unit
        } else {
            EntityCategory::Infantry
        };
        let mut actor =
            GameEntity::test_default_of_category(id, "TEST", "Americans", 10, 10, category);
        actor.store_attack_target(Some(TargetKind::Entity(8)));
        stores.entities.insert(actor);
    }
    retarget(&mut stores.entities, 110, 7);
    retarget(&mut stores.entities, 30, 7);
    let actor = stores.entities.get_mut(90).unwrap();
    let note = actor.note_names();
    actor
        .navigation
        .set_nav_com_aux(Some(NavTargetRef::Object { id: 7 }), note);
    actor.set_archive_target(Some(TargetKind::Entity(7)));
    let mut hut = HutListeners::new(7);
    assert_eq!(
        hut.next(&mut index, &mut stores.entities, &stores.spawn_managers),
        Some(90)
    );
    stores
        .entities
        .get_mut(50)
        .unwrap()
        .set_archive_target(Some(TargetKind::Entity(7)));
    retarget(&mut stores.entities, 30, 8);
    assert_eq!(reach(&mut index, &mut stores, 7), [50, 90, 110]);
    assert_eq!(
        hut.next(&mut index, &mut stores.entities, &stores.spawn_managers),
        Some(50)
    );
    assert_eq!(
        hut.next(&mut index, &mut stores.entities, &stores.spawn_managers),
        None
    );
    assert_eq!(hut.rebuilds, 2);
}

#[test]
fn teleport_only_changes_live_locks_in_reverse_construction_order() {
    let mut stores = Stores::default();
    let mut index = ExpiryListeners::default();
    bullet(&mut stores, 30, 7, ProjectileTarget::None);
    bullet(&mut stores, 31, 7, ProjectileTarget::Entity(7));
    bullet(&mut stores, 32, 8, ProjectileTarget::Terrain(7));
    bullet(&mut stores, 33, 8, ProjectileTarget::Entity(9));
    stores.projectiles.await_anim(31, Some(7));
    stores.projectiles.await_anim(33, Some(7));
    let matching = index.projectiles_targeting(&mut stores.projectiles, 7);
    assert_eq!(matching, [32, 31]);
    let replacement = ProjectileTarget::Cell { rx: 3, ry: 5 };
    stores.projectiles.lose_targets(7, replacement, &matching);
    assert!(
        index
            .projectiles_targeting(&mut stores.projectiles, 7)
            .is_empty()
    );
    assert_eq!(reach(&mut index, &mut stores, 7), [30, 31, 33]);
    assert_eq!(
        stores.projectiles.get(30).unwrap().target(),
        ProjectileTarget::None
    );
    let aliased = stores.projectiles.get(31).unwrap();
    assert_eq!(aliased.target(), replacement);
    assert_eq!(aliased.source_id(), 7);
    assert_eq!(aliased.awaited_anim(), Some(7));
    assert_eq!(stores.projectiles.get(32).unwrap().target(), replacement);
    assert_eq!(
        stores.projectiles.get(33).unwrap().target(),
        ProjectileTarget::Entity(9)
    );
}

#[test]
fn pooled_refresh_keeps_cell_only_and_archived_holders_in_their_own_views() {
    let mut stores = Stores::default();
    let mut index = ExpiryListeners::default();
    let grid = test_grid(5, 4, test_flat_cell);
    for id in 1..=512 {
        stores.entities.insert(attacker(id, 800));
    }
    // Exercise both the cold pooled rebuild and a batch of swaps whose
    // broad held-name sets do not change. All expected values come from
    // independent reads of current fields, never from either index.
    for round in 0..4 {
        for id in 1..=512 {
            let actor = stores.entities.get_mut(id).unwrap();
            let (now, archived) = match (id + round) % 4 {
                0 => (Some(TargetKind::Entity(800)), Some(TargetKind::Entity(801))),
                1 => (Some(TargetKind::Entity(801)), Some(TargetKind::Entity(800))),
                2 => (Some(TargetKind::Cell(512, 0)), None),
                _ => (None, None),
            };
            actor.store_attack_target(now);
            actor.set_archive_target(archived);
        }
        assert_eq!(reach(&mut index, &mut stores, 800).len(), 256);
        for aim in [
            TargetKind::Entity(800),
            TargetKind::Entity(801),
            TargetKind::Cell(0, 1),
        ] {
            assert_eq!(
                cursor(&mut index, &mut stores, aim, Some(&grid), None).len(),
                128
            );
        }
    }
    let cell = TargetKind::Cell(0, 1);
    stores.entities = EntityStore::new();
    assert!(cursor(&mut index, &mut stores, cell, Some(&grid), None).is_empty());
}

/// A held Cell may have no entry in the general expiry table. Exercise
/// removals, slot reuse and cold refreshes in both directions, with several
/// writes before a single reader observes them.
#[test]
fn churn_keeps_the_live_reverse_view_in_step_with_both_full_roster_oracles() {
    let mut stores = Stores::default();
    let mut index = ExpiryListeners::default();
    let terrain = test_grid(19, 11, test_flat_cell);
    let aims = [
        TargetKind::Entity(901),
        TargetKind::Entity(902),
        TargetKind::Entity(903),
        TargetKind::Cell(0, 1),
        TargetKind::Cell(512, 0),
        TargetKind::Cell(18, 8),
        TargetKind::Cell(0, 350),
        TargetKind::Cell(u16::MAX, 0),
    ];
    let mut word = 0x7ad0_3210_u32;
    let mut next = || {
        word = word.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        word >> 8
    };
    for round in 0..96 {
        for _ in 0..if round % 9 == 0 { 540 } else { 19 } {
            let id = 1 + u64::from(next() % 320);
            let action = next() % 12;
            if action == 0 {
                stores.entities.remove(id);
                continue;
            }
            if action == 1 || !stores.entities.contains(id) {
                stores
                    .entities
                    .insert(GameEntity::test_default(id, "MTNK", "Americans", 10, 10));
            }
            let actor = stores.entities.get_mut(id).unwrap();
            if action == 2 {
                actor.store_attack_target(None);
            } else {
                actor.store_attack_target(Some(aims[(next() as usize) % aims.len()]));
            }
            if action == 3 || action == 4 {
                actor.set_archive_target(Some(aims[(next() as usize) % 3]));
            }
            if action == 5 {
                actor.set_archive_target(None);
            }
        }
        if round % 13 == 0 {
            stores.entities = stores.entities.clone();
        }
        for target in aims {
            let grid = (round % 3 != 0).then_some(&terrain);
            let mut expected = cursor(&mut index, &mut stores, target, grid, None);
            if let TargetKind::Entity(id) = target {
                expected.reverse();
                let actual = index.targeters(&mut stores.entities, &stores.spawn_managers, id);
                assert_eq!(expected, actual, "cloak snapshot after {round}");
                let _ = reach(&mut index, &mut stores, id);
            }
        }
    }
    for id in stores.entities.keys_sorted() {
        stores.entities.remove(id);
    }
    for target in aims {
        assert!(cursor(&mut index, &mut stores, target, Some(&terrain), None).is_empty());
    }
    assert!(index.entities.holds.is_empty());
    assert!(index.entities.every.is_empty());
    assert!(index.entities.named_by.is_empty());
    assert!(index.targets.is_empty());
}

#[test]
fn hut_callbacks_only_rebuild_when_their_own_membership_grows() {
    use crate::map::entities::EntityCategory;
    let mut stores = Stores::default();
    let mut index = ExpiryListeners::default();
    for id in 10..=266 {
        let mut actor = GameEntity::test_default_of_category(
            id,
            "TEST",
            "Americans",
            10,
            10,
            EntityCategory::Infantry,
        );
        actor.store_attack_target(Some(TargetKind::Entity(if id == 10 { 8 } else { 7 })));
        stores.entities.insert(actor);
    }
    let mut hut = HutListeners::new(7);
    for expected in (11..=266).rev() {
        assert_eq!(
            hut.next(&mut index, &mut stores.entities, &stores.spawn_managers),
            Some(expected)
        );
        // Simulate a callback which releases this edge and creates an
        // unrelated new target. No newly eligible listener for hut 7.
        retarget(&mut stores.entities, expected, expected + 1000);
    }
    assert_eq!(
        hut.next(&mut index, &mut stores.entities, &stores.spawn_managers),
        None
    );
    // Once for the initial list, at most once when its last entry vanishes.
    assert!(hut.rebuilds <= 2);
    let unrelated = hut.rebuilds;
    retarget(&mut stores.entities, 10, 7);
    assert_eq!(
        hut.next(&mut index, &mut stores.entities, &stores.spawn_managers),
        Some(10)
    );
    assert_eq!(hut.rebuilds, unrelated + 1);
    eprintln!("HUT_SWEEP callbacks=256 rebuilds={unrelated} related_rebuilds=1");
}
