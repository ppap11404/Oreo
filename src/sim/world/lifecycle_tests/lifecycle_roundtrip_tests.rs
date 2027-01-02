//! Cross the real placement, transfer, retirement and collection owners.
//! No serialized fixture from another build participates in these checks.

use super::*;
use crate::map::entities::parse_map_entities;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::entity_store::EntityStore;
use crate::sim::intern::InternedId;

fn world() -> (Simulation, RuleSet, InternedId, InternedId) {
    let (mut sim, rules, _) =
        crate::sim::world::entry_test_fixture::fixture_with_rules_and_fixed_art(
            "[Countries]\n0=Americans\n1=Russians\n\
         [VehicleTypes]\n0=TRUCK\n\
         [TRUCK]\nStrength=100\nSpeed=8\nSpeedType=Track\nMovementZone=Normal\n\
         Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\
         [BuildingTypes]\n1=DEPOT\n\
         [DEPOT]\nStrength=600\nCost=500\nThreatPosed=32\n",
            &IniFile::from_str("[DEPOT]\nFoundation=2x2\n"),
        );
    let first = sim.interner.intern("Americans");
    let second = sim.interner.intern("Russians");
    for (i, owner) in [first, second].into_iter().enumerate() {
        sim.houses
            .register(HouseState::new(owner, i as u8, Some(owner), i == 0, 0, 10));
    }
    sim.session.set_current_house_for_test(Some(first));
    (sim, rules, first, second)
}

fn collect(sim: &mut Simulation, rules: &RuleSet) {
    let started = sim.session.started();
    sim.process_pending_delete_with(rules, &mut FrameEffects::default(), 1, started);
}

fn reveal_at(sim: &mut Simulation, rules: &RuleSet, id: u64, x: u16) -> Option<u64> {
    sim.reveal_constructed_object_at_height(
        id,
        x,
        16,
        0,
        0,
        PlacementEvidence::EvaluateMark,
        rules,
        &mut FrameEffects::default(),
    )
}

fn change(sim: &mut Simulation, rules: &RuleSet, id: u64, owner: InternedId) {
    sim.change_owner_with_rules(
        id,
        owner,
        rules,
        Some(rules.overlay_registry()),
        &mut FrameEffects::default(),
    );
}

fn finalized(sim: &Simulation, id: u64) -> usize {
    sim.lifecycle_test_events.iter().filter(|event|
        matches!(event, LifecycleTestEvent::FinalizedCommon { stable_id } if *stable_id == id)
    ).count()
}

fn assert_no_membership(sim: &Simulation, id: u64, x: u16, y: u16) {
    assert!(!sim.substrate.occupancy.contains_entity(x, y, id));
    assert!(!sim.substrate.logic.contains(id));
    assert!(sim.substrate.display.layer_of(id).is_none());
}

fn verify_indexes(store: &EntityStore, owners: [InternedId; 2]) {
    let full: Vec<_> = store
        .iter_sorted()
        .map(|(id, e)| {
            assert_eq!(id, e.stable_id());
            (id, e.owner(), e.category())
        })
        .collect();
    let all: Vec<_> = (0..store.techno_registry_len())
        .map(|i| store.techno_registry_at(i).unwrap())
        .collect();
    let buildings: Vec<_> = (0..store.building_registry_len())
        .map(|i| store.building_registry_at(i).unwrap())
        .collect();
    assert_eq!(all, full.iter().map(|row| row.0).collect::<Vec<_>>());
    assert_eq!(
        buildings,
        full.iter()
            .filter_map(|&(id, _, category)| (category == EntityCategory::Structure).then_some(id))
            .collect::<Vec<_>>()
    );
    for owner in owners {
        for class in [EntityCategory::Unit, EntityCategory::Structure] {
            let ids: Vec<_> = full
                .iter()
                .filter_map(|&(id, house, category)| {
                    (owner == house && category == class).then_some(id)
                })
                .collect();
            assert_eq!(store.owned_ids(owner, class), ids.as_slice());
        }
    }
}

