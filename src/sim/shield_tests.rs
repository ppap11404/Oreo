//! Shield damage, recovery and one-shot transition regressions.

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::{EntityDamageEvent, RAD_NO_ATTACKER};
use crate::sim::game_entity::GameEntity;
use crate::sim::world::ObservedEvent;
use crate::sim::world::{FrameEffects, ObjectAiCtx, Simulation};
use vera20k_wasm_ext::triggers::EVENT_SHIELD_BROKEN;

const VERSES: &str = "Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%";

/// A vehicle whose `TEST` type binds `ShieldType=TestShield`.
fn rules(shield: &str, warhead: &str) -> RuleSet {
    fixture("Strength=100", 200, shield, warhead)
}

fn fixture(capacity: &str, strength: i32, shield: &str, warhead: &str) -> RuleSet {
    let ini = IniFile::from_str(&crate::rules::phobos_shields::shield_fixture_ini(
        capacity, strength, shield, warhead,
    ));
    RuleSet::from_ini(&ini).expect("shield fixture rules")
}

fn scene(rules: &RuleSet) -> (Simulation, u64) {
    let mut sim = Simulation::with_seed(1);
    let owner = sim.interner.intern("Neutral");
    let type_ref = sim.interner.intern("TEST");
    let mut entity = GameEntity::test_default(1, "TEST", "Neutral", 10, 10);
    entity.set_owner_for_test(owner);
    entity.set_type_ref_for_test(type_ref);
    entity.health.set_for_test(200);
    entity.lifecycle.set_in_limbo_for_test(false);
    entity.lifecycle.set_cell_marked_for_test(true);
    let shield = rules.shield_type("TestShield").expect("fixture type");
    entity.seldom.shield = Some(Box::new(ShieldState::new(
        "TestShield",
        shield.initial_strength(),
        shield.strength(),
    )));
    sim.substrate.entities.insert(entity);
    (sim, 1)
}

fn hit(sim: &mut Simulation, rules: &RuleSet, damage: i32) {
    let _ = observe_hit(sim, rules, damage, RAD_NO_ATTACKER);
}

fn observe_hit(
    sim: &mut Simulation,
    rules: &RuleSet,
    damage: i32,
    attacker: u64,
) -> Vec<ObservedEvent> {
    let mut breaks = Vec::new();
    let mut observer = |event: ObservedEvent| {
        if event.kind == EVENT_SHIELD_BROKEN {
            breaks.push(event);
        }
    };
    let warhead = sim.interner.intern("WH");
    sim.commit_noncombat_aoe_hits(
        rules,
        None,
        &[EntityDamageEvent::area(
            1, damage, 0, attacker, None, warhead,
        )],
        &mut FrameEffects::default().with_event_observer(&mut observer),
    );
    breaks
}

fn shield(sim: &Simulation) -> &ShieldState {
    sim.substrate.entities.get(1).unwrap().shield().unwrap()
}

fn health(sim: &Simulation) -> i32 {
    sim.substrate.entities.get(1).unwrap().health.current()
}

fn visit(sim: &mut Simulation, id: u64, data: &RuleSet) -> Option<ModuleEvent> {
    let frame = sim.session.binary_frame();
    visit_at(sim, id, frame, data)
}

fn visit_at(sim: &mut Simulation, id: u64, frame: u32, data: &RuleSet) -> Option<ModuleEvent> {
    let slot = sim.substrate.entities.slot_of(id).expect("fixture entity");
    super::tick(
        &mut sim.substrate.entities,
        &sim.interner,
        &sim.power_states,
        frame,
        slot,
        data,
    )
}

