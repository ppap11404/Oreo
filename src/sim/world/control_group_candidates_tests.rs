//! Batch assignment must still evict unselected members of the group.

use super::*;
use crate::sim::command::Command;
use crate::sim::scenario_session::ScenarioGameMode;

fn compare_group_order(sim: &Simulation) -> Vec<u64> {
    let control = control_projection(&sim.session, &sim.houses);
    let entities = &sim.substrate.entities;
    let slow: Vec<_> = entities
        .iter_sorted()
        .filter_map(|(id, e)| control.can_select(e.owner()).then_some(id))
        .collect();
    let indexed: Vec<_> = control_group_members(entities, &control)
        .map(|e| e.stable_id())
        .collect();
    assert_eq!(indexed, slow);
    indexed
}

#[test]
fn batch_group_assignment_reads_only_eligible_rows_and_keeps_order() {
    let rules = RuleSet::empty_for_test();
    let mut sim = crate::sim::arena_fixture::rival_arena(rules, 731060);
    sim.session.set_game_mode(ScenarioGameMode::Skirmish);
    let owner = sim.interner.get("Americans").unwrap();
    let opponent = sim.interner.get("Russians").unwrap();
    sim.session.set_current_house_for_test(Some(owner));
    let ty = sim.interner.intern("TEST");
    for id in 1..=512 {
        let actor_owner = if matches!(id, 2 | 4 | 96 | 512) {
            owner
        } else {
            opponent
        };
        let mut actor = GameEntity::new_at_frame_zero_for_test(
            id,
            12,
            12,
            0,
            0,
            actor_owner,
            combat::Health::new(100),
            ty,
            EntityCategory::Unit,
            0,
            5,
            true,
        );
        actor.assign_object_group(if id == 2 || id == 3 { 5 } else { -1 });
        sim.substrate.entities.insert(actor);
    }
    let members = compare_group_order(&sim);
    assert_eq!(members, [2, 4, 96, 512]);
    let selected = vec![96, 4, 4, 19, 99];
    // Full scan with the old admission order, independent of the new
    // iterator and the shared pending/committed group transition.
    let expected: Vec<_> = sim
        .substrate
        .entities
        .iter_sorted()
        .map(|(id, e)| {
            let old = e.control_group();
            let assigned = if e.owner() != owner {
                old
            } else if selected.contains(&id) {
                5
            } else if old == 5 {
                -1
            } else {
                old
            };
            (id, assigned)
        })
        .collect();
    assert!(sim.apply_command(
        "Americans",
        &Command::AssignControlGroup {
            group: 5,
            entity_ids: selected
        },
        Some(rules),
    ));
    let observed: Vec<_> = sim
        .substrate
        .entities
        .iter_sorted()
        .map(|(id, e)| (id, e.control_group()))
        .collect();
    assert_eq!(observed, expected);
    let roster = observed.len();
    eprintln!(
        "P02.2 batch_assignment owner_rows={roster} group_rows={} saved_group_reads={}",
        members.len(),
        roster - members.len(),
    );
    sim.substrate.entities.change_owner(512, opponent);
    sim.substrate.entities.change_owner(50, owner);
    assert!(sim.substrate.entities.remove(4).is_some());
    assert_eq!(compare_group_order(&sim), [2, 50, 96]);
}
