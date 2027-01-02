//! Exercise the actual gameplay module host, including its page budget.
//! The full-row oracle below never reads an owner index.

use super::*;
use crate::sim::arena_fixture::{clear_ground_ini, rival_arena};
use crate::sim::mission::MissionType;
use crate::sim::world::intern_rule_type_ids;
use vera20k_wasm_ext::{Clause, MAX_SCAN, Op, property_id};

fn arena(extra: &str) -> (Simulation, RuleSet) {
    let rules = RuleSet::from_ini(&clear_ground_ini(&format!(
        "[BuildingTypes]\n0=GAPOWR\n1=GAAIRC\n2=AMRADR\n\
         [GAPOWR]\nStrength=100\nFoundation=1x1\n\
         [GAAIRC]\nStrength=100\nFoundation=1x1\n\
         [AMRADR]\nStrength=100\nSight=4\nFoundation=1x1\n{extra}",
    )))
    .unwrap();
    let mut sim = rival_arena(&rules, 42);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    (sim, rules)
}

fn house(sim: &Simulation, name: &str) -> i64 {
    house_ref(
        sim.houses
            .index_of(sim.interner.get(name).unwrap())
            .unwrap(),
    )
}

fn clause(name: &str, op: Op, value: i64) -> Clause {
    Clause {
        subject: ClauseSubject::Property(property_id(name).unwrap()),
        op,
        value,
    }
}

fn query(rules: &RuleSet, owner: i64, name: &str) -> Query {
    Query {
        scope: SCOPE_OBJECTS,
        area: Area::Map,
        type_ref: type_ref(NAME_TECHNO_TYPE, rules.type_handle(name).unwrap().0),
        owner,
        viewpoint: 0,
        after: 0,
        clauses: Vec::new(),
        max_scan: MAX_SCAN,
    }
}

fn airport(rules: &RuleSet, owner: i64, name: &str) -> Query {
    let mut q = query(rules, owner, name);
    q.clauses = vec![
        clause("Health", Op::Gt, 0),
        clause("UnderConstruction", Op::Eq, 0),
        clause("Mission", Op::Ne, MissionType::Selling as i64),
    ];
    q
}

/// Reproduce either the original owner/category walk or the exact candidate
/// contract by reading the primary rows in order. The same host reader then
/// checks all filters, including the final broad type handle. Supplying an
/// explicit list requires clearing the owner (already filtered here).
fn full_scan(host: &Host<'_, '_>, q: &Query, cap: usize, exact: bool) -> FindPage {
    let reader = host.reader();
    let owner = reader.house(q.owner).unwrap().unwrap();
    let Some(Ref::Type { id, .. }) = decode_ref(q.type_ref).unwrap() else {
        panic!("expected a type");
    };
    let name = &techno_type(host.rules, id as i32).unwrap().id;
    let ids: Vec<_> = reader
        .entities
        .iter_sorted()
        .filter_map(|(id, entity)| {
            let category = entity.category();
            if (id as i64) < q.after
                || entity.owner() != owner
                || host
                    .rules
                    .type_handle_in_category(category.into(), name)
                    .is_none()
            {
                return None;
            }
            if exact
                && category == EntityCategory::Structure
                && !reader
                    .interner
                    .resolve(entity.type_ref())
                    .eq_ignore_ascii_case(name)
            {
                return None;
            }
            Some(id)
        })
        .collect();
    replay(host, q, cap, &ids)
}

fn replay(host: &Host<'_, '_>, q: &Query, cap: usize, ids: &[u64]) -> FindPage {
    let mut explicit = q.clone();
    explicit.owner = 0;
    let (page, status) = host
        .reader()
        .find_objects(&explicit, cap, Some(ids))
        .unwrap();
    assert_eq!(status, Status::Ok);
    page
}

fn checked(host: &mut Host<'_, '_>, q: &Query, cap: usize) -> FindPage {
    let (page, status) = host.find(q, cap).unwrap();
    assert_eq!(status, Status::Ok);
    assert_eq!(page, full_scan(host, q, cap, true), "{q:?} cap={cap}");
    page
}

fn large_base() -> (Simulation, RuleSet, i64) {
    let (mut sim, rules) = arena("");
    for i in 0..400 {
        sim.spawn_object("GAPOWR", "Americans", 4 + i % 20, 4 + i / 20, 0, &rules)
            .unwrap();
    }
    sim.spawn_object("GAAIRC", "Russians", 24, 24, 0, &rules)
        .unwrap();
    let hq = sim
        .spawn_object("AMRADR", "Americans", 25, 25, 0, &rules)
        .unwrap();
    (sim, rules, hq as i64)
}

