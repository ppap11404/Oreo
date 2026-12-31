use super::*;
use crate::rules::ini_parser::directives::{DirectiveOptions, process_directives};
use crate::rules::native_processing::{
    ExtRulesHook, ExtRulesLayer, NativeRulesRegistryState, ProcessedRulesLayers, RulesLayerKind,
    RulesLayerStack, RulesProcessContext,
};
use crate::rules::ruleset::RuleSet;
use serde_json::json;

const ROOT: &str = "[ShieldTypes]\n0=Barrier\n[Barrier]\n";

fn capacity(processed: &ProcessedRulesLayers) -> i32 {
    processed
        .shield_types()
        .unwrap()
        .entry("Barrier")
        .unwrap()
        .strength()
}

fn declared(body: &str) -> IniFile {
    IniFile::from_str(&format!("{ROOT}{body}\n"))
}

#[test]
fn equivalent_capacity_inputs_compile_once_and_keep_all_sources_for_inspection() {
    for body in [
        "Shield.Capacity=100",
        "Strength=100",
        "Strength=0100\nShield.Capacity=100",
        "Shield.Capacity=100\nStrength=100\nStrength=100",
    ] {
        let ini = declared(body);
        let result = inspect_ini_layers(&[("rules.ini", &ini)]);
        assert_eq!(result["valid"], true, "{result}");
        let all = result["definitions"].as_array().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0]["id"], "combat.shield");
        assert_eq!(all[0]["field"], SHIELD_CAPACITY);
        assert_eq!(all[0]["value"], 100);
        assert_eq!(
            all[0]["sources"].as_array().unwrap().len(),
            body.lines().count()
        );
        assert_eq!(capacity(&RulesLayerStack::new(ini).process().unwrap()), 100);
    }
}

#[test]
fn same_layer_repetitions_are_checked_before_either_native_reader_discards_them() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        for first in ["Strength", "Shield.Capacity"] {
            let ini = declared(&format!("{first}=100\n\n; comment\nShield.Capacity=150"));
            let result = inspect_ini_layers(&[("mod/armor.ini", &ini)]);
            assert_eq!(result["valid"], false);
            let diagnostic = &result["diagnostics"][0];
            assert_eq!(diagnostic["id"], "combat.shield");
            assert_eq!(diagnostic["code"], "same-layer-conflict");
            assert_eq!(
                diagnostic["sources"],
                json!([
                    {"path":"mod/armor.ini","section":"Barrier","field":first,"value":"100","line":4},
                    {"path":"mod/armor.ini","section":"Barrier","field":"Shield.Capacity","value":"150","line":7},
                ])
            );
            let error = RulesLayerStack::new(ini).process().unwrap_err().to_string();
            assert!(
                error.contains(&format!("rules:4 [Barrier] {first}=100")),
                "{error}"
            );
            assert!(
                error.contains("rules:7 [Barrier] Shield.Capacity=150"),
                "{error}"
            );
        }
    }
}

#[test]
fn reject_empty_negative_partial_and_overflow_but_keep_zero_and_i32_max() {
    for field in ["Strength", "Shield.Capacity"] {
        for value in [
            "",
            "-25",
            "10hp",
            "0x10",
            "1.5",
            "2147483648",
            "999999999999999999999999",
        ] {
            let ini = declared(&format!("{field}={value}"));
            let result = inspect_ini_layers(&[("invalid.ini", &ini)]);
            assert_eq!(
                result["diagnostics"][0]["code"], "invalid-value",
                "{result}"
            );
            assert_eq!(result["diagnostics"][0]["sources"][0]["value"], value);
            assert!(RulesLayerStack::new(ini).process().is_err());
        }
        for value in [0, i32::MAX] {
            let ini = declared(&format!("{field}={value}"));
            assert_eq!(
                capacity(&RulesLayerStack::new(ini).process().unwrap()),
                value
            );
        }
    }
}