#[test]
fn repeated_hits_reuse_the_shield_allocation_and_bound_name() {
    use crate::util::save_codec::{deserialize, serialize};

    let data = rules("", "");
    let (mut sim, _) = scene(&data);
    let address = std::ptr::from_ref(shield(&sim));
    let name = shield(&sim).type_name.clone();
    for expected in [90, 80, 70] {
        hit(&mut sim, &data, 10);
        let state = shield(&sim);
        assert_eq!(state.hp(), expected);
        assert!(std::ptr::eq(address, state));
        assert!(std::sync::Arc::ptr_eq(&name, &state.type_name));
    }
    let slot = &sim.substrate.entities.get(1).unwrap().seldom.shield;
    let bytes = serialize(slot).unwrap();
    assert_eq!(bytes, serialize(&Some(shield(&sim))).unwrap());
    let loaded: Option<Box<ShieldState>> = deserialize(&bytes).unwrap();
    assert_eq!(loaded.as_deref(), Some(shield(&sim)));
    assert_eq!(
        serde_json::to_value(slot).unwrap()["type_name"],
        "TestShield"
    );
}

#[test]
fn stale_slots_do_not_tick_replacements_and_missing_types_allow_cleanup() {
    let data = rules("", "");
    let empty = RuleSet::from_ini(&IniFile::from_str("")).unwrap();
    let (mut sim, id) = scene(&data);
    let stale = sim.substrate.entities.slot_of(id).unwrap();
    let mut replacement = sim.substrate.entities.remove(id).unwrap();
    replacement.health.set_for_test(0);
    sim.substrate.entities.insert(replacement);
    assert!(
        super::tick(
            &mut sim.substrate.entities,
            &sim.interner,
            &sim.power_states,
            0,
            stale,
            &data,
        )
        .is_none()
    );
    assert_eq!(shield(&sim).hp(), 100);
    let (slot, _) = sim
        .substrate
        .entities
        .get_with_slot_hint(Some(stale), id)
        .unwrap();
    assert_ne!(slot, stale);
    assert!(visit(&mut sim, id, &empty).is_none());
    assert!(sim.substrate.entities.get(id).unwrap().shield().is_none());
}

#[test]
fn self_healing_restores_points_on_its_rate() {
    let rules = rules("SelfHealing=0.25\nSelfHealing.Rate=0.2", "");
    let (mut sim, _) = scene(&rules);
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .seldom
        .shield
        .as_mut()
        .unwrap()
        .hp = 40;
    sim.session.set_binary_frame_for_test(0);

    let _ = visit(&mut sim, 1, &rules);
    assert_eq!(shield(&sim).hp(), 40, "the first visit starts the timer");
    sim.session.set_binary_frame_for_test(180);
    let _ = visit(&mut sim, 1, &rules);
    assert_eq!(shield(&sim).hp(), 65, "0.2 minutes = 180 frames adds 25");
}

fn temporal_shield_scene() -> (RuleSet, Simulation, u64, u64) {
    let rules = RuleSet::from_ini(&IniFile::from_str(&format!(
        "[VehicleTypes]\n0=TEST\n1=WARPER\n\
         [Warheads]\n0=WH\n1=WarpWH\n\
         [TEST]\nStrength=200\nArmor=heavy\nShieldType=TestShield\n\
         [WARPER]\nStrength=100\nPrimary=Beam\n\
         [Beam]\nDamage=1\nWarhead=WarpWH\n\
         [WarpWH]\nTemporal=yes\n{VERSES}\n[WH]\n{VERSES}\n\
         [ShieldTypes]\n0=TestShield\n\
         [TestShield]\nStrength=100\nSelfHealing=0.25\nSelfHealing.Rate=0.1\nRespawn=0.5\nRespawn.Rate=0.1\n"
    ))).unwrap();
    let mut sim = Simulation::with_seed(1);
    let target = sim
        .spawn_object("TEST", "Neutral", 10, 10, 0, &rules)
        .unwrap();
    let warper = sim
        .spawn_object("WARPER", "Neutral", 11, 10, 0, &rules)
        .unwrap();
    (rules, sim, target, warper)
}

