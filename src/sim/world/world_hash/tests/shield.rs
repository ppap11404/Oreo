//! Shake each authoritative input independently through the live entity fold.

use super::Simulation;
use crate::sim::game_entity::GameEntity;
use crate::sim::shield::ShieldState;
use serde_json::{Value, json};

fn digest(shield: Option<ShieldState>) -> (u64, u64) {
    let mut sim = Simulation::with_seed(1);
    let mut entity = GameEntity::test_default(1, "TEST", "Neutral", 10, 10);
    entity.seldom.shield = shield;
    sim.substrate.entities.insert(entity);
    let owner = sim
        .state_hash_owners()
        .into_iter()
        .find(|(name, _)| *name == "entities")
        .expect("entity hash owner")
        .1;
    (owner, sim.state_hash())
}

fn assert_changed(before: (u64, u64), after: (u64, u64), field: &str) {
    assert_ne!(before.0, after.0, "entity owner skipped {field}");
    assert_ne!(before.1, after.1, "world fold skipped {field}");
}

#[test]
fn shield_presence_and_type_identity_reach_both_folds() {
    let make = |name: &str| Some(ShieldState::new(name.to_owned(), 0, 100));
    let broken = digest(make("TestShield"));
    assert_changed(digest(None), broken, "zero-HP shield");
    assert_eq!(broken, digest(make("TESTshield")));
    assert_changed(broken, digest(make("OtherShield")), "type_name");
}

#[test]
fn every_shield_state_field_changes_the_entity_and_world_digests() {
    let shield = ShieldState::new("TestShield".to_owned(), 100, 100);
    let expected = digest(Some(shield.clone()));
    // Mutate only the current in-memory data. No old save formats or test-only
    // setters exposing the private accumulator and cooldown fields are needed.
    let baseline = serde_json::to_value(shield).unwrap();
    let probe = |field: &str, value: Value| {
        let mut changed = baseline.clone();
        let slot = changed
            .pointer_mut(field)
            .unwrap_or_else(|| panic!("missing {field}"));
        assert_ne!(*slot, value, "inactive probe for {field}");
        *slot = value;
        let current: ShieldState = serde_json::from_value(changed).unwrap();
        assert_changed(expected, digest(Some(current)), field);
    };
    probe("/hp", json!(99));
    probe("/online", json!(false));
    probe("/temporal", json!(true));
    probe("/self_healing_enabled", json!(false));
    probe("/last_break_frame", json!(1));
    for timer in [
        "self_healing_combat_restart",
        "self_healing",
        "respawn_combat_restart",
        "respawn",
    ] {
        probe(&format!("/timers/{timer}/started"), json!(true));
        probe(&format!("/timers/{timer}/timer/start_frame"), json!(7));
        probe(&format!("/timers/{timer}/timer/duration"), json!(31));
    }
}
