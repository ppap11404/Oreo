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
        "Strength=$64\nShield.Capacity=100",
        "Strength=100\nShield.Capacity=64h",
        "Strength=64H\nShield.Capacity=$64",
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
            "$",
            "h",
            "$+64",
            "+64h",
            "$-1",
            "-1h",
            "$64h",
            "$64tail",
            "6Gh",
            "$80000000",
            "FFFFFFFFh",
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

#[test]
fn capacity_hex_accepts_only_complete_nonnegative_native_literals() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        for (text, expected) in [
            ("$0", 0),
            ("0h", 0),
            ("$7FFFFFFF", i32::MAX),
            ("7fFFfFfFH", i32::MAX),
        ] {
            let ini = declared(&format!("Shield.Capacity={text}\nStrength={expected}"));
            let report = inspect_ini_layers(&[("hex.ini", &ini)]);
            assert_eq!(report["valid"], true, "{report}");
            assert_eq!(report["definitions"][0]["value"], expected);
            assert_eq!(report["definitions"][0]["sources"][0]["value"], text);
            assert_eq!(
                capacity(&RulesLayerStack::new(ini).process().unwrap()),
                expected
            );
        }
    }
}

fn with_inheritance(root: &str, included: Option<&str>) -> IniFile {
    process_directives(
        IniFile::from_str(root),
        "root.ini",
        |name| {
            assert_eq!(name, "Sub.INI");
            Ok(included.map(|text| text.as_bytes().to_vec()))
        },
        DirectiveOptions::default(),
    )
    .unwrap()
    .ini
}

#[test]
fn inherited_capability_diagnostics_name_the_physical_parent_and_line() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        let target = if mode {
            "[Capabilities]:[Base]\n"
        } else {
            "[Capabilities]\n$Inherits=Base\n"
        };
        for (key, value, code) in [
            ("combat.shield", "maybe", "invalid-value"),
            ("unrecognized.key", "yes", "unknown-capability"),
        ] {
            let text = format!("[Base]\n{key}={value}\n{target}");
            for (path, ini) in [
                ("root.ini", with_inheritance(&text, None)),
                (
                    "Sub.INI",
                    with_inheritance("[$Include]\n0=Sub.INI\n", Some(&text)),
                ),
            ] {
                let report = inspect_ini_layers(&[("root.ini", &ini)]);
                assert_eq!(report["valid"], false, "{report}");
                let diag = &report["diagnostics"][0];
                assert_eq!(diag["code"], code, "{report}");
                assert_eq!(
                    diag["sources"],
                    json!([{
                        "path":path,"section":"Base","field":key,"value":value,"line":2
                    }])
                );
                let error = RulesLayerStack::new(ini).process().unwrap_err().to_string();
                assert!(
                    error.contains(&format!(":2 [Base] {key}={value}")),
                    "{error}"
                );
            }
        }
    }
}

#[test]
fn inherited_capability_override_reports_the_winning_assignment() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        let text = if mode {
            "[Mid]\ncombat.shield=no\n[Base]:[Mid]\ncombat.shield=bad\n[Capabilities]:[Base]\n"
        } else {
            "[Mid]\ncombat.shield=no\n[Base]\n$Inherits=Mid\ncombat.shield=bad\n[Capabilities]\n$Inherits=Base\n"
        };
        let ini = with_inheritance("[$Include]\n0=Sub.INI\n", Some(text));
        let report = inspect_ini_layers(&[("root.ini", &ini)]);
        let line = if mode { 4 } else { 5 };
        assert_eq!(
            report["diagnostics"][0]["sources"],
            json!([{
                "path":"Sub.INI","section":"Base","field":"combat.shield","value":"bad","line":line
            }]),
            "{report}"
        );
    }
}

fn assert_inherited_capacity(
    ini: IniFile,
    field: &str,
    local: &str,
    base_path: &str,
    mid_path: &str,
) {
    let report = inspect_ini_layers(&[("root.ini", &ini)]);
    assert_eq!(report["valid"], true, "{report}");
    let definition = &report["definitions"][0];
    assert_eq!(definition["value"], 25, "{report}");
    let sources = definition["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    for (source, (path, section, key, value)) in sources.iter().zip([
        (base_path, "Base", field, "10"),
        (mid_path, "Mid", local, "25"),
    ]) {
        assert_eq!(source["path"], path);
        assert_eq!(source["section"], section);
        assert_eq!(source["field"], key);
        assert_eq!(source["value"], value);
        assert!(source["line"].as_u64().unwrap() > 0);
    }
    assert_eq!(capacity(&RulesLayerStack::new(ini).process().unwrap()), 25);
}