/// TemporalClass::Update's Phobos hook calls `ShieldClass::AI_Temporal`;
/// the frozen leaf then skips Techno AI (`UnitClass::AI @ 0x736204`).
#[test]
fn temporal_freeze_preserves_recovery_time_until_the_object_resumes() {
    let (rules, mut sim, target, warper) = temporal_shield_scene();
    let points = |sim: &Simulation| {
        sim.substrate
            .entities
            .get(target)
            .unwrap()
            .seldom
            .shield
            .as_ref()
            .unwrap()
            .hp()
    };
    sim.substrate
        .entities
        .get_mut(target)
        .unwrap()
        .seldom
        .shield
        .as_mut()
        .unwrap()
        .hp = 40;
    let _ = visit(&mut sim, target, &rules);
    sim.session.set_binary_frame_for_test(30);
    sim.temporal_initiate_warp(
        warper,
        Some(target),
        &rules,
        None,
        &mut FrameEffects::default(),
    );
    assert!(sim.substrate.entities.get(target).unwrap().ai_frozen());
    sim.object_ai_visit_one(target, Some(&rules), &mut ObjectAiCtx::default());
    sim.session.set_binary_frame_for_test(300);
    sim.object_ai_visit_one(target, Some(&rules), &mut ObjectAiCtx::default());
    assert_eq!(
        points(&sim),
        40,
        "recovery stayed paused throughout the warp"
    );
    Simulation::temporal_let_go(
        &mut sim.substrate,
        &mut sim.houses,
        &mut sim.power_states,
        warper,
        rules.ares_form(),
    );
    sim.object_ai_visit_one(target, Some(&rules), &mut ObjectAiCtx::default());
    sim.session.set_binary_frame_for_test(359);
    let _ = visit(&mut sim, target, &rules);
    assert_eq!(points(&sim), 40, "the saved recovery time has not elapsed");
    sim.session.set_binary_frame_for_test(360);
    let _ = visit(&mut sim, target, &rules);
    assert_eq!(points(&sim), 65, "recovery resumes at the saved deadline");
}

#[test]
fn thawed_target_resumes_shield_recovery_under_a_living_erase_head() {
    let (rules, mut sim, target, warper) = temporal_shield_scene();
    hit(&mut sim, &rules, 60);
    let _ = visit(&mut sim, target, &rules);
    sim.session.set_binary_frame_for_test(30);
    sim.temporal_initiate_warp(
        warper,
        Some(target),
        &rules,
        None,
        &mut FrameEffects::default(),
    );
    sim.object_ai_visit_one(target, Some(&rules), &mut ObjectAiCtx::default());
    assert!(shield(&sim).temporal);

    sim.session.set_binary_frame_for_test(300);
    sim.substrate
        .entities
        .get_mut(target)
        .unwrap()
        .set_warped_out(false);
    sim.object_ai_visit_one(target, Some(&rules), &mut ObjectAiCtx::default());
    assert_eq!(
        sim.substrate
            .entities
            .get(target)
            .unwrap()
            .temporal
            .chain_head(),
        Some(warper)
    );
    assert!(!shield(&sim).temporal);
    sim.session.set_binary_frame_for_test(360);
    sim.object_ai_visit_one(target, Some(&rules), &mut ObjectAiCtx::default());
    assert_eq!(shield(&sim).hp(), 65);
}

#[test]
fn the_dispatched_receiver_returns_the_damage_left_by_the_shield() {
    use crate::sim::combat::{combat_aoe::AreaDamageReceiver, world_receiver};
    let rules = rules("", "");
    let (mut sim, _) = scene(&rules);
    let warhead = sim.interner.intern("WH");
    let event = EntityDamageEvent::area(1, 40, 0, RAD_NO_ATTACKER, None, warhead);
    let (_, packet) = world_receiver::commit_receiver(
        &mut sim,
        &mut world_receiver::ReceiverRun::default(),
        AreaDamageReceiver::Entity(event),
        &rules,
        None,
        &mut Vec::new(),
    );
    assert_eq!(packet, 0);
    assert_eq!(health(&sim), 200);
    assert_eq!(
        shield(&sim).hp(),
        60,
        "one receiver absorbed the 40-point hit once"
    );
}

