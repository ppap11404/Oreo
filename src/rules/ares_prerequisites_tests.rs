//! Parser/load comparisons consume saved Ares 3.0 instruction executions.
//! Layer/lifetime/buffer checks are Rust regressions; they do not replay a
//! complete Ares scenario or the physical INI loader.

use crate::rules::ini_parser::IniFile;
use crate::rules::native_processing::{ProcessedRulesLayers, RulesLayerStack};
use crate::rules::prerequisite::{Prerequisite, PrerequisiteGroup};
use crate::rules::ruleset::RuleSet;
use serde_json::Value;

// Existing BuildingType slots supplied by the native harness, not values
// derived from this implementation.

const TYPE_RULES: &str = "\
[BuildingTypes]
0=A
1=B
2=COLLIDE
[VehicleTypes]
0=UNIT
[GenericPrerequisites]
custom=A,B
COLLIDE=B
[UNIT]
Prerequisite=custom,COLLIDE,POWER
";

#[test]
fn ordinary_handoff_and_save_retain_groups_but_scenario_reset_rebuilds_them() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let first = RulesLayerStack::new(IniFile::from_str(&format!(
        "[General]\nPrerequisitePower=A\n{TYPE_RULES}"
    )))
    .process()
    .unwrap();
    let (_, trace) = first.into_ini_and_native_type_construction_trace();
    let retained = RulesLayerStack::new(IniFile::empty())
        .process_with_fixed_art_and_registry_state(
            &IniFile::empty(),
            trace.into_registry_state_discarding_events(),
        )
        .unwrap();
    let saved = crate::util::save_codec::serialize(&retained).unwrap();
    let restored: ProcessedRulesLayers = crate::util::save_codec::deserialize(&saved).unwrap();
    restored.validate_saved_state().unwrap();
    let groups = restored.ares_prerequisites().unwrap();
    assert_eq!(groups.groups().len(), 8);
    assert_eq!(
        groups.group(6).unwrap().members(),
        [Prerequisite::Building(0), Prerequisite::Building(1)]
    );
    assert_eq!(
        groups.group(0).unwrap().members(),
        [Prerequisite::Building(0)]
    );
    assert_eq!(
        RuleSet::from_processed_rules(&restored)
            .unwrap()
            .simulation_config_hash(),
        RuleSet::from_processed_rules(&retained)
            .unwrap()
            .simulation_config_hash()
    );

    let (_, trace) = restored.into_ini_and_native_type_construction_trace();
    let reset = trace
        .into_registry_state_discarding_events()
        .destructive_reset();
    let reset = RulesLayerStack::new(IniFile::empty())
        .process_with_fixed_art_and_registry_state(&IniFile::empty(), reset)
        .unwrap();
    let groups = reset.ares_prerequisites().unwrap();
    assert_eq!(groups.groups().len(), PrerequisiteGroup::ALL.len());
    for (definition, native) in groups.groups().iter().zip(PrerequisiteGroup::ALL) {
        assert_eq!(definition.name(), native.token());
        assert!(definition.members().is_empty());
        assert!(definition.alternates().is_empty());
    }
}

#[test]
fn malformed_saved_prerequisites_are_rejected_before_projection() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    use crate::rules::error::RulesError;

    let processed = RulesLayerStack::new(IniFile::from_str(&format!(
        "[General]\nPrerequisiteCustomAlternate=UNIT\n{TYPE_RULES}"
    )))
    .process()
    .unwrap();
    let saved = serde_json::to_value(processed).unwrap();
    let restored: ProcessedRulesLayers = serde_json::from_value(saved.clone()).unwrap();
    restored.validate_saved_state().unwrap();
    RuleSet::from_processed_rules(&restored).unwrap();

    for (case, path, replacement) in [
        (
            "missing enabled catalog",
            "/ares_prerequisites",
            Value::Null,
        ),
        (
            "unit requires an unallocated custom group",
            "/families/Vehicle/0/prerequisite/0",
            serde_json::json!({ "GenericGroup": u32::MAX }),
        ),
        (
            "existing alternate ID has the wrong category",
            "/ares_prerequisites/groups/6/alternates/0/category",
            serde_json::json!("Aircraft"),
        ),
    ] {
        let mut corrupted = saved.clone();
        let registry = &mut corrupted["native_type_construction_trace"]["registry_state"];
        *registry
            .pointer_mut(path)
            .expect("fixture reaches retained prerequisite state") = replacement;
        let restored: ProcessedRulesLayers = serde_json::from_value(corrupted).unwrap();
        assert!(
            matches!(
                restored.validate_saved_state(),
                Err(RulesError::InvalidSavedState(_))
            ),
            "{case} must fail retained-state validation"
        );
        assert!(
            matches!(
                RuleSet::from_processed_rules(&restored),
                Err(RulesError::InvalidSavedState(_))
            ),
            "{case} must fail before creating a RuleSet projection"
        );
    }
}