#[test]
fn inherited_capacity_orders_aliases_by_parent_precedence_across_includes() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        for (first, last) in [
            ("Strength", "Shield.Capacity"),
            ("Shield.Capacity", "Strength"),
        ] {
            let base = format!("[Base]\n{first}=10\n");
            let child = if mode {
                format!("[Mid]:[Base]\n{last}=25\n[Barrier]:[Mid]\n")
            } else {
                format!("[Mid]\n$Inherits=Base\n{last}=25\n[Barrier]\n$Inherits=Mid\n")
            };
            let header = "[ShieldTypes]\n0=Barrier\n";
            let ini = with_inheritance(&format!("{header}{base}{child}"), None);
            assert_inherited_capacity(ini, first, last, "root.ini", "root.ini");

            // Header copies resolve at the point of the copy. The include's
            // first header does not inherit. Defaults resolve after includes
            // and must prefer Mid even when Base is physically loaded later.
            if mode {
                let root = format!("{header}{base}[$Include]\n0=Sub.INI\n");
                let included = format!("[Intro]\nKey=1\n{child}");
                let ini = with_inheritance(&root, Some(&included));
                assert_inherited_capacity(ini, first, last, "root.ini", "Sub.INI");
            } else {
                let root = format!("{header}{child}[$Include]\n0=Sub.INI\n");
                let ini = with_inheritance(&root, Some(&base));
                assert_inherited_capacity(ini, first, last, "Sub.INI", "root.ini");
            }
        }
    }
}

#[test]
fn later_include_can_replace_a_root_value_with_a_header_copy() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    for old in ["Strength", "Shield.Capacity"] {
        for new in ["Strength", "Shield.Capacity"] {
            let root = format!(
                "[ShieldTypes]\n0=Barrier\n1=Grand\n[Base]\n{new}=25\n[Barrier]\n{old}=10\n[$Include]\n0=Sub.INI\n"
            );
            for (override_line, expected) in [("", 25), ("Shield.Capacity=38\n", 38)] {
                let patch =
                    format!("[Intro]\nKey=1\n[Barrier]:[Base]\n{override_line}[Grand]:[Barrier]\n");
                let ini = with_inheritance(&root, Some(&patch));
                let report = inspect_ini_layers(&[("root.ini", &ini)]);
                assert_eq!(report["valid"], true, "{old} {new} {report}");
                let defs = report["definitions"].as_array().unwrap();
                assert_eq!(defs.len(), 2);
                let game = RulesLayerStack::new(ini).process().unwrap();
                for (row, key) in defs.iter().zip(["Barrier", "Grand"]) {
                    assert_eq!(row["value"], expected, "{old} {new} {report}");
                    let winner = row["sources"].as_array().unwrap().last().unwrap();
                    if expected == 25 {
                        assert_eq!(winner["section"], "Base");
                        assert_eq!(winner["path"], "root.ini");
                        assert_eq!(winner["line"], 5);
                    } else {
                        assert_eq!(winner["section"], "Barrier");
                        assert_eq!(winner["path"], "Sub.INI");
                        assert_eq!(winner["line"], 4);
                    }
                    let shield = game.shield_types().unwrap().entry(key).unwrap();
                    assert_eq!(shield.strength(), expected);
                }
            }
        }
    }
}

#[test]
fn header_overrides_a_same_file_write_for_all_capacity_spellings_and_descendants() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    for old in ["Strength", "Shield.Capacity"] {
        for new in ["Strength", "Shield.Capacity"] {
            let root = format!(
                "[ShieldTypes]\n0=Barrier\n1=Grand\n[Base]\n{new}=25\n[$Include]\n0=Sub.INI\n"
            );
            for (override_line, expected) in [("", 25), ("Shield.Capacity=38\n", 38)] {
                let patch = format!(
                    "[Barrier]\n{old}=10\n[Barrier]:[Base]\n{override_line}[Grand]:[Barrier]\n"
                );
                let ini = with_inheritance(&root, Some(&patch));
                let report = inspect_ini_layers(&[("root.ini", &ini)]);
                assert_eq!(report["valid"], true, "{old} {new} {report}");
                let defs = report["definitions"].as_array().unwrap();
                assert_eq!(defs.len(), 2);
                let game = RulesLayerStack::new(ini).process().unwrap();
                for (row, key) in defs.iter().zip(["Barrier", "Grand"]) {
                    assert_eq!(row["value"], expected, "{report}");
                    let source = row["sources"].as_array().unwrap().last().unwrap();
                    if expected == 25 {
                        assert_eq!(source["section"], "Base");
                        assert_eq!(source["path"], "root.ini");
                        assert_eq!(source["line"], 5);
                    } else {
                        assert_eq!(source["section"], "Barrier");
                        assert_eq!(source["path"], "Sub.INI");
                        assert_eq!(source["line"], 4);
                    }
                    assert_eq!(
                        game.shield_types().unwrap().entry(key).unwrap().strength(),
                        expected
                    );
                }
            }
        }
    }
}