/// `IsBrokenAndNonRespawning` gates the shield bar: a broken shield with no
/// `Respawn=` draw is suppressed, a respawning one keeps its empty bar.
#[test]
fn a_broken_shield_draws_only_while_it_can_respawn() {
    let fixed = rules("Respawn=0", "");
    let ty = fixed.shield_type("TestShield").unwrap();
    let mut state = ShieldState::new("TestShield", 100, 100);
    state.hp = 0;
    assert!(state.broken_non_respawning(ty));

    let respawning = rules("Respawn=0.5", "");
    let ty = respawning.shield_type("TestShield").unwrap();
    assert!(!state.broken_non_respawning(ty));
}

/// ShieldClass::CanBePenetrated checks the Psychedelic arm before the
/// generic Shield.Penetrate flag (Phobos b90ab4bc, receive hook 0x701900).
#[test]
fn a_berserk_immune_shield_absorbs_a_normally_penetrating_psychedelic_hit() {
    let rules = rules(
        "ImmuneToBerserk=yes",
        "Psychedelic=yes\nShield.Penetrate=yes",
    );
    let (mut sim, _) = scene(&rules);
    hit(&mut sim, &rules, 40);
    assert_eq!(shield(&sim).hp(), 60, "the shield intercepts the packet");
    assert_eq!(health(&sim), 200);
}

/// Phobos's active-shield receive arm restarts both recovery timers before
/// the separate non-Psychedelic fallback (Hooks.ReceiveDamage.cpp:153..177).
#[test]
fn absorbed_psychedelic_damage_restarts_both_combat_delays() {
    let rules = rules(
        "ImmuneToBerserk=yes\nSelfHealing=0.25\nSelfHealing.Rate=0.1\n\
         SelfHealing.RestartInCombatDelay=10\nRespawn.RestartInCombatDelay=7",
        "Psychedelic=yes\nShield.Penetrate=yes",
    );
    let (mut sim, _) = scene(&rules);
    hit(&mut sim, &rules, 40);
    sim.session.set_binary_frame_for_test(30);
    hit(&mut sim, &rules, 20);
    assert_eq!(shield(&sim).hp(), 40);
    assert_eq!(
        shield(&sim)
            .timers
            .self_healing_combat_restart
            .timer
            .remaining(30),
        10,
    );
    assert_eq!(
        shield(&sim)
            .timers
            .respawn_combat_restart
            .timer
            .remaining(30),
        7,
    );
    sim.session.set_binary_frame_for_test(40);
    let _ = visit(&mut sim, 1, &rules);
    sim.session.set_binary_frame_for_test(129);
    let _ = visit(&mut sim, 1, &rules);
    assert_eq!(
        shield(&sim).hp(),
        40,
        "the restarted healing rate is not due"
    );
    sim.session.set_binary_frame_for_test(130);
    let _ = visit(&mut sim, 1, &rules);
    assert_eq!(shield(&sim).hp(), 65);
}

/// House/Temporal gates zero the calculated packet, but the shared bounds
/// still apply (Phobos ShieldClass.cpp:204..244, receive hook 0x701900).
#[test]
fn a_temporal_warhead_still_applies_the_minimum_shield_damage() {
    let rules = rules("ReceivedDamage.Minimum=10", "Temporal=yes");
    let (mut sim, _) = scene(&rules);
    hit(&mut sim, &rules, 40);
    assert_eq!(shield(&sim).hp(), 90);
    assert_eq!(health(&sim), 200);
}

#[test]
fn shield_break_before_damage_respects_type_filter() {
    let data = rules("", "Shield.Break=yes");
    let (mut sim, _) = scene(&data);
    hit(&mut sim, &data, 40);
    assert_eq!((shield(&sim).hp(), health(&sim)), (0, 160));
    let other = rules("", "Shield.Break=yes\nShield.AffectTypes=Other");
    let (mut sim, _) = scene(&other);
    hit(&mut sim, &other, 40);
    assert_eq!((shield(&sim).hp(), health(&sim)), (60, 200));
}