#[test]
fn scope_is_the_registered_catalog_as_of_each_pass() {
    let first = "[Tank]\nStrength=-25\nShield.Capacity=wrong\n[Barrier]\nStrength=500\n";
    let late = "[ShieldTypes]\n0=Barrier\n[Barrier]\nArmor=none\n";
    let result = inspect_layers(&[("rules.ini", first), ("mode.ini", late)]);
    assert_eq!(result["valid"], true);
    assert_eq!(result["definitions"], json!([]));
    let mut stack = RulesLayerStack::new(IniFile::from_str(first));
    stack.push(RulesLayerKind::GameMode, IniFile::from_str(late));
    assert_eq!(capacity(&stack.process().unwrap()), SHIELD_CAPACITY_DEFAULT);
    stack.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[Barrier]\nStrength=17\n"),
    );
    assert_eq!(capacity(&stack.process().unwrap()), 17);
}

#[test]
fn ordered_overlays_replace_in_both_directions_and_preserve_scope() {
    let first = declared("Strength=10\n[Capabilities]\ncombat.shield=no");
    let mode =
        IniFile::from_str("[Barrier]\nShield.Capacity=20\n[Capabilities]\ncombat.shield=yes\n");
    let map = IniFile::from_str("[Barrier]\nStrength=30\n");
    let result = inspect_ini_layers(&[
        ("rules.ini", &first),
        ("mode.ini", &mode),
        ("battle.map", &map),
    ]);
    let definition = result["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["field"] == SHIELD_CAPACITY)
        .unwrap();
    assert_eq!(definition["value"], 30);
    assert_eq!(definition["sources"][0]["path"], "rules.ini");
    assert_eq!(definition["sources"][1]["path"], "mode.ini");
    assert_eq!(definition["sources"][2]["path"], "battle.map");
    let mut stack = RulesLayerStack::new(first);
    stack.push(RulesLayerKind::GameMode, mode);
    stack.push(RulesLayerKind::Scenario, map);
    let projection = stack.process().unwrap();
    assert_eq!(capacity(&projection), 30);
    assert_eq!(
        projection.capability_overrides(),
        &[(Capability::CombatShield, true)]
    );
}

#[test]
fn a_rejected_pass_cannot_publish_a_winner_or_register_names_for_the_map() {
    let root =
        format!("{ROOT}Strength=10\nShield.Capacity=20\n[Capabilities]\ncombat.shield=yes\n");
    let map = "[Barrier]\nStrength=50\n[Capabilities]\nunknown.from.map=yes\n";
    let parsed_root = IniFile::from_bytes(root.as_bytes()).unwrap();
    let parsed_map = IniFile::from_bytes(map.as_bytes()).unwrap();
    let report = inspect_layers(&[("root.ini", &root), ("scene.map", map)]);
    assert_eq!(
        report,
        inspect_ini_layers(&[("root.ini", &parsed_root), ("scene.map", &parsed_map)])
    );
    assert_eq!(report["valid"], false, "{report}");
    assert_eq!(report["definitions"], json!([]));
    assert_eq!(report["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(report["diagnostics"][0]["code"], "same-layer-conflict");
    assert_eq!(report["diagnostics"][0]["sources"][0]["path"], "root.ini");
    let mut stack = RulesLayerStack::new(parsed_root);
    stack.push(RulesLayerKind::Scenario, parsed_map);
    let error = stack.process().unwrap_err().to_string();
    assert!(error.contains("Strength=10"), "{error}");
    assert!(!error.contains("unknown.from.map"), "{error}");

    let rejected_map = inspect_layers(&[
        ("root.ini", &format!("{ROOT}Strength=10\n")),
        ("scene.map", "[Barrier]\nShield.Capacity=wrong\n"),
    ]);
    assert_eq!(rejected_map["valid"], false);
    assert_eq!(rejected_map["definitions"], json!([]));
    assert_eq!(
        rejected_map["diagnostics"][0]["sources"][0]["path"],
        "scene.map"
    );
}

#[test]
fn wrapped_map_members_and_includes_match_live_capability_order() {
    use crate::map::{map_file, source::test_support::make_new_format_mix_bytes};

    let _scope = crate::rules::ares_switch::read_ares_way(true);
    let bytes = make_new_format_mix_bytes(&[
        (
            "intro.ini",
            b"[Barrier]\nStrength=999\n[Capabilities]\ncombat.shield=no\n",
        ),
        (
            "Arena.map",
            b"[Map]\nTheater=TEMPERATE\n[Barrier]\nSTRengTH=25\n[#include]\n0=Armor.ini\n",
        ),
    ]);
    let map = map_file::ini_from_file_bytes(bytes.into()).unwrap();
    let map = process_directives(
        map,
        "Maps/Arena.map",
        |path| {
            assert_eq!(path, "Armor.ini");
            Ok(Some(b"[Barrier]\nshield.capacity=35\n".to_vec()))
        },
        DirectiveOptions::production(),
    )
    .unwrap()
    .ini;
    let root = declared("Strength=10");
    let report = inspect_ini_layers(&[("rulesmd.ini", &root), ("Maps/Arena.map", &map)]);
    assert_eq!(report["valid"], true, "{report}");
    assert_eq!(report["definitions"].as_array().unwrap().len(), 1);
    let row = &report["definitions"][0];
    assert_eq!(row["sources"].as_array().unwrap().len(), 3);
    assert_eq!(row["sources"][1]["path"], "Maps/Arena.map");
    assert_eq!(row["sources"][1]["line"], 4);
    assert_eq!(row["sources"][2]["path"], "Armor.ini");
    assert_eq!(row["sources"][2]["line"], 2);
    let mut stack = RulesLayerStack::new(root);
    stack.push(RulesLayerKind::Scenario, map);
    let live = stack.process().unwrap();
    assert_eq!(capacity(&live), 35);
    assert_eq!(row["value"], capacity(&live));
    assert!(live.capability_overrides().is_empty());
}

#[test]
fn include_file_has_its_own_conflict_domain_and_real_physical_positions() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        for (text, valid) in [
            ("[Barrier]\n\nShield.Capacity=22\n", true),
            ("[Barrier]\n\nShield.Capacity=22\nStrength=23\n", false),
        ] {
            let root = declared("Strength=10\n[$Include]\n0=Sub.INI");
            let loaded = process_directives(
                root,
                "root.ini",
                |_| Ok(Some(text.as_bytes().to_vec())),
                DirectiveOptions::default(),
            )
            .unwrap()
            .ini;
            let report = inspect_ini_layers(&[("root.ini", &loaded)]);
            assert_eq!(report["valid"], valid, "{report}");
            let source = if valid {
                assert_eq!(report["definitions"][0]["value"], 22);
                &report["definitions"][0]["sources"][1]
            } else {
                assert_eq!(report["diagnostics"][0]["sources"][1]["line"], 4);
                &report["diagnostics"][0]["sources"][0]
            };
            assert_eq!(source["path"], "Sub.INI");
            assert_eq!(source["line"], 3);
        }
    }
}

#[test]
fn capability_ids_are_independent_strict_and_round_trip_as_stable_strings() {
    let valid = "[Capabilities]\nCOMBAT.SHIELD=off\ncombat.shield=false\ncombat.burst.retain_on_clear=ON\ncombat.fire.crashing=0\n";
    let parsed = RulesLayerStack::new(IniFile::from_str(valid))
        .process()
        .unwrap();
    let decisions = parsed.capability_overrides();
    assert_eq!(
        decisions,
        &[
            (Capability::CombatBurstRetainOnClear, true),
            (Capability::CombatFireCrashing, false),
            (Capability::CombatShield, false),
        ]
    );
    let encoded = serde_json::to_value(Overrides(decisions.to_vec())).unwrap();
    assert_eq!(encoded[2][0], "combat.shield");
    assert_eq!(
        serde_json::from_value::<Overrides>(encoded)
            .unwrap()
            .as_slice(),
        decisions
    );
    for malformed in [
        json!([["combat.shield", true], ["combat.shield", true]]),
        json!([["not.an.id", true]]),
        json!([[0, true]]),
    ] {
        assert!(serde_json::from_value::<Overrides>(malformed).is_err());
    }
    let readonly = Capability::iter()
        .find(|cap| !cap.configurable())
        .unwrap()
        .id();
    for (source, code) in [
        (
            "combat.shield=1\ncombat.shield=no".to_string(),
            "same-layer-conflict",
        ),
        ("combat.shield=maybe".to_string(), "invalid-value"),
        ("combat.shield=".to_string(), "invalid-value"),
        ("not.an.id=on".to_string(), "unknown-capability"),
        (format!("{readonly}=on"), "read-only"),
    ] {
        let text = format!("[Capabilities]\n{source}\n");
        let report = inspect_layers(&[("switches.ini", &text)]);
        assert_eq!(report["diagnostics"][0]["code"], code, "{report}");
        assert!(
            RulesLayerStack::new(IniFile::from_str(&text))
                .process()
                .is_err()
        );
    }
}

#[test]
fn script_passes_see_the_previous_prefix_and_never_reparse_the_merged_projection() {
    struct Hook;
    impl ExtRulesHook for Hook {
        fn runs_at(&self, _: ExtRulesLayer) -> bool {
            true
        }
        fn on_rules(
            &mut self,
            layer: ExtRulesLayer,
            _: &IniFile,
            rules: &RuleSet,
        ) -> Result<Option<IniFile>, String> {
            let before = rules.shield_type("Barrier").unwrap().strength();
            let text = match layer {
                ExtRulesLayer::Mod => {
                    assert_eq!(before, 10);
                    "[Barrier]\nShield.Capacity=20\n[Capabilities]\ncombat.burst.retain_on_clear=yes\n"
                }
                ExtRulesLayer::Map => {
                    assert_eq!(before, 30);
                    assert!(rules.allows(Capability::CombatBurstRetainOnClear));
                    "[Barrier]\nShield.Capacity=40\n[Capabilities]\ncombat.burst.retain_on_clear=no\n"
                }
            };
            Ok(Some(IniFile::from_str(text)))
        }
    }
    let mut stack = RulesLayerStack::new(declared("Strength=10"));
    stack.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[Barrier]\nStrength=30\n"),
    );
    stack.push(
        RulesLayerKind::Tmcj4f,
        IniFile::from_str("[Barrier]\nStrength=50\n"),
    );
    let (projection, prefix) = stack
        .process_scenario_with_ext_rules(
            &IniFile::empty(),
            NativeRulesRegistryState::default(),
            RulesProcessContext::Ordinary,
            &Default::default(),
            Some(|rules: RuleSet| rules.shield_type("Barrier").unwrap().strength()),
            &Default::default(),
            Some(&mut Hook),
        )
        .unwrap();
    assert_eq!(prefix, Some(40));
    assert_eq!(capacity(&projection), 50);
    assert_eq!(
        projection.capability_overrides(),
        &[(Capability::CombatBurstRetainOnClear, false)]
    );
}