#[test]
fn a_retired_id_cannot_reenter_or_transfer_while_its_record_is_still_readable() {
    let (mut sim, rules, first, second) = world();
    let id = sim
        .spawn_object_limbo_at_height("TRUCK", "Americans", 14, 16, 0, 0, &rules)
        .unwrap();
    let slot = sim.substrate.entities.slot_of(id).unwrap();
    assert_no_membership(&sim, id, 14, 16);
    assert_eq!(reveal_at(&mut sim, &rules, id, 14), Some(id));
    assert!(sim.substrate.occupancy.contains_entity(14, 16, id));
    assert_eq!(
        sim.techno_limbo_with_rules(id, &rules),
        ConcealOutcome::Concealed
    );
    assert_no_membership(&sim, id, 14, 16);
    assert_eq!(sim.substrate.raw_cell_occupation.ground_bits(14, 16), 0);
    // A live limbo object can change hands and enter again under the same id.
    change(&mut sim, &rules, id, second);
    assert_eq!(sim.substrate.entities.owner_of(id), Some(second));
    assert_eq!(reveal_at(&mut sim, &rules, id, 16), Some(id));
    assert_eq!(sim.substrate.entities.slot_of(id), Some(slot));
    assert!(sim.substrate.occupancy.contains_entity(16, 16, id));
    verify_indexes(&sim.substrate.entities, [first, second]);

    sim.uninit_with_rules(id, &rules);
    let entity = sim.substrate.entities.get(id).unwrap();
    assert!(!entity.lifecycle.object_alive() && entity.death.is_dying());
    assert!(sim.object_is_pending_delete(id));
    assert_no_membership(&sim, id, 16, 16);
    let before = sim.state_hash();
    change(&mut sim, &rules, id, first);
    assert_eq!(sim.substrate.entities.owner_of(id), Some(second));
    assert_eq!(
        sim.try_reveal_entity_with_context(
            id,
            common_raw_request(18, 16, 0, 128, 128),
            UninitContext::new(&rules)
        ),
        RevealOutcome::Failed(RevealFailure::RejectedEarly),
    );
    assert_eq!(reveal_at(&mut sim, &rules, id, 18), None);
    let cell = crate::sim::components::DriveCoord {
        x: 18 * 256 + 128,
        y: 16 * 256 + 128,
        z: 0,
    };
    assert_eq!(
        sim.reveal_delivered_object_at_coord(
            id,
            cell,
            0,
            true,
            &rules,
            Some(rules.overlay_registry()),
            &mut FrameEffects::default(),
        ),
        None
    );
    assert_eq!(
        sim.place_foot_with_cleared_cell(
            id,
            cell,
            0,
            &rules,
            Some(rules.overlay_registry()),
            &mut FrameEffects::default(),
        ),
        None
    );
    assert_no_membership(&sim, id, 18, 16);
    assert_eq!(sim.substrate.raw_cell_occupation.ground_bits(18, 16), 0);
    assert_eq!(
        sim.state_hash(),
        before,
        "a stale command changed authoritative state"
    );
    collect(&mut sim, &rules);
    assert_eq!(finalized(&sim, id), 1);
    assert_eq!(sim.substrate.entities.resolve_slot(Some(slot), id), None);
    assert!(!sim.object_is_pending_delete(id));
    verify_indexes(&sim.substrate.entities, [first, second]);
}