#[test]
fn shield_attachment_once_and_replace_spent_only() {
    let data = rules(
        "",
        "Shield.AttachTypes=TestShield\nShield.ReplaceNonRespawning=yes",
    );
    let (mut sim, _) = scene(&data);
    sim.substrate.entities.get_mut(1).unwrap().seldom.shield = None;
    hit(&mut sim, &data, 30);
    assert_eq!((shield(&sim).hp(), health(&sim)), (70, 200));
    hit(&mut sim, &data, 70);
    assert_eq!(shield(&sim).hp(), 0);
    hit(&mut sim, &data, 15);
    assert_eq!(shield(&sim).hp(), 85);
}

#[test]
fn shield_uses_custom_ares_armor_and_versus() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let data = rules(
        "Armor=PlateX\n[ArmorTypes]\nPlateX=medium",
        "Versus.PlateX=50%",
    );
    let (mut sim, _) = scene(&data);
    hit(&mut sim, &data, 40);
    assert_eq!((shield(&sim).hp(), health(&sim)), (80, 200));
}

fn check_break(
    events: &[ObservedEvent],
    reason: ShieldBreakReason,
    hp: i32,
    absorbed: i32,
    overflow: i32,
) {
    let [event] = events else {
        panic!("expected one shield break, got {events:?}")
    };
    assert_eq!(event.kind, EVENT_SHIELD_BROKEN);
    assert_eq!(event.subject, 1);
    assert_eq!(event.id, reason as i32);
    assert_eq!(event.value, i64::from(hp));
    assert_eq!(event.value2 as i32, absorbed);
    assert_eq!((event.value2 >> 32) as i32, overflow);
}

#[test]
fn minimum_kernel_result_negates_without_overflow() {
    let ini = crate::rules::phobos_shields::shield_fixture_ini("Strength=100", 200, "", "")
        .replace(
            VERSES,
            "Verses=200%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
        );
    let data = RuleSet::from_ini(&IniFile::from_str(&ini)).unwrap();
    let (mut sim, _) = scene(&data);
    hit(&mut sim, &data, 20);
    assert_eq!(shield(&sim).hp(), 60);
    let events = observe_hit(&mut sim, &data, -(1 << 30), RAD_NO_ATTACKER);
    assert!(events.is_empty());
    assert_eq!((shield(&sim).hp(), health(&sim)), (100, 200));
}

#[test]
fn equivalent_capacities_consume_two_hits_once_then_report_one_committed_break() {
    for input in [
        "Strength=100",
        "Shield.Capacity=100",
        "Strength=100\nShield.Capacity=100",
    ] {
        let data = fixture(input, 500, "", "");
        let (mut sim, _) = scene(&data);
        sim.substrate
            .entities
            .get_mut(1)
            .unwrap()
            .health
            .set_for_test(500);
        let mut source = sim.substrate.entities.get(1).unwrap().clone();
        source.set_stable_id_for_test(2);
        sim.substrate.entities.insert(source);
        assert!(observe_hit(&mut sim, &data, 60, 2).is_empty());
        assert_eq!((shield(&sim).hp(), health(&sim)), (40, 500));
        let events = observe_hit(&mut sim, &data, 70, 2);
        assert_eq!((shield(&sim).hp(), health(&sim)), (0, 470));
        check_break(&events, ShieldBreakReason::Damage, 40, 40, 30);
        assert_eq!(events[0].other, 2);
        assert!(observe_hit(&mut sim, &data, 1, 2).is_empty());
        assert_eq!((shield(&sim).hp(), health(&sim)), (0, 469));
    }
}

