//! Production Rules reader regressions for installed Ares FactoryOwners.
//! Reader/constructor/phase expectations currently rest on instructions
//! 1003CB1D,1003DEC0,1003E973,1003FAE0,1003C310,1001BA90, not executed
//! FactoryOwners list goldens. This does not claim full production/save parity.
//! Shared Country Find below separately consumes the existing executed
//! ares_country_veterancy parent_find controls; qualification suffix execution
//! is retained in tools/rules_oracle/ares_factory_owners.{json,md}.

use super::*;
use crate::rules::ruleset::{CountryIdx, RuleSet};
use crate::util::save_codec;

#[test]
fn factory_state_save_restore_hash_validation_and_reset_preserve_one_owner() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let initial = RulesLayerStack::new(IniFile::from_str(
        "[Countries]\n0=A\n1=B\n[BuildingTypes]\n0=CONTROL\n[CONTROL]\n\
         FactoryOwners=A,A,B\nFactoryOwners.Forbidden=B\n\
         BuiltAt=CONTROL,CONTROL\nFactory.ExplicitOnly=yes\n\
         FactoryOwners.Permanent=yes\nFactoryOwners.HasAllPlans=yes\n",
    ))
    .process()
    .unwrap();
    let bytes = save_codec::serialize(&initial).unwrap();
    let restored: ProcessedRulesLayers = save_codec::deserialize(&bytes).unwrap();
    let rules = RuleSet::from_processed_rules(&restored).unwrap();
    assert_eq!(
        rules.object("CONTROL").unwrap().factory_owners(),
        &[CountryIdx(0), CountryIdx(0), CountryIdx(1)]
    );
    assert_eq!(rules.object("CONTROL").unwrap().built_at(), &[0, 0]);
    assert!(rules.object("CONTROL").unwrap().factory_explicit_only());
    let mut altered = serde_json::to_value(&restored).unwrap();
    let state = &mut altered["native_type_construction_trace"]["registry_state"]["families"]["Building"]
        [0]["factory_owners"];
    state["phase"] = 3.into();
    let altered: ProcessedRulesLayers = serde_json::from_value(altered).unwrap();
    let other = RuleSet::from_processed_rules(&altered).unwrap();
    assert_ne!(
        rules.simulation_config_hash(),
        other.simulation_config_hash(),
        "phase changes future read admission"
    );
    let mut bad = serde_json::to_value(&restored).unwrap();
    bad["native_type_construction_trace"]["registry_state"]["families"]["Building"][0]["factory_owners"]
        ["allowed"] = serde_json::json!([2]);
    let bad: ProcessedRulesLayers = serde_json::from_value(bad).unwrap();
    assert!(RuleSet::from_processed_rules(&bad).is_err());
    let mut bad = serde_json::to_value(&restored).unwrap();
    bad["native_type_construction_trace"]["registry_state"]["families"]["Building"][0]["factory_owners"]
        ["built_at"] = serde_json::json!([-1]);
    let bad: ProcessedRulesLayers = serde_json::from_value(bad).unwrap();
    assert!(RuleSet::from_processed_rules(&bad).is_err());

    let (_, trace) = restored.into_ini_and_native_type_construction_trace();
    let reset = RulesLayerStack::new(IniFile::from_str(
        "[Countries]\n0=A\n[BuildingTypes]\n0=CONTROL\n[CONTROL]\nStrength=100\n",
    ))
    .process_with_fixed_art_and_registry_state(
        &IniFile::empty(),
        trace
            .into_registry_state_discarding_events()
            .destructive_reset(),
    )
    .unwrap();
    let reset = RuleSet::from_processed_rules(&reset).unwrap();
    let object = reset.object("CONTROL").unwrap();
    assert!(object.factory_owners().is_empty());
    assert!(object.forbidden_factory_owners().is_empty());
    assert!(!object.factory_owners_permanent());
    assert!(!object.factory_has_all_plans());
    assert!(object.built_at().is_empty());
    assert!(!object.factory_explicit_only());
}

#[test]
fn global_controls_process_save_and_hash_retain_flag_prefix_and_reader_phase() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let initial = RulesLayerStack::new(IniFile::from_str(
        "[GlobalControls]\nAllowBypassBuildLimit=yes,yes,yes\n",
    ))
    .process()
    .unwrap();
    let (_, trace) = initial.into_ini_and_native_type_construction_trace();
    let continued = RulesLayerStack::new(IniFile::from_str(
        "[GlobalControls]\nAllowBypassBuildLimit=no,bad,yes\n",
    ))
    .process_with_fixed_art_and_registry_state(
        &IniFile::empty(),
        trace.into_registry_state_discarding_events(),
    )
    .unwrap();
    let bytes = save_codec::serialize(&continued).unwrap();
    let restored: ProcessedRulesLayers = save_codec::deserialize(&bytes).unwrap();
    let rules = RuleSet::from_processed_rules(&restored).unwrap();
    assert!(rules.ares_ai_bypasses_build_limit(0));
    assert!(rules.ares_ai_bypasses_build_limit(1));
    assert!(!rules.ares_ai_bypasses_build_limit(2));
    let mut altered = serde_json::to_value(&restored).unwrap();
    altered["native_type_construction_trace"]["registry_state"]["ares_global_controls"]["phase"] =
        3.into();
    let altered: ProcessedRulesLayers = serde_json::from_value(altered).unwrap();
    assert_ne!(
        rules.simulation_config_hash(),
        RuleSet::from_processed_rules(&altered)
            .unwrap()
            .simulation_config_hash()
    );
    let (_, trace) = altered.into_ini_and_native_type_construction_trace();
    let skipped = RulesLayerStack::new(IniFile::from_str(
        "[GlobalControls]\nAllowBypassBuildLimit=no,no,yes\n",
    ))
    .process_with_fixed_art_and_registry_state(
        &IniFile::empty(),
        trace.into_registry_state_discarding_events(),
    )
    .unwrap();
    assert_eq!(
        skipped.ares_global_controls().allow_bypass_build_limit,
        [true, true, false]
    );
    let (_, trace) = restored.into_ini_and_native_type_construction_trace();
    let type_reset = trace
        .into_registry_state_discarding_events()
        .destructive_reset();
    assert_eq!(
        type_reset.ares_global_controls.allow_bypass_build_limit,
        [true, true, false]
    );
    assert_eq!(type_reset.ares_global_controls.phase, 2);
    let retained = RulesLayerStack::new(IniFile::empty())
        .process_with_fixed_art_and_registry_state(&IniFile::empty(), type_reset)
        .unwrap();
    assert_eq!(
        retained.ares_global_controls().allow_bypass_build_limit,
        [true, true, false]
    );
    let (_, trace) = retained.into_ini_and_native_type_construction_trace();
    let mut cleared = trace.into_registry_state_discarding_events();
    cleared.clear_scenario_global_controls();
    assert_eq!(
        cleared.ares_global_controls,
        AresGlobalControls::default(),
        "actual ScenarioClear reconstructs RulesExt separately from TypeReset"
    );
}
