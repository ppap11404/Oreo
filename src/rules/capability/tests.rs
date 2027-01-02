use super::*;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;

fn rules(text: &str) -> RuleSet {
    RuleSet::from_ini(&IniFile::from_str(text)).expect("typed definitions")
}

fn digest(p: &Policies) -> u64 {
    let mut h = crate::util::state_hasher::StateHasher::new();
    p.hash_gameplay(&mut h);
    h.finish()
}

#[test]
fn stable_identifiers_round_trip_in_catalog_order_without_numeric_ids() {
    let catalog = catalog();
    let rows = catalog.as_array().unwrap();
    let mut previous = "";
    assert_eq!(rows.len(), Capability::iter().len());
    for (row, k) in rows.iter().zip(Capability::iter()) {
        assert!(
            previous < k.id(),
            "catalog must be sorted and unique {}",
            k.id()
        );
        previous = k.id();
        assert_eq!(row["id"], k.id());
        assert_eq!(row["version"], SCHEMA_VERSION);
        assert!(!row["summary"].as_str().unwrap().is_empty());
        assert_eq!(Capability::parse(&k.id().to_ascii_uppercase()), Some(k));
        let value = serde_json::to_value(k).unwrap();
        assert_eq!(value, k.id());
        assert_eq!(serde_json::from_value::<Capability>(value).unwrap(), k);
        let has_switch = row["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|field| field["section"] == import::CAPABILITIES_SECTION);
        assert_eq!(has_switch, k.configurable());
    }
    assert_eq!(Capability::parse("combat.unknown_future_action"), None);
    assert!(serde_json::from_value::<Capability>(json!(1)).is_err());
}

#[test]
fn independently_compiled_policy_bits_do_not_alias_across_word_boundaries() {
    let mut mask = Mask::default();
    for k in Capability::iter() {
        mask.set(k, true);
        for other in Capability::iter() {
            assert_eq!(mask.test(other), k == other);
        }
        mask.set(k, false);
    }
}

#[test]
fn independent_fire_policies_compose_and_presets_do_not_override_them() {
    for a in [false, true] {
        for b in [false, true] {
            let mut rules = rules(&format!(
                "[Capabilities]\ncombat.burst.retain_on_clear={a}\ncombat.fire.crashing={b}\n"
            ));
            let assert_policies = |rules: &RuleSet| {
                assert_eq!(rules.allows(Capability::CombatBurstRetainOnClear), a);
                assert_eq!(rules.allows(Capability::CombatFireCrashing), b);
            };
            assert_policies(&rules);
            rules.set_npatch_for_test(false);
            assert_policies(&rules);
            rules.set_npatch_for_test(true);
            assert_policies(&rules);
        }
    }
}

#[test]
fn effective_policy_digest_ignores_presentation_and_unused_override_history() {
    let r = rules("");
    let visual = Capability::PresentationAssetsBeamMuzzle;
    let play = Capability::CombatShield;
    let p = Policies::compile(&r, &[]);
    let v = Policies::compile(&r, &[(visual, !p.allows(visual))]);
    assert_ne!(p.allows(visual), v.allows(visual));
    assert_eq!(digest(&p), digest(&v));
    assert_eq!(
        digest(&p),
        digest(&Policies::compile(&r, &[(play, p.allows(play))]))
    );
    assert_ne!(
        digest(&p),
        digest(&Policies::compile(&r, &[(play, !p.allows(play))]))
    );
}

#[test]
fn object_creation_model_admission_and_command_gates_affect_the_policy_digest() {
    let original = Policies::compile(&rules(""), &[]);
    let catalog = catalog();
    for key in [
        Capability::PresentationAssetsWake,
        Capability::PresentationAssetsVoxelTurretSlots,
        Capability::GameplayUiActionCursors,
        Capability::GameplayUiInfiltrationCursors,
        Capability::GameplayUiSuperweaponCursors,
        Capability::GameplayUiSuperweaponStatus,
    ] {
        assert!(key.authoritative(), "{}", key.id());
        assert!(!key.configurable(), "{}", key.id());
        let row = catalog
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == key.id())
            .unwrap();
        assert_eq!(row["authoritative"], true, "{}", key.id());
        assert_eq!(row["access"], "read-only", "{}", key.id());
        assert_eq!(row["phases"], json!(["load", "simulation"]), "{}", key.id());

        // Read-only preset bits cannot be toggled by a map. Isolate each bit
        // here so unrelated changes made by a preset cannot mask an omission.
        let mut enabled = original.clone();
        enabled.enabled.set(key, !original.allows(key));
        assert_ne!(digest(&enabled), digest(&original), "enabled {}", key.id());
        let mut defined = original.clone();
        defined.defined.set(key, !original.defines(key));
        assert_ne!(digest(&defined), digest(&original), "defined {}", key.id());
    }
}

#[test]
fn local_appearance_and_voice_choices_stay_out_of_the_policy_digest() {
    let original = Policies::compile(&rules(""), &[]);
    for key in [
        Capability::GameplayUiEnemyTooltip,
        Capability::PresentationAssetsTooltipColor,
        Capability::PresentationAssetsBeamColor,
        Capability::PresentationAssetsLaserTracking,
        Capability::PresentationAssetsHealthBarVisibility,
        Capability::PresentationAssetsAlphaShape,
        Capability::PresentationAudioAttackVoice,
    ] {
        assert!(!key.authoritative(), "{}", key.id());
        let mut changed = original.clone();
        changed.enabled.set(key, !original.allows(key));
        changed.defined.set(key, !original.defines(key));
        assert_eq!(digest(&changed), digest(&original), "{}", key.id());
    }
}

#[test]
fn toggling_shield_absorption_keeps_the_imported_definition() {
    let on = rules("[ShieldTypes]\n0=Barrier\n[Barrier]\nShield.Capacity=100\n");
    let off = rules(
        "[ShieldTypes]\n0=Barrier\n[Barrier]\nShield.Capacity=100\n[Capabilities]\ncombat.shield=no\n",
    );
    assert_eq!(on.shield_type("Barrier").unwrap().strength(), 100);
    assert!(off.shield_type("Barrier").is_none());
    assert_eq!(off.shield_types.entry("Barrier").unwrap().strength(), 100);
}

#[test]
fn explicit_deploy_selection_wins_over_the_imported_default_in_both_modes() {
    for enhanced in [false, true] {
        let _guard = crate::rules::ares_switch::read_ares_way(enhanced);
        for exclude in [false, true] {
            let mut r = rules(&format!(
                "[General]\nTypeSelectUseDeploy={exclude}\n[Capabilities]\ngameplay.ui.exclude_deploy_counterpart={exclude}\n"
            ));
            for fixes in [false, true] {
                r.set_npatch_fixes_for_test(fixes);
                assert_eq!(r.type_select_uses_deploy(), !exclude);
            }
        }
    }
}