#[test]
fn forced_break_and_attached_shield_emit_once_per_positive_to_zero_transition() {
    let data = rules("", "Shield.AttachTypes=TestShield\nShield.Break=yes");
    let (mut sim, _) = scene(&data);
    sim.substrate.entities.get_mut(1).unwrap().seldom.shield = None;
    let events = observe_hit(&mut sim, &data, 25, RAD_NO_ATTACKER);
    check_break(&events, ShieldBreakReason::Forced, 100, 0, 25);
    assert_eq!(events[0].other, 0);
    assert_eq!((shield(&sim).hp(), health(&sim)), (0, 175));
    assert!(observe_hit(&mut sim, &data, 25, RAD_NO_ATTACKER).is_empty());
    assert_eq!(health(&sim), 150);

    let replace = rules(
        "AbsorbOverDamage=yes",
        "Shield.AttachTypes=TestShield\nShield.ReplaceNonRespawning=yes",
    );
    let again = observe_hit(&mut sim, &replace, 115, RAD_NO_ATTACKER);
    check_break(&again, ShieldBreakReason::Damage, 100, 100, 0);
    assert_eq!((shield(&sim).hp(), health(&sim)), (0, 150));
}

#[test]
fn penetration_and_disabled_warhead_actions_do_not_fake_a_break() {
    let data = rules(
        "",
        "Shield.Break=yes\nShield.Penetrate=yes\n[Capabilities]\ncombat.shield.warheads=no",
    );
    let (mut sim, _) = scene(&data);
    assert!(observe_hit(&mut sim, &data, 120, RAD_NO_ATTACKER).is_empty());
    assert_eq!((shield(&sim).hp(), health(&sim)), (100, 80));
}

#[test]
fn self_drain_emits_at_zero_only_and_removal_is_silent() {
    let data = rules("SelfHealing=-0.75\nSelfHealing.Rate=0.1", "");
    let (mut sim, _) = scene(&data);
    let visit = |sim: &mut Simulation, frame| visit_at(sim, 1, frame, &data);
    assert!(visit(&mut sim, 0).is_none());
    assert!(visit(&mut sim, 90).is_none());
    assert_eq!(shield(&sim).hp(), 25);
    let e = visit(&mut sim, 180).expect("exhaustion");
    assert_eq!(e.kind, EVENT_SHIELD_BROKEN);
    assert_eq!((e.other, e.subject, e.value, e.value2), (0, 1, 25, 0));
    assert_eq!(e.id, ShieldBreakReason::SelfDrain as i32);
    assert_eq!((shield(&sim).hp(), health(&sim)), (0, 200));
    assert!(visit(&mut sim, 270).is_none());

    let (mut sim, _) = scene(&data);
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .health
        .set_for_test(0);
    assert!(visit(&mut sim, 180).is_none());
    assert!(
        sim.substrate
            .entities
            .get(1)
            .unwrap()
            .seldom
            .shield
            .is_none()
    );
}

#[test]
fn state_digest_folds_type_case_and_keeps_paused_recovery() {
    use std::hash::{DefaultHasher, Hasher};
    let digest = |state: &ShieldState| {
        let mut h = DefaultHasher::new();
        state.hash_state(&mut h);
        h.finish()
    };
    let a = ShieldState::new("TestShield", 50, 100);
    let mut b = ShieldState::new("TESTSHIELD", 50, 100);
    assert_eq!(digest(&a), digest(&b));
    b.timers.self_healing.start(50, 20);
    b.timers.self_healing.pause(60);
    assert_ne!(digest(&a), digest(&b));
}

#[test]
fn respawn_caps_at_capacity_and_observers_can_see_a_second_break() {
    let data = rules(
        "Respawn=900\nRespawn.Rate=0.1\nRespawn.RestartInCombat=no",
        "",
    );
    let (mut sim, _) = scene(&data);
    sim.session.set_binary_frame_for_test(0);
    for frame in [0, 90] {
        sim.session.set_binary_frame_for_test(frame);
        assert!(visit_at(&mut sim, 1, frame, &data).is_none());
        assert_eq!(shield(&sim).hp(), 100);
        let events = observe_hit(&mut sim, &data, 100, RAD_NO_ATTACKER);
        check_break(&events, ShieldBreakReason::Damage, 100, 100, 0);
        assert_eq!((shield(&sim).hp(), health(&sim)), (0, 200));
    }
}