#[test]
fn a_header_starts_a_new_layer_only_for_the_fields_that_it_overwrites() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    let root = "[ShieldTypes]\n0=Barrier\n[Base]\nStrength=25\n[Other]\nExtra=3\n[Switch]\ncombat.shield=yes\n[$Include]\n0=Sub.INI\n";
    for patch in [
        "[Barrier]\nStrength=10\n[Stranger]:[Base]\n[Barrier]\nShield.Capacity=11\n",
        "[Barrier]\nStrength=10\n[Barrier]:[Other]\nShield.Capacity=11\n",
        "[Barrier]:[Base]\nStrength=10\n[Other]:[Base]\n[Barrier]\nShield.Capacity=11\n",
        "[Barrier]:[Base]\nStrength=31\nStrength=32\n",
        "[Capabilities]\ncombat.shield=yes\n[Capabilities]:[Other]\ncombat.shield=no\n",
    ] {
        let ini = with_inheritance(root, Some(patch));
        let report = inspect_ini_layers(&[("root.ini", &ini)]);
        assert_eq!(report["valid"], false, "{patch} {report}");
        assert!(
            report["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["code"] == "same-layer-conflict"),
            "{patch} {report}"
        );
    }
    for (suffix, expected) in [("", true), ("combat.shield=no\n", false)] {
        let patch = format!("[Capabilities]\nCOMBAT.SHIELD=no\n[Capabilities]:[Switch]\n{suffix}");
        let ini = with_inheritance(root, Some(&patch));
        let report = inspect_ini_layers(&[("root.ini", &ini)]);
        assert_eq!(report["valid"], true, "{patch} {report}");
        assert_eq!(report["definitions"][0]["value"], expected, "{report}");
    }
}

#[test]
fn inherited_capacity_defaults_prefer_the_first_parent_even_when_it_inherited_the_value() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        for (parents, expected) in [("First,Second", 10), ("Second,First", 25)] {
            let text = format!(
                "[ShieldTypes]\n0=Barrier\n[Base]\nStrength=10\n[First]\n$Inherits=Base\n[Second]\nShield.Capacity=25\n[Barrier]\n$Inherits={parents}\n"
            );
            let ini = with_inheritance(&text, None);
            let report = inspect_ini_layers(&[("root.ini", &ini)]);
            assert_eq!(report["definitions"][0]["value"], expected, "{report}");
            assert_eq!(
                capacity(&RulesLayerStack::new(ini).process().unwrap()),
                expected
            );
        }
    }
}

#[test]
fn inherited_capacity_aliases_in_one_parent_still_conflict() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        let child = if mode {
            "[Barrier]:[Base]\n"
        } else {
            "[Barrier]\n$Inherits=Base\n"
        };
        let text =
            format!("[ShieldTypes]\n0=Barrier\n[Base]\nStrength=10\nShield.Capacity=25\n{child}");
        let ini = with_inheritance(&text, None);
        let report = inspect_ini_layers(&[("root.ini", &ini)]);
        let diagnostic = &report["diagnostics"][0];
        assert_eq!(diagnostic["code"], "same-layer-conflict", "{report}");
        assert_eq!(diagnostic["sources"][0]["section"], "Base");
        assert_eq!(diagnostic["sources"][0]["line"], 4);
        assert_eq!(diagnostic["sources"][1]["line"], 5);
        assert!(RulesLayerStack::new(ini).process().is_err());
    }
}

