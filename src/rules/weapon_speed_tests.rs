//! Original speed readers and Process chronology through the production owner.
use super::*;
use crate::rules::ruleset::RuleSet;
#[test]
fn type_reset_keeps_rules_gravity_but_discards_weapon_values() {
    let processed = RulesLayerStack::new(IniFile::from_str(
        "[VehicleTypes]\n0=UNIT\n[UNIT]\nPrimary=GUN\n[GUN]\nSpeed=40\n[AudioVisual]\nGravity=12\n",
    ))
    .process()
    .unwrap();
    let (_, trace) = processed.into_ini_and_native_type_construction_trace();
    let reset = trace
        .into_registry_state_discarding_events()
        .destructive_reset();
    assert_eq!(reset.rules_gravity, 12);
    assert!(reset.families.is_empty());
    let processed = RulesLayerStack::new(IniFile::empty())
        .process_with_fixed_art_and_registry_state(&IniFile::empty(), reset)
        .unwrap();
    assert_eq!(
        RuleSet::from_processed_rules(&processed)
            .unwrap()
            .general
            .gravity,
        12
    );
}
