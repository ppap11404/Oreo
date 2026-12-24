use super::*;
use crate::rules::ini_parser::IniFile;
use crate::sim::game_entity::GameEntity;

// The stock pulse these executions record; Ares 3.0 hooks 0x70BE80
// (1004B2F0) and 0x6FA743 (1004B820) replace it with GetSelfHealAmount
// (10044E80), which caps at Strength and never faults
// (`ares_self_heal_tests`).

// The stock pulse these executions record; Ares 3.0 hooks 0x70BE80
// (1004B2F0) and 0x6FA743 (1004B820) replace it with GetSelfHealAmount
// (10044E80), which caps at Strength and never faults
// (`ares_self_heal_tests`).
// The stock pulse these executions record; Ares 3.0 hooks 0x70BE80
// (1004B2F0) and 0x6FA743 (1004B820) replace it with GetSelfHealAmount
// (10044E80), which caps at Strength and never faults
// (`ares_self_heal_tests`).
#[test]
fn building_damage_fire_runs_before_yellow_crossing_selfheal() {
    let mut rules = RuleSet::from_ini(&IniFile::from_str(
        "[BuildingTypes]\n0=B\n[B]\nStrength=100\nSelfHealing=yes\n[General]\nRepairRate=1\n[AudioVisual]\nConditionYellow=50%\n"
    )).unwrap();
    rules.general.repair_rate_minutes = 1.0;
    let mut sim = Simulation::new();
    let id = sim.substrate.allocate_stable_id();
    let mut building = GameEntity::test_default_of_category(
        id,
        "B",
        "A",
        2,
        2,
        crate::map::entities::EntityCategory::Structure,
    );
    building.set_type_ref_for_test(sim.interner.intern("B"));
    building.set_owner_for_test(sim.interner.intern("A"));
    building.health.set_for_test(50);
    sim.substrate.entities.insert(building);
    sim.reveal(id);
    sim.session.set_binary_frame_for_test(900);
    sim.object_ai_stage(Some(&rules));
    let building = sim.entities().get(id).unwrap();
    assert_eq!(building.health.current(), 51);
    assert!(
        building.damage_fires.is_active(),
        "43FC39 precedes6FA756 INC"
    );
    sim.session.set_binary_frame_for_test(901);
    sim.object_ai_stage(Some(&rules));
    assert!(!sim.entities().get(id).unwrap().damage_fires.is_active());
}