#[test]
fn owned_buildings_reach_the_airfield_with_one_candidate_left() {
    let (mut sim, rules, hq) = large_base();
    let owner = house(&sim, "Americans");
    sim.with_module_host(&rules, ModuleSource::Mod, |host| {
        // A Treasury-style decision checks both alternatives. Only one HQ
        // belongs to this house, after four hundred unrelated buildings.
        for (name, expected) in [("GAAIRC", vec![]), ("amRadr", vec![(hq, hq)])] {
            let mut q = airport(&rules, owner, name);
            let broad = full_scan(host, &q, 1, false);
            assert_eq!(broad.scanned, 401);
            assert_eq!(broad.found, expected);
            q.max_scan = 1;
            let exhausted = full_scan(host, &q, 1, false);
            assert!(exhausted.found.is_empty() && exhausted.resume.is_some());
            // Measure actual entity resolutions, including property reads.
            // A broad walk that merely reported lower fees would fail here.
            let before = host.sim.entities().lookups().0;
            let (page, status) = host.find(&q, 1).unwrap();
            let reads = host.sim.entities().lookups().0 - before;
            assert_eq!(status, Status::Ok);
            assert!(reads <= expected.len() as u64 * (1 + q.clauses.len() as u64));
            assert_eq!(page, full_scan(host, &q, 1, true));
            assert_eq!(page.found, expected);
            assert_eq!(page.scanned, expected.len() as u64);
            assert_eq!((page.skipped, page.resume), (0, None));

            q.after = hq;
            assert_eq!(checked(host, &q, 1).found, expected);
            q.after += 1;
            assert_eq!(checked(host, &q, 1), FindPage::default());
        }
    });
}

#[test]
fn owned_buildings_charge_rejected_matches_and_resume_in_stable_order() {
    let (mut sim, rules) = arena("");
    let owner = house(&sim, "Americans");
    let enemy = house(&sim, "Russians");
    let mut spawn = |name: &str, player: &str, x| {
        sim.spawn_object(name, player, x, 8, 0, &rules).unwrap() as i64
    };
    let first = spawn("AMRADR", "Americans", 5);
    let other = spawn("GAPOWR", "Americans", 8);
    let hostile = spawn("AMRADR", "Russians", 11);
    let second = spawn("AMRADR", "Americans", 14);
    let third = spawn("AMRADR", "Americans", 17);
    sim.with_module_host(&rules, ModuleSource::Mod, |host| {
        let mut q = query(&rules, owner, "AMRADR");
        q.area = Area::Rect {
            cell: cell_ref(14, 8),
            width: 1,
            height: 1,
        };
        q.max_scan = 1;
        let miss = checked(host, &q, 4);
        assert_eq!(
            (miss.found, miss.scanned, miss.resume),
            (vec![], 1, Some(second))
        );
        q.after = miss.resume.unwrap();
        let hit = checked(host, &q, 4);
        assert_eq!(hit.found, [(second, second)]);
        assert_eq!(hit.resume, Some(third));
        q.after = hit.resume.unwrap();
        assert_eq!(checked(host, &q, 4).resume, None);

        // A viewpoint resolves Relation. It is not the owner selector.
        q.area = Area::Map;
        q.after = 0;
        q.clauses = vec![clause("Relation", Op::Eq, 2)];
        q.viewpoint = owner;
        let rejected = checked(host, &q, 4);
        assert_eq!(
            (rejected.found, rejected.scanned, rejected.resume),
            (vec![], 1, Some(second))
        );
        q.max_scan = MAX_SCAN;
        for viewer in [enemy, hostile] {
            q.viewpoint = viewer;
            let page = checked(host, &q, 4);
            assert_eq!(
                page.found,
                [(first, first), (second, second), (third, third)]
            );
            assert_eq!(page.found, full_scan(host, &q, 4, false).found);
        }
        // A computer's object viewpoint uses this object's own sight.
        // All three are charged, but only the middle one is in range.
        q.viewpoint = hostile;
        q.clauses.push(clause("Visible", Op::Eq, 1));
        let seen = checked(host, &q, 4);
        assert_eq!(seen.found, [(second, second)]);
        assert_eq!(seen.scanned, 3);
        assert_eq!(seen.found, full_scan(host, &q, 4, false).found);
        q.area = Area::Circle {
            cell: cell_ref(14, 8),
            radius: 280,
        };
        for after in [0, first, other, hostile, second, third, third + 1] {
            q.after = after;
            for limit in [0, 1, 2, MAX_SCAN] {
                q.max_scan = limit;
                for cap in [0, 1, 4] {
                    checked(host, &q, cap);
                }
            }
        }
    });
    let new_owner = sim.interner.get("Americans").unwrap();
    sim.change_owner_with_rules(
        hostile as u64,
        new_owner,
        &rules,
        None,
        &mut FrameEffects::default(),
    );
    sim.with_module_host(&rules, ModuleSource::Mod, |host| {
        let q = query(&rules, owner, "AMRADR");
        let page = checked(host, &q, 8);
        assert_eq!(
            page.found,
            [
                (first, first),
                (hostile, hostile),
                (second, second),
                (third, third)
            ]
        );
        assert_eq!(page.found, full_scan(host, &q, 8, false).found);
        let previous = query(&rules, enemy, "AMRADR");
        assert_eq!(checked(host, &previous, 8), FindPage::default());
    });
}