#[test]
fn inherited_capability_source_edit_follows_the_selected_value_after_relocation() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        let patch = with_inheritance(
            "[$Include]\n0=Sub.INI\n",
            Some("[Base]\n; source edit\ncombat.shield=bad\n"),
        );
        for add in [false, true] {
            let mut root =
                IniFile::from_str("[Base]\ncombat.shield=yes\n[Capabilities]\n$Inherits=Base\n");
            root.merge_source_sections(&patch, add);
            // The expanded patch may still carry its own include list.
            let options = DirectiveOptions {
                ares: false,
                phobos: false,
                ..DirectiveOptions::default()
            };
            let ini = process_directives(root, "root.ini", |_| Ok(None), options)
                .unwrap()
                .ini;
            let report = inspect_ini_layers(&[("root.ini", &ini)]);
            assert_eq!(
                report["diagnostics"][0]["sources"],
                json!([{
                    "path":"Sub.INI","section":"Base","field":"combat.shield","value":"bad","line":3
                }]),
                "{report}"
            );
        }
    }
}

#[test]
fn inherited_capability_location_does_not_change_storage_or_content_identity() {
    for mode in [false, true] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        let target = if mode {
            "[Capabilities]:[Base]\n"
        } else {
            "[Capabilities]\n$Inherits=Base\n"
        };
        let text = format!("[Base]\ncombat.shield=yes\n{target}");
        let first = with_inheritance(&text, None);
        let second = with_inheritance(&format!("; shifted\n{text}"), None);
        assert_eq!(first.section("Base"), second.section("Base"));
        assert_eq!(
            first.section("Capabilities"),
            second.section("Capabilities")
        );
        assert_eq!(first.content_hash(), second.content_hash());
        let body = serde_json::to_value(&first).unwrap();
        assert_eq!(body, serde_json::to_value(&second).unwrap());
        assert_eq!(body["sections"][0]["entries"]["combat.shield"], "yes");
        let a = inspect_ini_layers(&[("root.ini", &first)]);
        let b = inspect_ini_layers(&[("root.ini", &second)]);
        assert_eq!(a["definitions"][0]["sources"][0]["line"], 2);
        assert_eq!(b["definitions"][0]["sources"][0]["line"], 3);
    }
}

fn assert_shield_copies(ini: IniFile, expected: &[(&str, i32, &str, &str, usize)]) {
    let report = inspect_ini_layers(&[("root.ini", &ini)]);
    assert_eq!(report["valid"], true, "{report}");
    let definitions = report["definitions"].as_array().unwrap();
    assert_eq!(definitions.len(), expected.len(), "{report}");
    let game = RulesLayerStack::new(ini).process().unwrap();
    let shields = game.shield_types().unwrap();
    for &(name, value, path, owner, line) in expected {
        let definition = definitions.iter().find(|d| d["section"] == name).unwrap();
        assert_eq!(definition["value"], value, "{report}");
        let source = definition["sources"].as_array().unwrap().last().unwrap();
        assert_eq!(source["path"], path, "{report}");
        assert_eq!(source["section"], owner, "{report}");
        assert_eq!(source["line"], line, "{report}");
        assert_eq!(shields.entry(name).unwrap().strength(), value, "{name}");
    }
}

#[test]
fn root_header_keeps_the_native_hit_and_derives_the_logical_capacity() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    let ini = IniFile::from_str(
        "[Barrier]\nStrength=20\n[Base]\nStrength=10\n[Base]:[Barrier]\nShield.Capacity=25\n[Grand]:[Base]\n[ShieldTypes]\n0=Base\n1=Grand\n",
    );
    // The original CRC winner remains authoritative for ordinary building HP.
    let grand = ini.section("Grand").unwrap();
    assert_eq!(grand.read_int("Strength", -1), 10);
    assert!(!grand.is_present("Shield.Capacity"));
    assert_shield_copies(
        ini,
        &[
            ("Base", 25, "root.ini", "Base", 6),
            ("Grand", 25, "root.ini", "Base", 6),
        ],
    );
}

#[test]
fn root_header_copies_do_not_depend_on_crc_order_or_the_last_lookup() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    for parent in ["Base", "Barrier"] {
        for gap in ["", "[G]\nKey=1\n"] {
            for (old, seed, new) in [
                ("Strength", "Strength", "Strength"),
                ("Strength", "Strength", "Shield.Capacity"),
                ("Shield.Capacity", "Strength", "Shield.Capacity"),
                ("Shield.Capacity", "Shield.Capacity", "Strength"),
            ] {
                let base = format!("[Base]\n{seed}=20\n");
                let barrier = format!("[Barrier]\n{old}=10\n");
                for prefix in [format!("{base}{barrier}"), format!("{barrier}{base}")] {
                    let text = format!(
                        "{prefix}[Barrier]:[{parent}]\n{new}=25\n{gap}[Grand]:[Barrier]\n[Great]:[Grand]\n[ShieldTypes]\n0=Barrier\n1=Grand\n2=Great\n"
                    );
                    assert_shield_copies(
                        IniFile::from_str(&text),
                        &[
                            ("Barrier", 25, "root.ini", "Barrier", 6),
                            ("Grand", 25, "root.ini", "Barrier", 6),
                            ("Great", 25, "root.ini", "Barrier", 6),
                        ],
                    );
                }
            }
        }
    }
}