#[test]
fn rejected_follower_chains_leave_even_the_prefix_untouched() {
    let (mut sim, rules, first, second) = world();
    let units: Vec<_> = (13..=15)
        .map(|x| {
            sim.spawn_object_limbo_at_height("TRUCK", "Americans", x, 16, 0, 0, &rules)
                .unwrap()
        })
        .collect();
    let [a, b, c] = [units[0], units[1], units[2]];
    let other = sim
        .spawn_object_limbo_at_height("DEPOT", "Americans", 18, 16, 0, 0, &rules)
        .unwrap();
    for bad in [b, other + 10, other] {
        for (id, next) in [(a, b), (b, c), (c, bad)] {
            let actor = sim.substrate.entities.get_mut(id).unwrap();
            actor.set_unit_follower(Some(next));
            actor.set_is_unit_follower(id != a);
        }
        let before = sim.state_hash();
        change(&mut sim, &rules, a, second);
        for (id, next) in [(a, b), (b, c), (c, bad)] {
            let actor = sim.substrate.entities.get(id).unwrap();
            assert_eq!(actor.owner(), first);
            assert_eq!(actor.unit_follower(), Some(next));
            assert_eq!(actor.is_unit_follower(), id != a);
        }
        assert_eq!(sim.state_hash(), before);
    }
    sim.substrate
        .entities
        .get_mut(c)
        .unwrap()
        .set_unit_follower(None);
    change(&mut sim, &rules, a, second);
    assert_eq!(
        sim.substrate
            .entities
            .owned_ids(second, EntityCategory::Unit),
        units.as_slice()
    );
    assert_eq!(sim.substrate.entities.owner_of(other), Some(first));
    assert!(sim.substrate.entities.get(b).unwrap().is_unit_follower());
    assert!(sim.substrate.entities.get(c).unwrap().is_unit_follower());
    verify_indexes(&sim.substrate.entities, [first, second]);
}

#[test]
fn restored_slot_collisions_recheck_identity_before_reads_writes_and_focus() {
    let mut sim = Simulation::new();
    for id in 1..=3 {
        insert_entity(&mut sim, id, EntityCategory::Unit);
    }
    let first = sim.interner.get("Americans").unwrap();
    let second = sim.interner.intern("Russians");
    let source = &mut sim.substrate.entities;
    source.change_owner(3, second);
    let old1 = source.slot_of(1).unwrap();
    let old2 = source.slot_of(2).unwrap();
    assert!(source.remove(1).is_some());
    // Current-format rows omit the removed id. Slot numbers and generation
    // counters restart at the first live row, so both old hints now collide.
    let bytes = save_codec::serialize(&*source).unwrap();
    let mut restored: EntityStore = save_codec::deserialize(&bytes).unwrap();
    let live2 = restored.slot_of(2).unwrap();
    let live3 = restored.slot_of(3).unwrap();
    assert_eq!((old1, old2), (live2, live3));
    verify_indexes(&restored, [first, second]);

    let before = restored.lookups();
    assert_eq!(restored.resolve_slot(Some(live2), 2), Some(live2));
    assert_eq!(restored.owner_with_slot_hint(Some(live2), 2), Some(first));
    assert_eq!(restored.get_at_slot(live2, 2).unwrap().1.stable_id(), 2);
    assert_eq!(
        restored
            .get_with_slot_hint(Some(live2), 2)
            .unwrap()
            .1
            .stable_id(),
        2
    );
    assert_eq!(
        restored.lookups(),
        before,
        "valid hints must not hash the id"
    );

    assert_eq!(restored.resolve_slot(Some(old1), 1), None);
    assert_eq!(restored.owner_with_slot_hint(Some(old1), 1), None);
    assert!(restored.get_at_slot(old1, 1).is_none());
    assert!(restored.get_with_slot_hint(Some(old1), 1).is_none());
    assert_eq!(restored.resolve_slot(Some(old2), 2), Some(live2));
    assert_eq!(restored.owner_with_slot_hint(Some(old2), 2), Some(first));
    assert_eq!(restored.get_at_slot(old2, 2).unwrap().1.stable_id(), 2);
    assert_eq!(
        restored
            .get_with_slot_hint(Some(old2), 2)
            .unwrap()
            .1
            .stable_id(),
        2
    );
    let recovered = restored.lookups().0 - before.0;
    assert_eq!(recovered, 8);
    restored.focus_slot(old1, 1);
    assert!(restored.get(1).is_none());
    restored.focus_slot(old2, 2);
    assert_eq!(restored.get(2).unwrap().stable_id(), 2);
    assert_eq!(
        restored.with_non_expiry_mut_at_slot(old1, 1, |_| -> u64 { panic!("retired callback") }),
        None::<u64>
    );
    assert_eq!(
        restored.with_non_expiry_mut_at_slot(old2, 2, |actor| actor.stable_id()),
        Some(2)
    );
    for id in [2, 3] {
        restored.set_foot_occupation_enabled_for_test(id, true);
    }
    restored.suspend_foot_occupation_at_slot(old1, 1);
    assert!(restored.foot_occupation_enabled(2));
    restored.suspend_foot_occupation_at_slot(old2, 2);
    assert!(!restored.foot_occupation_enabled(2));
    assert!(restored.foot_occupation_enabled(3));
    assert_eq!(restored.owner_of(3), Some(second));
    eprintln!("P03.3 valid_hint_lookups=0 stale_hint_fallbacks={recovered} foreign_mutations=0");
}

