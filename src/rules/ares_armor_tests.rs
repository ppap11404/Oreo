//! Native inputs/results are consumed at the fixture boundary; the production
//! RulesLayerStack owns all registrations, binding, layering and projections.

use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;

use crate::rules::native_processing::ProcessedRulesLayers;
use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
fn continue_process(processed: ProcessedRulesLayers, pass: IniFile) -> ProcessedRulesLayers {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let (_, trace) = processed.into_ini_and_native_type_construction_trace();
    RulesLayerStack::new(pass)
        .process_with_fixed_art_and_registry_state(
            &IniFile::empty(),
            trace.into_registry_state_discarding_events(),
        )
        .unwrap()
}

#[test]
fn retained_binding_changes_hash_even_when_current_source_and_catalog_match() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let mut unknown_first = RulesLayerStack::new(IniFile::from_str(
        "[VehicleTypes]\n0=TARGET\n[TARGET]\nArmor=future\n",
    ));
    unknown_first.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[ArmorTypes]\nfuture=steel\n[TARGET]\nStrength=100\n"),
    );
    let unknown = continue_process(unknown_first.process().unwrap(), IniFile::empty());
    let mut known_first = RulesLayerStack::new(IniFile::from_str(
        "[ArmorTypes]\nfuture=steel\n[VehicleTypes]\n0=TARGET\n[TARGET]\nArmor=future\n",
    ));
    known_first.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[TARGET]\nStrength=100\n"),
    );
    let known = continue_process(known_first.process().unwrap(), IniFile::empty());
    let unknown = RuleSet::from_processed_rules(&unknown).unwrap();
    let known = RuleSet::from_processed_rules(&known).unwrap();
    assert_eq!(unknown.source_ini_hash(), known.source_ini_hash());
    assert_ne!(
        unknown.object("TARGET").unwrap().armor_id(),
        known.object("TARGET").unwrap().armor_id()
    );
    assert_ne!(
        unknown.simulation_config_hash(),
        known.simulation_config_hash()
    );
}
