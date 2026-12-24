//! Original constructor/reader/layer outputs through the production owner.
use crate::rules::{
    ini_parser::IniFile,
    native_processing::RulesLayerStack,
    ruleset::RuleSet,
};
#[test]
fn recoil_retained_configuration_participates_in_restore_fingerprint() {
    let mut rules = Vec::new();
    for earlier in [
        "[BuildingTypes]\n0=GTGCAN\n[GTGCAN]\nTurretRecoil=yes\nBarrelTravel=8\n",
        "[BuildingTypes]\n0=GTGCAN\n",
    ] {
        let processed = RulesLayerStack::new(IniFile::from_str(earlier))
            .process()
            .unwrap();
        let (_, trace) = processed.into_ini_and_native_type_construction_trace();
        let processed = RulesLayerStack::new(IniFile::empty())
            .process_with_fixed_art_and_registry_state(
                &IniFile::empty(),
                trace.into_registry_state_discarding_events(),
            )
            .unwrap();
        rules.push(RuleSet::from_processed_rules(&processed).unwrap());
    }
    assert_eq!(rules[0].source_ini_hash(), rules[1].source_ini_hash());
    assert_ne!(
        rules[0].simulation_config_hash(),
        rules[1].simulation_config_hash()
    );
}