#[test]
fn root_missing_field_can_be_filled_and_only_the_copied_key_opens_a_layer() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    for gap in ["", "[G]\nKey=1\n"] {
        for field in ["Strength", "Shield.Capacity"] {
            let root = format!(
                "[Barrier]\nOther=10\n[Barrier]\n{field}=25\n{gap}[Grand]:[Barrier]\n[Great]:[Grand]\n[ShieldTypes]\n0=Barrier\n1=Grand\n2=Great\n"
            );
            assert_shield_copies(
                IniFile::from_str(&root),
                &[
                    ("Barrier", 25, "root.ini", "Barrier", 4),
                    ("Grand", 25, "root.ini", "Barrier", 4),
                    ("Great", 25, "root.ini", "Barrier", 4),
                ],
            );
            let root = format!(
                "[Barrier]\nOther=10\n[Barrier]\n{field}=25\n{gap}[Grand]:[Barrier]\nStrength=44\n[ShieldTypes]\n0=Grand\n"
            );
            let line = 6 + gap.lines().count();
            assert_shield_copies(
                IniFile::from_str(&root),
                &[("Grand", 44, "root.ini", "Grand", line)],
            );
        }
    }
}

#[test]
fn root_headers_freeze_inputs_before_later_writes_and_defaults_follow_includes() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    let root = "[Seed]\nStrength=20\n[Barrier]\nStrength=10\n[Early]:[Barrier]\n\
                [Barrier]:[Seed]\nShield.Capacity=25\n[G]\nKey=1\n[Grand]:[Barrier]\n\
                [Defaulted]\n$Inherits=Barrier\n[ShieldTypes]\n0=Barrier\n1=Early\n\
                2=Grand\n3=Late\n4=Defaulted\n5=Latest\n[$Include]\n0=Sub.INI\n";
    let sub = "[Barrier]\nStrength=40\n[Late]:[Barrier]\n[Latest]:[Late]\n";
    assert_shield_copies(
        with_inheritance(root, Some(sub)),
        &[
            ("Early", 10, "root.ini", "Barrier", 4),
            ("Grand", 25, "root.ini", "Barrier", 7),
            ("Barrier", 40, "Sub.INI", "Barrier", 2),
            ("Late", 40, "Sub.INI", "Barrier", 2),
            ("Defaulted", 40, "Sub.INI", "Barrier", 2),
            ("Latest", 40, "Sub.INI", "Barrier", 2),
        ],
    );
}

#[test]
fn root_copies_keep_same_layer_conflicts_even_on_an_undeclared_template() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    for second in ["Strength", "Shield.Capacity", "STRENGTH"] {
        for child in ["[Barrier]:[Template]\n", "[Barrier]\n$Inherits=Template\n"] {
            let text = format!(
                "[Template]\nStrength=10\n[Template]\n{second}=25\n[G]\nKey=1\n{child}[ShieldTypes]\n0=Barrier\n"
            );
            let ini = with_inheritance(&text, None);
            let report = inspect_ini_layers(&[("root.ini", &ini)]);
            let diagnostic = &report["diagnostics"][0];
            assert_eq!(diagnostic["code"], "same-layer-conflict", "{report}");
            assert_eq!(
                diagnostic["sources"],
                json!([
                    {"path":"root.ini", "section":"Template", "field":"Strength", "value":"10", "line":2},
                    {"path":"root.ini", "section":"Template", "field":second, "value":"25", "line":4}
                ])
            );
            assert!(RulesLayerStack::new(ini).process().is_err());
        }
    }
}

#[test]
fn root_switch_templates_rebase_per_key_and_stay_out_of_shield_values() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    let text = "[Switch]\ncombat.shield=no\n[Switch]:[Switch]\nCOMBAT.SHIELD=yes\n\
                [G]\nKey=1\n[Mid]:[Switch]\n[Capabilities]:[Mid]\n\
                [Barrier]\nStrength=38\ncombat.shield=no\n[ShieldTypes]\n0=Barrier\n";
    let ini = IniFile::from_str(text);
    let report = inspect_ini_layers(&[("root.ini", &ini)]);
    assert_eq!(report["valid"], true, "{report}");
    let setting = report["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["section"] == "Capabilities")
        .unwrap();
    assert_eq!(setting["value"], true, "{report}");
    let winner = setting["sources"].as_array().unwrap().last().unwrap();
    assert_eq!(winner["line"], 4);
    assert_eq!(winner["section"], "Switch");
    let game = RulesLayerStack::new(ini).process().unwrap();
    assert_eq!(capacity(&game), 38);
    assert_eq!(
        game.capability_overrides(),
        &[(Capability::CombatShield, true)]
    );
}