#[test]
fn inherited_alias_keeps_physical_origin_and_loses_to_local_capacity() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        let text = if mode {
            "[ShieldTypes]\n0=Barrier\n[Base]\nStrength=10\n[Barrier]:[Base]\nShield.Capacity=25\n"
        } else {
            "[ShieldTypes]\n0=Barrier\n[Base]\nStrength=10\n[Barrier]\n$Inherits=Base\nShield.Capacity=25\n"
        };
        let loaded = process_directives(
            IniFile::from_str(text),
            "base.ini",
            |_| Ok(None),
            DirectiveOptions::default(),
        )
        .unwrap()
        .ini;
        let report = inspect_ini_layers(&[("base.ini", &loaded)]);
        assert_eq!(report["valid"], true, "{report}");
        let definition = &report["definitions"][0];
        assert_eq!(definition["value"], 25);
        assert_eq!(definition["sources"][0]["section"], "Base");
        assert_eq!(definition["sources"][0]["line"], 4);
        assert_eq!(definition["sources"][1]["section"], "Barrier");
        assert_eq!(
            capacity(&RulesLayerStack::new(loaded).process().unwrap()),
            25
        );
    }
}

#[test]
fn diagnostics_do_not_enter_ini_persistence_or_content_identity() {
    let first = declared("Strength=40");
    let second = declared("\n; Extra line for humans\nStrength=40");
    let a = inspect_ini_layers(&[("alpha.ini", &first)]);
    let b = inspect_ini_layers(&[("beta.ini", &second)]);
    assert_ne!(
        a["definitions"][0]["sources"],
        b["definitions"][0]["sources"]
    );
    assert_eq!(first.content_hash(), second.content_hash());
    assert_eq!(
        serde_json::to_value(first).unwrap(),
        serde_json::to_value(second).unwrap()
    );
}

#[test]
fn layout_tracing_does_not_accept_empty_ids_in_a_real_decode() {
    crate::util::save_codec::layout::describe::<Overrides>().expect("trace override layout");
    assert!(serde_json::from_value::<Overrides>(serde_json::json!([["", false]])).is_err());
}