fn assert_foundation(sim: &Simulation, cells: &[(u16, u16)], expected: Option<u64>) {
    for &(x, y) in cells {
        let occupants: Vec<_> = sim
            .substrate
            .occupancy
            .get(x, y)
            .into_iter()
            .flat_map(|cell| cell.iter().map(|entry| entry.entity_id))
            .collect();
        assert_eq!(
            occupants.as_slice(),
            expected.as_slice(),
            "footprint at {x},{y}"
        );
        assert_eq!(
            sim.substrate.raw_cell_occupation.ground_bits(x, y),
            if expected.is_some() { 0x80 } else { 0 }
        );
        assert_eq!(sim.substrate.raw_cell_occupation.deck_bits(x, y), 0);
    }
}

#[test]
fn built_and_map_placed_foundations_retire_once_even_when_reused_in_the_same_frame() {
    for preplaced in [false, true] {
        let (mut sim, rules, owner, rival) = world();
        let start = sim.session.binary_frame();
        let id = if preplaced {
            let placements = parse_map_entities(
                &IniFile::from_str("[Structures]\n0=Americans,DEPOT,256,16,16,0,None,0,0,0\n"),
                4,
            );
            assert_eq!(sim.spawn_from_map(&placements, Some(&rules)), 1);
            sim.substrate.entities.building_registry_at(0).unwrap()
        } else {
            sim.spawn_object("DEPOT", "Americans", 16, 16, 0, &rules)
                .unwrap()
        };
        let cells =
            crate::sim::occupancy::entity_occupancy_cells(sim.substrate.entities.get(id).unwrap());
        assert_eq!(cells.len(), 4);
        let threat = |sim: &Simulation| {
            sim.houses[&rival]
                .spatial_threat_values()
                .iter()
                .copied()
                .max()
                .unwrap()
        };
        assert_foundation(&sim, &cells, Some(id));
        assert_eq!(threat(&sim), 32);
        assert_eq!(sim.substrate.entities.cached_spatial_threat(id), Some(32));
        let initial_generation = sim.houses[&rival].spatial_threat_generation();
        let old_slot = sim.substrate.entities.slot_of(id).unwrap();
        assert_eq!(sim.houses[&owner].tracking().buildings(), 1);

        sim.uninit_with_rules(id, &rules);
        assert_foundation(&sim, &cells, None);
        assert_eq!(threat(&sim), 0);
        assert_eq!(
            sim.houses[&rival].spatial_threat_generation(),
            initial_generation + 1
        );
        // Reuse the footprint before the first destructor. The old record
        // and duplicate ticket must never remove the new occupancy.
        let next = sim
            .spawn_object("DEPOT", "Americans", 16, 16, 0, &rules)
            .unwrap();
        assert!(next > id);
        let destination = crate::sim::components::DriveCoord {
            x: 16 * 256 + 128,
            y: 16 * 256 + 128,
            z: 0,
        };
        let before = sim.state_hash();
        assert_eq!(
            sim.place_building_with_cleared_foundation(
                id,
                destination,
                0,
                &rules,
                Some(rules.overlay_registry()),
                &mut FrameEffects::default(),
            ),
            None
        );
        assert_eq!(
            sim.state_hash(),
            before,
            "retired building must not clear a live site"
        );
        assert_foundation(&sim, &cells, Some(next));
        let generation = sim.houses[&rival].spatial_threat_generation();
        assert_eq!(generation, initial_generation + 2);
        sim.uninit_with_rules(id, &rules);
        let tickets = sim
            .substrate
            .pending_delete
            .object_ids()
            .into_iter()
            .filter(|&obj| obj == id)
            .count();
        assert_eq!(
            tickets, 2,
            "the existing queue preserves duplicate notifications"
        );
        assert_foundation(&sim, &cells, Some(next));
        assert_eq!(threat(&sim), 32);
        assert_eq!(sim.houses[&rival].spatial_threat_generation(), generation);
        verify_indexes(&sim.substrate.entities, [owner, rival]);
        collect(&mut sim, &rules);
        sim.uninit_with_rules(id, &rules);
        collect(&mut sim, &rules);
        assert_eq!(finalized(&sim, id), 1);
        assert_eq!(finalized(&sim, next), 0);
        assert!(!sim.object_is_pending_delete(id));
        assert_eq!(
            sim.substrate.entities.resolve_slot(Some(old_slot), id),
            None
        );
        assert_eq!(sim.houses[&owner].tracking().buildings(), 1);
        assert_foundation(&sim, &cells, Some(next));
        assert_eq!(threat(&sim), 32);
        assert_eq!(sim.houses[&rival].spatial_threat_generation(), generation);
        verify_indexes(&sim.substrate.entities, [owner, rival]);
        sim.uninit_with_rules(next, &rules);
        collect(&mut sim, &rules);
        assert_eq!(finalized(&sim, next), 1);
        assert_eq!(sim.houses[&owner].tracking().buildings(), 0);
        assert_eq!(threat(&sim), 0);
        assert_foundation(&sim, &cells, None);
        assert_eq!(sim.session.binary_frame(), start);
        verify_indexes(&sim.substrate.entities, [owner, rival]);
        eprintln!(
            "P03.3 map_placement={preplaced} duplicate_tickets={tickets} original_finalizers={} replacement_finalizers={} footprint_cells={} residual_threat={} initial_to_final_writes={}",
            finalized(&sim, id),
            finalized(&sim, next),
            cells.len(),
            threat(&sim),
            sim.houses[&rival].spatial_threat_generation() - initial_generation,
        );
    }
}