#[test]
fn root_rebased_parent_supplies_its_own_origin_when_the_child_is_empty() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    for key in ["Strength", "Shield.Capacity"] {
        let text = format!(
            "[Base]\n{key}=20\n[Barrier]\nStrength=10\n[Barrier]:[Base]\n[G]\nKey=1\n\
             [Grand]:[Barrier]\n[Defaulted]\n$Inherits=Barrier\n\
             [ShieldTypes]\n0=Barrier\n1=Grand\n2=Defaulted\n"
        );
        assert_shield_copies(
            with_inheritance(&text, None),
            &[
                ("Barrier", 20, "root.ini", "Base", 2),
                ("Grand", 20, "root.ini", "Base", 2),
                ("Defaulted", 20, "root.ini", "Base", 2),
            ],
        );
    }
}

#[test]
fn root_missing_and_explicitly_empty_values_remain_distinct() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    let ini = IniFile::from_str(
        "[Template]\nOther=1\nStrength=\n[Template]\nStrength=25\n[Barrier]:[Template]\n[ShieldTypes]\n0=Barrier\n",
    );
    let report = inspect_ini_layers(&[("root.ini", &ini)]);
    let diagnostic = &report["diagnostics"][0];
    assert_eq!(diagnostic["code"], "invalid-value", "{report}");
    assert_eq!(diagnostic["sources"][0]["line"], 3);
    assert_eq!(diagnostic["sources"][0]["value"], "");
    assert_eq!(diagnostic["sources"][1]["line"], 5);
    assert!(RulesLayerStack::new(ini).process().is_err());
}

#[test]
fn root_duplicate_evidence_cannot_expand_without_limit() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    // The native parent has only two keys, but its current layer contains
    // 96 equal assignments. Each group costs over 20 KiB to expand.
    let statements = format!("Strength={}1\n", "0".repeat(220)).repeat(96);
    let mut headers = format!("[Wide]\nHitPoints=321\n{statements}");
    let mut defaults = headers.clone();
    for i in 0..96 {
        headers.push_str(&format!("[Child{i}]:[Wide]\n"));
        defaults.push_str(&format!("[Child{i}]\n$Inherits=Wide\n"));
    }
    headers.push_str("[Descendant]:[Child95]\n");
    defaults.push_str("[Descendant]\n$Inherits=Child95\n");
    for text in [headers, defaults] {
        // Unregistered building data keeps its original native reads, even
        // when the corresponding amount of import evidence would not fit.
        let plain = with_inheritance(&text, None);
        assert_eq!(
            plain.section_or_empty("Child95").read_int("HitPoints", 0),
            321
        );
        assert_eq!(plain.read_capability_inputs("Child0").len(), 96);
        let tail = plain.read_capability_inputs("Child95");
        assert_eq!(tail.len(), 1);
        assert!(tail[0].inheritance_limited);
        // Locate the boundary for this dialect. The final admitted child
        // has the full group. The next one has only the rejection witness.
        let boundary = (1..96)
            .find(|i| plain.read_capability_inputs(&format!("Child{i}"))[0].inheritance_limited)
            .unwrap();
        let last = plain.read_capability_inputs(&format!("Child{}", boundary - 1));
        assert_eq!(last.len(), 96);
        assert!(last.iter().all(|row| !row.inheritance_limited));
        assert_eq!(
            plain
                .read_capability_inputs(&format!("Child{boundary}"))
                .len(),
            1
        );
        assert_eq!(inspect_ini_layers(&[("root.ini", &plain)])["valid"], true);
        assert!(RulesLayerStack::new(plain).process().is_ok());

        let register =
            |name: &str| with_inheritance(&format!("{text}[ShieldTypes]\n0={name}\n"), None);
        let first = register("Child0");
        let report = inspect_ini_layers(&[("root.ini", &first)]);
        assert_eq!(report["valid"], true, "{report}");
        assert_eq!(report["definitions"][0]["value"], 1);
        assert_eq!(
            report["definitions"][0]["sources"]
                .as_array()
                .unwrap()
                .len(),
            96
        );
        for name in ["Child95", "Descendant"] {
            let ini = register(name);
            let report = inspect_ini_layers(&[("root.ini", &ini)]);
            assert_eq!(report["valid"], false, "{report}");
            assert_eq!(report["definitions"], json!([]));
            let problem = &report["diagnostics"][0];
            assert_eq!(problem["code"], "inheritance-work-limit", "{report}");
            assert_eq!(problem["sources"][0]["section"], "Wide");
            assert!(RulesLayerStack::new(ini).process().is_err());
        }
    }
}