#[test]
fn owned_buildings_keep_other_classes_with_the_same_folded_name() {
    use EntityCategory::{Structure, Unit};

    let (mut sim, rules) = arena("[VehicleTypes]\n0=Gapowr\n1=MTNK\n[MTNK]\nStrength=100\n");
    let owner = house(&sim, "Americans");
    for (id, class, name) in [
        (8, Structure, "GAPOWR"),
        (4, Structure, "AMRADR"),
        (7, Unit, "MTNK"),
        (1, Structure, "gApowr"),
        (5, Unit, "Gapowr"),
    ] {
        let mut entity = GameEntity::test_default_of_category(id, name, "Americans", 4, 4, class);
        entity.set_type_ref_for_test(sim.interner.get(name).unwrap());
        entity.set_owner_for_test(sim.interner.get("Americans").unwrap());
        sim.substrate.entities.insert(entity);
    }
    let broad = rules.type_handle("GAPOWR").unwrap();
    let secondary = [Structure, Unit]
        .into_iter()
        .map(|class| {
            rules
                .type_handle_in_category(class.into(), "Gapowr")
                .unwrap()
        })
        .find(|handle| *handle != broad)
        .unwrap();
    sim.with_module_host(&rules, ModuleSource::Mod, |host| {
        let mut q = query(&rules, owner, "GaPoWr");
        let page = checked(host, &q, 10);
        assert_eq!(page.found, [(1, 1), (5, 5), (8, 8)]);
        assert_eq!(page.found, full_scan(host, &q, 10, false).found);
        // Both units still count. Only the unrelated building is excluded.
        assert_eq!(page.scanned, 4);
        q.type_ref = type_ref(NAME_TECHNO_TYPE, secondary.0);
        let other = checked(host, &q, 10);
        assert!(other.found.is_empty());
        assert_eq!(other.found, full_scan(host, &q, 10, false).found);
        q.type_ref = 0;
        let all = host.find(&q, 10).unwrap().0;
        assert_eq!(all.found, [(1, 1), (4, 4), (5, 5), (7, 7), (8, 8)]);
    });
}

/// Simulate a noncanonical StringInterner in memory. Only its names are
/// reconstructed here. Existing IDs and their meanings do not change.
fn add_duplicate(
    sim: &mut Simulation,
    rules: &RuleSet,
    name: &str,
) -> crate::sim::intern::InternedId {
    use crate::sim::intern::InternedId;
    assert!(sim.interner.names_are_unique());
    let first = sim.interner.get(name).unwrap();
    let mut names: Vec<String> =
        serde_json::from_value(serde_json::to_value(&sim.interner).unwrap()).unwrap();
    let duplicate = InternedId::from_index(names.len() as u32);
    names.push(name.to_owned());
    sim.interner = serde_json::from_value(serde_json::to_value(names).unwrap()).unwrap();
    sim.resolve_type_handles(rules);
    assert!(!sim.interner.names_are_unique());
    assert_eq!(sim.interner.get(name), Some(first));
    duplicate
}

#[test]
fn owned_buildings_fall_back_for_duplicate_interned_slots() {
    let (mut sim, rules) = arena("");
    let owner = house(&sim, "Americans");
    let duplicate = add_duplicate(&mut sim, &rules, "amradr");
    let mut entity = GameEntity::test_default_of_category(
        3,
        "AMRADR",
        "Americans",
        8,
        8,
        EntityCategory::Structure,
    );
    entity.set_owner_for_test(sim.interner.get("Americans").unwrap());
    entity.set_type_ref_for_test(duplicate);
    sim.substrate.entities.insert(entity);
    sim.with_module_host(&rules, ModuleSource::Mod, |host| {
        let q = query(&rules, owner, "AMRADR");
        let page = host.find(&q, 5).unwrap().0;
        assert_eq!(page, full_scan(host, &q, 5, false));
        assert_eq!(page.found, [(3, 3)]);
    });
}

