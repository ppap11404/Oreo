//! Execute106 controls and the shared current-type state used downstream.
use super::*;
use crate::rules::ini_parser::IniFile;
use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
use crate::rules::object_type::ObjectCategory;
use crate::rules::ruleset::RuleSet;
use serde_json::Value;

fn number(value: &Value) -> i32 {
    i32::try_from(value.as_i64().unwrap()).unwrap()
}

fn category(value: &Value) -> ObjectCategory {
    match value.as_str().unwrap() {
        "Vehicle" => ObjectCategory::Vehicle,
        "Infantry" => ObjectCategory::Infantry,
        "Aircraft" => ObjectCategory::Aircraft,
        "Building" => ObjectCategory::Building,
        other => panic!("unrecognized original fixture category {other}"),
    }
}

fn registry(category: ObjectCategory) -> &'static str {
    match category {
        ObjectCategory::Vehicle => "VehicleTypes",
        ObjectCategory::Infantry => "InfantryTypes",
        ObjectCategory::Aircraft => "AircraftTypes",
        ObjectCategory::Building => "BuildingTypes",
    }
}

fn rules_for_types(types: &[Value]) -> RuleSet {
    let mut layers = RulesLayerStack::new(IniFile::empty());
    // One first allocation per pass retains the native control's global
    // constructor order, including lazy/cross-category equal IDs.
    for ty in types {
        let id = ty["id"].as_str().unwrap();
        layers.push(
            RulesLayerKind::Scenario,
            IniFile::from_str(&format!(
                "[{}]\n0={id}\n[{id}]\nTechLevel={}\n",
                registry(category(&ty["category"])),
                number(&ty["tech_level"])
            )),
        );
    }
    RuleSet::from_rules_layers(&layers).unwrap()
}

#[test]
fn type_tech_level_snapshot_rejects_an_unresolved_constructor_identity() {
    let rules = rules_for_types(&[]);
    let mut sim = Simulation::with_seed(0);
    let object = crate::rules::object_type::ObjectType::from_ini_section(
        "MissingNativeType",
        &crate::rules::ini_parser::IniSection::new("MissingNativeType".to_string()),
        ObjectCategory::Vehicle,
    );
    sim.supply_object_tech_level_for_test(&object, 1);
    let saved = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "TechLevel", 0);
    let restored = crate::sim::snapshot::GameSnapshot::load(&saved)
        .unwrap()
        .sim;
    assert!(matches!(
        restored.validate_type_tech_levels(&rules),
        Err(crate::sim::snapshot::SnapshotRestoreError::InvalidTypeTechLevels { .. })
    ));
}