#[test]
fn root_skipped_native_header_cannot_republish_an_old_capacity() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    let mut text = String::from("[Barrier]\nStrength=10\n[Wide]\nStrength=77\n");
    let payload = "x".repeat(250);
    for i in 0..80 {
        text.push_str(&format!("Ordinary{i}={payload}\n"));
    }
    for i in 0..96 {
        text.push_str(&format!("[Child{i}]:[Wide]\n"));
    }
    text.push_str("[Barrier]:[Wide]\n");
    // The ordinary copy budget has run out before the much smaller
    // capability allowance. Preserve the native skip for non-providers.
    let plain = IniFile::from_str(&text);
    assert_eq!(
        plain.section_or_empty("Barrier").read_int("Strength", 0),
        10
    );
    assert_eq!(inspect_ini_layers(&[("root.ini", &plain)])["valid"], true);
    text.push_str("[ShieldTypes]\n0=Barrier\n");
    let ini = IniFile::from_str(&text);
    let report = inspect_ini_layers(&[("root.ini", &ini)]);
    assert_eq!(report["definitions"], json!([]));
    let error = &report["diagnostics"][0];
    assert_eq!(error["code"], "inheritance-work-limit", "{report}");
    assert_eq!(error["sources"][0]["line"], 4);
    assert!(RulesLayerStack::new(ini).process().is_err());
}

#[test]
fn nested_alias_overrides_do_not_erase_old_errors_or_their_source_lines() {
    for mode in [true, false] {
        let _scope = crate::rules::ares_switch::read_ares_way(mode);
        for field in ["Strength", "STRENGTH", "Shield.Capacity", "shield.capacity"] {
            for (parent, problem) in [
                (
                    "Strength=10\nShield.Capacity=20\n",
                    Some("same-layer-conflict"),
                ),
                ("Strength=bad\n", Some("invalid-value")),
                ("Strength=20\nShield.Capacity=20\n", None),
                ("Strength=20\n", None),
            ] {
                let chain = if mode {
                    format!("[Mid]:[Base]\n{field}=30\n[Barrier]:[Mid]\n")
                } else {
                    format!("[Mid]\n$Inherits=Base\n{field}=30\n[Barrier]\n$Inherits=Mid\n")
                };
                let text = format!("[Base]\n{parent}{chain}[ShieldTypes]\n0=Barrier\n");
                let ini = with_inheritance(&text, None);
                let report = inspect_ini_layers(&[("root.ini", &ini)]);
                if let Some(code) = problem {
                    let error = &report["diagnostics"][0];
                    assert_eq!(error["code"], code, "{text} {report}");
                    let rows = error["sources"].as_array().unwrap();
                    assert_eq!(rows.len(), parent.lines().count());
                    for (n, row) in rows.iter().enumerate() {
                        assert_eq!(row["section"], "Base");
                        assert_eq!(row["line"], n + 2);
                    }
                    assert!(RulesLayerStack::new(ini).process().is_err());
                } else {
                    assert_eq!(report["valid"], true, "{text} {report}");
                    let sources = report["definitions"][0]["sources"].as_array().unwrap();
                    assert_eq!(sources.len(), parent.lines().count() + 1);
                    assert_eq!(sources.last().unwrap()["field"], field);
                    assert_eq!(capacity(&RulesLayerStack::new(ini).process().unwrap()), 30);
                }
            }
        }
    }
}

