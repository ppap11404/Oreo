//! Saved Ares instructions supply bool/default/layer outcomes. Production
//! Rules processing owns type allocation, retention and the typed projection.

use crate::rules::ini_parser::IniFile;
use crate::rules::native_processing::RulesLayerStack;
use crate::rules::ruleset::RuleSet;
use crate::util::save_codec;

#[test]
fn ares_no_manual_fire_registry_save_retains_policy_and_configuration_identity() {
    for ares_way in [false, true] {
        let _ares = crate::rules::ares_switch::read_ares_way(ares_way);
        let continue_policy = |setting| {
            let initial = RulesLayerStack::new(IniFile::from_str(&format!(
                "[VehicleTypes]\n0=CONTROL\n[CONTROL]\nNoManualFire={setting}\n"
            )))
            .process()
            .unwrap();
            let (_, trace) = initial.into_ini_and_native_type_construction_trace();
            let registry = trace.into_registry_state_discarding_events();
            let registry =
                save_codec::deserialize(&save_codec::serialize(&registry).unwrap()).unwrap();
            let resumed = RulesLayerStack::new(IniFile::from_str(
                "[VehicleTypes]\n0=CONTROL\n[CONTROL]\nNoManualFire=invalid\n",
            ))
            .process_with_fixed_art_and_registry_state(&IniFile::empty(), registry)
            .unwrap();
            RuleSet::from_processed_rules(&resumed).unwrap()
        };
        let enabled = continue_policy("yes");
        let disabled = continue_policy("no");
        assert_eq!(
            enabled.object("CONTROL").unwrap().no_manual_fire(),
            ares_way,
        );
        assert!(!disabled.object("CONTROL").unwrap().no_manual_fire());
        assert_eq!(
            enabled.simulation_config_hash() != disabled.simulation_config_hash(),
            ares_way,
            "identical current source stacks must retain effective policy identity",
        );
    }
}
