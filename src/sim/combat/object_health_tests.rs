use super::*;
use std::cell::Cell;

/// The scalar and callback-mutation comparisons call the same Object body as
/// production. This adapter supplies only storage and explicitly observed sinks.
struct LocalHealthHost<'a, F> {
    entity: &'a mut GameEntity,
    strength: &'a Cell<i32>,
    npatch: bool,
    callback: F,
}

impl<F: FnMut(&mut GameEntity, HealthCallback)> ObjectHealthHost for LocalHealthHost<'_, F> {
    fn yellow_includes_boundary(&self) -> bool {
        self.npatch
    }

    fn object(&self) -> Option<&GameEntity> {
        Some(self.entity)
    }

    fn object_mut(&mut self) -> Option<&mut GameEntity> {
        Some(self.entity)
    }

    fn current_strength(&self) -> Option<i32> {
        Some(self.strength.get())
    }

    fn invoke(&mut self, callback: HealthCallback) {
        (self.callback)(self.entity, callback);
    }
}

#[test]
fn receiver_commit_keeps_negative_heal_on_exact_zero_techno_tail_and_wide_hits() {
    use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
    use crate::sim::combat::{EntityDamageEvent, ResolvedReceiveDamage, damage::DamageOutcome};
    use crate::sim::intern::test_interner;
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=X\n[X]\nStrength=70000\nArmor=none\n",
    ))
    .unwrap();
    let mut interner = test_interner();
    let warhead = interner.intern("WH");
    for (hp, damage, alive, expected, expected_state, object_kill, techno_death) in [
        (
            1,
            i32::MIN,
            true,
            -2147483647,
            DamageState::Unaffected,
            false,
            false,
        ),
        (65536, 65536, true, 0, DamageState::Dead, true, true),
        (100, 1, false, 99, DamageState::AlreadyDead, false, false),
        (100, 100, false, 0, DamageState::AlreadyDead, false, false),
        (-17, 1, true, -17, DamageState::Unaffected, false, false),
    ] {
        let mut world = crate::sim::world::Simulation::new();
        let mut entity = GameEntity::test_default(1, "X", "Americans", 2, 2);
        entity.set_type_ref_for_test(interner.intern("X"));
        entity.set_owner_for_test(interner.intern("Americans"));
        entity.health.set_for_test(hp);
        entity.lifecycle.set_object_alive_for_test(alive);
        world.interner = interner.clone();
        world.substrate.entities.insert(entity);
        *world
            .substrate
            .entities
            .estimated_health_mut_for_test(1)
            .unwrap() = crate::sim::estimated_health::EstimatedHealth::from_raw(-123);
        let event =
            EntityDamageEvent::area(1, damage, 0, super::super::RAD_NO_ATTACKER, None, warhead);
        let outcome = DamageOutcome {
            readiness_damage: None,
            apply_object_damage: hp > 0,
            hp_delta: if hp > 0 { damage } else { 0 },
            post_object_damage: Some(damage),
            psychedelic_value: None,
            invulnerability_impact_damage: None,
            reached_survivor_postlude: true,
        };
        let resolved = ResolvedReceiveDamage {
            outcome,
            invulnerability_impact: None,
        };
        let receipt = super::super::receiver_health::commit_receiver_health(
            &event,
            &mut crate::sim::combat::receiver_call::ReceiverDamage::new(
                event.damage,
                event.damage_writeback,
            ),
            &mut world,
            &rules,
            Some(resolved),
            &mut crate::sim::world::FrameEffects::default(),
            false,
        )
        .unwrap();
        assert_eq!(
            world.substrate.entities.get(1).unwrap().health.current(),
            expected
        );
        assert_eq!(
            world.substrate.entities.estimated_health(1).unwrap().get(),
            -123
        );
        assert_eq!(receipt.state, expected_state);
        assert_eq!(receipt.reached_exact_zero, object_kill);
        assert_eq!(receipt.entered_techno_death, techno_death);
        // Result 5 returns before the survivor tail (`0x00701F80`).
        assert_eq!(receipt.uncloak_after_damage, alive && !techno_death);
        assert_eq!(
            receipt.synchronous_retaliation,
            alive && !techno_death && damage >= 0
        );
        if damage == 65536 {
            assert_eq!(receipt.positive_postlude.unwrap().0, 65536);
        }
    }
}

/// The integer `is_full` answers what the masked chop53 division and
/// FCOMP against 1.0 answer, including x/0, 0/0 and the i32 extremes.
#[test]
fn is_full_matches_the_masked_ratio_compare() {
    use crate::util::native_x87::MaskedX87Ordering::{Equal, Greater};
    let mut values = vec![i32::MIN, i32::MIN + 1, i32::MAX - 1, i32::MAX];
    for base in [0i32, 1, 2, 3, 100, 600, 1 << 24, 1 << 30] {
        for delta in [-1i32, 0, 1] {
            let v = base + delta;
            values.extend([v, -v]);
        }
    }
    for &strength in &values {
        for &health in &values {
            let health = Health::new(health);
            let native = matches!(health.compare_ratio(strength, 1.0), Equal | Greater);
            assert_eq!(health.is_full(strength), native, "{health:?} / {strength}");
        }
    }
}

/// NPatch #2968 (NPExt bug-fix changelog item 65): a hit landing exactly on
/// `strength >> 1` is the yellow crossing, and the next hit from that boundary
/// does not cross it again, so the yellow Tags (39 with a source, 42) run once.
#[test]
fn npatch_exact_yellow_hit_crosses_once() {
    let strength = Cell::new(100);
    let mut entity = GameEntity::test_default(1, "X", "Americans", 2, 2);
    entity.health.set_for_test(100);
    entity.lifecycle.set_object_alive_for_test(true);
    let mut results = Vec::new();
    let mut yellow_tags = Vec::new();
    for damage in [50, 10] {
        let mut host = LocalHealthHost {
            entity: &mut entity,
            strength: &strength,
            npatch: true,
            callback: |_: &mut GameEntity, callback: HealthCallback| {
                if let HealthCallback::Tag {
                    kind: kind @ (39 | 42),
                    ..
                } = callback
                {
                    yellow_tags.push(kind);
                }
            },
        };
        let mut packet = damage;
        results.push(commit(
            &mut host,
            &mut packet,
            strength.get(),
            true,
            false,
            0.25,
            true,
            false,
        ));
    }
    assert_eq!(results, [DamageState::Yellow, DamageState::Damaged]);
    assert_eq!(yellow_tags, [39, 42]);
    assert_eq!(entity.health.current(), 40);
}