#[test]
fn repeated_self_copy_charges_only_distinct_assignment_receipts() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    let headers = "[Template]:[Template]\n".repeat(256);
    let text = format!(
        "[Template]\nStrength=15\nStrength=15\n{headers}[Barrier]:[Template]\n[ShieldTypes]\n0=Barrier\n"
    );
    let ini = with_inheritance(&text, None);
    let report = inspect_ini_layers(&[("root.ini", &ini)]);
    assert_eq!(report["valid"], true, "{report}");
    assert_eq!(
        report["definitions"][0]["sources"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(capacity(&RulesLayerStack::new(ini).process().unwrap()), 15);
}

#[test]
fn direct_defaults_do_not_mask_one_half_of_the_parent_layer() {
    let _scope = crate::rules::ares_switch::read_ares_way(false);
    for key in ["Strength", "STRENGTH", "Shield.Capacity", "shield.capacity"] {
        for suffix in [true, false] {
            let own = format!("{key}=30\n");
            let inherit = "$Inherits=Base\n";
            let layer = if suffix {
                format!("{own}{inherit}")
            } else {
                format!("{inherit}{own}")
            };
            let text = format!(
                "[Base]\nStrength=10\nShield.Capacity=20\n[Barrier]\n{layer}[ShieldTypes]\n0=Barrier\n"
            );
            let ini = with_inheritance(&text, None);
            let report = inspect_ini_layers(&[("root.ini", &ini)]);
            let failure = &report["diagnostics"][0];
            assert_eq!(failure["code"], "same-layer-conflict", "{text} {report}");
            let left = &failure["sources"][0];
            let right = &failure["sources"][1];
            assert_eq!(left["line"], 2);
            assert_eq!(right["line"], 3);
            assert!(RulesLayerStack::new(ini).process().is_err());
        }
    }
}

#[test]
fn header_reader_still_drops_empty_sections_before_inheritance() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    for body in ["Strength=\n", "Other=1\nStrength=\n"] {
        let text =
            format!("[Template]\n{body}[Barrier]:[Template]\nTag=1\n[ShieldTypes]\n0=Barrier\n");
        let ini = IniFile::from_str(&text);
        let report = inspect_ini_layers(&[("root.ini", &ini)]);
        if body.starts_with("Other=") {
            assert!(ini.section("Template").is_some());
            assert_eq!(
                report["diagnostics"][0]["code"], "invalid-value",
                "{report}"
            );
            assert_eq!(report["diagnostics"][0]["sources"][0]["line"], 3);
        } else {
            assert!(ini.section("Template").is_none());
            assert!(
                report["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|e| e["code"] != "invalid-value"),
                "{report}"
            );
        }
    }
}

#[test]
fn replaying_a_partial_template_cannot_split_a_physical_alias_conflict() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    for first in ["Strength", "sTRENGTH", "Shield.Capacity"] {
        for other in ["10", "20", "bad"] {
            let text = format!(
                "[Base]\n{first}=10\n[Early]:[Base]\n[Base]\nShield.Capacity={other}\n\
                 [Mid]:[Base]\n[Mid]:[Early]\n[Barrier]:[Mid]\n[ShieldTypes]\n0=Barrier\n"
            );
            let ini = with_inheritance(&text, None);
            let report = inspect_ini_layers(&[("root.ini", &ini)]);
            let settled = RulesLayerStack::new(ini).process();
            if other == "10" {
                assert_eq!(report["valid"], true, "{report}");
                assert_eq!(
                    report["definitions"][0]["sources"]
                        .as_array()
                        .unwrap()
                        .len(),
                    2
                );
                assert_eq!(capacity(&settled.unwrap()), 10);
            } else {
                assert!(settled.is_err());
                let error = &report["diagnostics"][0];
                assert_eq!(
                    error["code"],
                    if other == "bad" {
                        "invalid-value"
                    } else {
                        "same-layer-conflict"
                    },
                    "{report}"
                );
                let mut lines = error["sources"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x["line"].as_u64().unwrap())
                    .collect::<Vec<_>>();
                lines.sort_unstable();
                assert_eq!(lines, [2, 5], "{report}");
            }
        }
    }
}

#[test]
fn forwarding_shared_receipts_keeps_unrelated_sections_and_explicit_overrides_separate() {
    let _scope = crate::rules::ares_switch::read_ares_way(true);
    for (extra, expected) in [
        ("[Mid]:[B]\n[Mid]:[A]\n", 10),
        ("[Mid]:[B]\nStrength=50\n", 50),
    ] {
        let body = format!(
            "[A]\nStrength=10\n[B]\nShield.Capacity=20\n[Mid]:[A]\n{extra}[Barrier]:[Mid]\n[ShieldTypes]\n0=Barrier\n"
        );
        let ini = with_inheritance(&body, None);
        let report = inspect_ini_layers(&[("root.ini", &ini)]);
        assert_eq!(report["valid"], true, "{report}");
        assert_eq!(
            capacity(&RulesLayerStack::new(ini).process().unwrap()),
            expected
        );
    }
}
