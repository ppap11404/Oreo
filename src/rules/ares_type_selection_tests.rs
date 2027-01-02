//! Installed Ares1003EC3C..7C,1002AC23..35 and1003DB30.
use crate::rules::{
    ini_parser::IniFile,
    native_processing::{NativeRulesRegistryState, RulesLayerKind, RulesLayerStack},
    object_type::ObjectCategory,
    ruleset::RuleSet,
};

fn key<'a>(rules: &'a RuleSet, name: &'a str) -> &'a str {
    rules.type_selection_key(ObjectCategory::Infantry, name)
}

#[test]
fn type_selection_group_readers_retain_layers_and_saved_registry() {
    for ares_way in [false, true] {
        let _ares = crate::rules::ares_switch::read_ares_way(ares_way);
        let root = IniFile::from_str(
            "[InfantryTypes]\n0=ALPHA\n1=BETA\n2=RESET\n3=LONG\n\
         [General]\nTypeSelectUseDeploy=no\n\
         [ALPHA]\nGroupAs=COMMON\n[BETA]\nGroupAs=common\n\
         [RESET]\nGroupAs=old\n[LONG]\nGroupAs=ABCDEFGHIJKLMNOPQRSTUVWXYZabcdeTAIL\n",
        );
        let default_rules = RuleSet::from_ini(&IniFile::empty()).unwrap();
        assert!(default_rules.type_select_uses_deploy());
        let mut layers = RulesLayerStack::new(root);
        layers.push(
            RulesLayerKind::Scenario,
            IniFile::from_str(
                "[General]\nTypeSelectUseDeploy=invalid\n\
             [ALPHA]\nGroupAs=\n[RESET]\nGroupAs=<NoNe>\n",
            ),
        );
        let processed = layers.process().unwrap();
        let rules = RuleSet::from_processed_rules(&processed).unwrap();
        if ares_way {
            assert!(!rules.type_select_uses_deploy());
            assert_eq!(key(&rules, "ALPHA"), "COMMON");
            assert_eq!(key(&rules, "BETA"), "common");
            assert_eq!(key(&rules, "LONG"), "ABCDEFGHIJKLMNOPQRSTUVWXYZabcde");
        } else {
            assert!(rules.type_select_uses_deploy());
            assert_eq!(key(&rules, "ALPHA"), "ALPHA");
            assert_eq!(key(&rules, "LONG"), "LONG");
        }
        assert_eq!(key(&rules, "RESET"), "RESET");
        let saved = serde_json::to_vec(processed.native_registry_state()).unwrap();
        let restored: NativeRulesRegistryState = serde_json::from_slice(&saved).unwrap();
        let next = RulesLayerStack::new(IniFile::empty())
            .process_with_fixed_art_and_registry_state(&IniFile::empty(), restored)
            .unwrap();
        let next = RuleSet::from_processed_rules(&next).unwrap();
        assert_eq!(key(&next, "ALPHA"), key(&rules, "ALPHA"));
        assert_eq!(
            next.type_select_uses_deploy(),
            rules.type_select_uses_deploy()
        );
    }
}

#[test]
fn independent_group_and_record_limits_do_not_install_unrelated_readers() {
    use crate::rules::capability::Capability;

    let _ordinary = crate::rules::ares_switch::read_ares_way(false);
    for (group, limit) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut layers = RulesLayerStack::new(IniFile::from_str(
            "[InfantryTypes]\n0=ALPHA\n1=BETA\n[ALPHA]\nGroupAs=SHARED\n[BETA]\nGroupAs=shared\n\
             [Warheads]\n0=AREA\n[AREA]\nCellSpread.MaxAffect=2\n",
        ));
        let original = RuleSet::from_processed_rules(&layers.process().unwrap()).unwrap();
        assert!(!original.ares());
        assert!(!original.allows(Capability::CombatAreaDamageMaxAffect));
        assert!(!original.allows(Capability::GameplayUiTypeSelectionGroup));
        assert_eq!(key(&original, "ALPHA"), "ALPHA");

        // The definitions preceded the layer that opted into using them.
        layers.push(RulesLayerKind::Scenario, IniFile::from_str(&format!(
            "[Capabilities]\ngameplay.ui.type_selection_group={group}\ncombat.area_damage.max_affect={limit}\n"
        )));
        let rules = RuleSet::from_processed_rules(&layers.process().unwrap()).unwrap();
        assert!(!rules.ares());
        assert!(!rules.reads_ares_way());
        assert_eq!(rules.allows(Capability::CombatAreaDamageMaxAffect), limit);
        assert_eq!(
            rules.allows(Capability::GameplayUiTypeSelectionGroup),
            group
        );
        let area = rules.warhead("AREA").unwrap();
        assert!(area.ares_rules().is_none());
        assert_eq!(area.cell_spread_max_affect, Some(2));
        assert_eq!(key(&rules, "ALPHA"), if group { "SHARED" } else { "ALPHA" });
        assert_eq!(
            key(&rules, "ALPHA").eq_ignore_ascii_case(key(&rules, "BETA")),
            group
        );
    }
}

#[test]
fn independent_groups_follow_layer_retention_clear_and_explicit_disable() {
    for enhanced in [false, true] {
        let _mode = crate::rules::ares_switch::read_ares_way(enhanced);
        let mut layers = RulesLayerStack::new(IniFile::from_str(
            "[InfantryTypes]\n0=ALPHA\n1=BETA\n[ALPHA]\nGroupAs=PLAN\n[BETA]\nGroupAs=PLAN\n\
             [Capabilities]\ngameplay.ui.type_selection_group=yes\n",
        ));
        layers.push(
            RulesLayerKind::GameMode,
            IniFile::from_str("[ALPHA]\nGroupAs=<none>\n[BETA]\nStrength=20\n"),
        );
        let rules = RuleSet::from_processed_rules(&layers.process().unwrap()).unwrap();
        assert_eq!(key(&rules, "ALPHA"), "ALPHA");
        assert_eq!(key(&rules, "BETA"), "PLAN");
        layers.push(
            RulesLayerKind::Scenario,
            IniFile::from_str("[Capabilities]\ngameplay.ui.type_selection_group=no\n"),
        );
        let rules = RuleSet::from_processed_rules(&layers.process().unwrap()).unwrap();
        assert_eq!(key(&rules, "BETA"), "BETA");
    }
}