#[test]
fn rebuilding_indexes_preserves_the_primary_occupancy_order_and_live_targets() {
    let (mut sim, rules, first, second) = world();
    let mut ids = Vec::new();
    for x in 13..=18 {
        ids.push(
            sim.spawn_object("TRUCK", "Americans", x, 16, 0, &rules)
                .unwrap(),
        );
    }
    let victim = ids[1];
    let target = ids[3];
    let changed = ids[4];
    change(&mut sim, &rules, changed, second);
    sim.uninit_with_rules(victim, &rules);
    collect(&mut sim, &rules);
    let holders = [ids[0], ids[2], ids[5]];
    for &id in &holders {
        sim.substrate
            .entities
            .get_mut(id)
            .unwrap()
            .store_attack_target(Some(TargetKind::Entity(target)));
    }
    assert_eq!(
        sim.expiry_listeners.targeters(
            &mut sim.substrate.entities,
            &sim.substrate.spawn_managers,
            target
        ),
        holders
    );
    let saved = save_codec::serialize(&sim.substrate.entities).unwrap();
    let mut entities: EntityStore = save_codec::deserialize(&saved).unwrap();
    let occupied = save_codec::serialize(&sim.substrate.occupancy).unwrap();
    let mut occupancy: crate::sim::occupancy::OccupancyGrid =
        save_codec::deserialize(&occupied).unwrap();
    let scheduled = save_codec::serialize(&sim.substrate.logic).unwrap();
    let mut logic: crate::sim::world::LogicVector = save_codec::deserialize(&scheduled).unwrap();
    let mut listeners = crate::sim::world::ExpiryListeners::default();
    verify_indexes(&entities, [first, second]);
    assert_eq!(entities.owner_of(changed), Some(second));
    assert!(!entities.contains(victim));
    logic.sync_entity_slots(&entities);
    // Validate references before restoring lookup metadata. A missing
    // occupant must not be guessed from the cell or reassigned to a slot.
    let mut missing = entities.clone();
    assert!(missing.remove(holders[0]).is_some());
    assert!(occupancy.restore_memberships(&missing).is_err());
    assert_eq!(save_codec::serialize(&occupancy).unwrap(), occupied);
    occupancy.restore_memberships(&entities).unwrap();
    let scheduled_ids: Vec<_> = logic.iter().collect();
    assert_eq!(
        scheduled_ids,
        sim.substrate.logic.iter().collect::<Vec<_>>()
    );
    for (id, slot) in scheduled_ids.iter().zip(logic.entity_slots()) {
        assert_eq!(*slot, entities.slot_of(*id));
    }
    for x in 13..=18 {
        let actual: Vec<_> = occupancy
            .get(x, 16)
            .into_iter()
            .flat_map(|cell| {
                cell.iter().map(|entry| {
                    let id = entry.entity_id;
                    assert_eq!(entry.slot, entities.slot_of(id));
                    id
                })
            })
            .collect();
        let expected = (x != 14).then_some(ids[(x - 13) as usize]);
        assert_eq!(actual.as_slice(), expected.as_slice());
    }
    let rebuilt = listeners.targeters(&mut entities, &sim.substrate.spawn_managers, target);
    assert_eq!(rebuilt, holders);
    assert_eq!(save_codec::serialize(&entities).unwrap(), saved);
    assert_eq!(save_codec::serialize(&occupancy).unwrap(), occupied);
    assert_eq!(save_codec::serialize(&logic).unwrap(), scheduled);
    // The derived index must return to incremental maintenance after
    // its first read, including retargets to an already existing object.
    entities
        .get_mut(holders[1])
        .unwrap()
        .store_attack_target(Some(TargetKind::Entity(changed)));
    assert_eq!(
        listeners.targeters(&mut entities, &sim.substrate.spawn_managers, target),
        [holders[0], holders[2]]
    );
    assert_eq!(
        listeners.targeters(&mut entities, &sim.substrate.spawn_managers, changed),
        [holders[1]]
    );
    eprintln!(
        "P03.3 rebuilt_entities={} logical_entries={} target_holders={} stale_handles=0",
        entities.len(),
        scheduled_ids.len(),
        holders.len()
    );
}

#[test]
fn retirement_guard_keeps_construction_limbo_and_partial_lifetime_states_distinct() {
    // Only completed UnInit combines both terminal bits. In particular
    // a ticket can precede death, and native alive is independent of HP.
    for (alive, dying, queued) in [
        (true, false, true),
        (false, false, false),
        (true, true, false),
    ] {
        let mut sim = Simulation::new();
        insert_entity(&mut sim, 1, EntityCategory::Unit);
        let actor = sim.substrate.entities.get_mut(1).unwrap();
        actor.lifecycle.set_object_alive_for_test(alive);
        actor.death.set_dying_for_test(dying);
        if queued {
            sim.substrate.pending_delete.queue_object(1);
        }
        assert!(matches!(
            sim.try_reveal_entity(1, common_raw_request(8, 8, 0, 128, 128)),
            RevealOutcome::Revealed { .. }
        ));
        assert!(
            sim.substrate
                .entities
                .get(1)
                .unwrap()
                .lifecycle
                .cell_marked()
        );
    }
}