#[test]
fn owned_buildings_are_not_a_client_visibility_or_pagination_shortcut() {
    use crate::sim::runtime::{SimResources, SimRuntime};
    use client_reads::{ClientView, LocalFacts, Viewer};

    let (mut sim, rules) = arena("");
    let player = house(&sim, "Americans");
    let enemy = house(&sim, "Russians");
    let mut spawn =
        |name: &str, owner: &str, x| sim.spawn_object(name, owner, x, 8, 0, &rules).unwrap() as i64;
    let other = spawn("GAPOWR", "Russians", 6);
    let hidden = spawn("AMRADR", "Russians", 26);
    let visible = spawn("AMRADR", "Russians", 12);
    let own = spawn("AMRADR", "Americans", 18);
    let american = sim.interner.get("Americans").unwrap();
    *sim.fog_mut_for_test() = FogState::new(32, 32);
    sim.fog_mut_for_test().reveal_cells_for_owner(
        american,
        (0..32_u16).flat_map(|y| (0..16).map(move |x| (x, y))),
    );
    let mut q = query(&rules, enemy, "AMRADR");
    q.viewpoint = enemy;
    let runtime = SimRuntime {
        simulation: sim,
        resources: std::sync::Arc::new(SimResources::new(rules)),
    };
    let view = ClientView::new(
        &runtime,
        Viewer {
            house: player,
            spectator: false,
            sees_whole_map: false,
        },
        LocalFacts::default(),
        vera20k_wasm_ext::Source::Mod,
    );
    let (page, status) = client_reads::find(&view, &q, 8).unwrap();
    assert_eq!(status, Status::Ok);
    assert_eq!(page.found, [(visible, visible)]);
    // Only the three visible rows consume client work. The hidden airport
    // is neither a candidate nor a billed skip, even for a direct filter.
    assert_eq!((page.scanned, page.skipped), (3, 0));
    for after in [0, other, hidden, visible, own, own + 1] {
        q.after = after;
        for limit in [0, 1, 2, MAX_SCAN] {
            q.max_scan = limit;
            let explicit = Query {
                owner: 0,
                type_ref: 0,
                viewpoint: player,
                clauses: vec![
                    clause("Owner", Op::Eq, q.owner),
                    clause("Type", Op::Eq, q.type_ref),
                ],
                ..q.clone()
            };
            assert_eq!(
                client_reads::find(&view, &q, 8).unwrap(),
                client_reads::find(&view, &explicit, 8).unwrap()
            );
        }
    }
}

/// Two identical gameplay callbacks over the same rows. The second pass
/// selects the category fallback through a duplicate spelling, so it pays
/// the real merge, entity lookup and clause costs as well. Time excludes
/// fixture construction, reconstruction and warm-up.
#[test]
#[ignore = "measurement: run optimized and with --nocapture"]
fn measure_owned_building_find_work() {
    use std::hint::black_box;
    use std::time::Instant;

    let (mut sim, rules, hq) = large_base();
    let owner = house(&sim, "Americans");
    let checks = ["GAAIRC", "AMRADR"].map(|name| airport(&rules, owner, name));
    for (mode, expected) in [("exact", 1), ("category", 802)] {
        if mode == "category" {
            add_duplicate(&mut sim, &rules, "GAPOWR");
        }
        sim.with_module_host(&rules, ModuleSource::Mod, |host| {
            let run = |host: &mut Host<'_, '_>| {
                let missing = host.find(&checks[0], 1).unwrap();
                let present = host.find(&checks[1], 1).unwrap();
                (missing, present)
            };
            let before = host.sim.entities().lookups();
            let ((missing, a), (present, b)) = run(host);
            let after = host.sim.entities().lookups();
            let examined = missing.scanned + present.scanned;
            assert_eq!((a, b), (Status::Ok, Status::Ok));
            assert!(missing.found.is_empty());
            assert_eq!(present.found, [(hq, hq)]);
            assert_eq!(examined, expected);
            let scan_ops = examined * checks[0].scan_cost();
            const BATCH: u128 = 32;
            let mut samples = [0_u128; 31];
            for sample in &mut samples {
                let start = Instant::now();
                for _ in 0..BATCH {
                    black_box(run(host));
                }
                *sample = start.elapsed().as_nanos() / BATCH;
            }
            samples.sort_unstable();
            eprintln!(
                "BUILDING_QUERY mode={mode} rows=402 scanned={examined} scan_ops={scan_ops} \
                 id_lookups={} id_index={} median_ns={} p95_ns={}",
                after.0 - before.0,
                after.1 - before.1,
                samples[15],
                samples[29]
            );
        });
    }
}
