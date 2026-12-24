//! Tests of object costs and the country and side rules.

use super::*;

#[test]
fn country_cost_mults_read_doubles_into_floats() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[Countries]\n0=Americans\n1=Russians\n\
             [Americans]\nCostInfantryMult=.8\nCostUnitsMult=85%\n",
    ))
    .unwrap();
    let one = NativeF32Bits::ONE;
    assert_eq!(
        rules.country_cost_mults("americans"),
        [
            NativeF32Bits::from_bits(0.8_f32.to_bits()),
            // 0.85000000000000009 stored under the chop control word.
            NativeF32Bits::from_bits(0x3F59_9999),
            one,
            one,
            one,
        ]
    );
    assert_eq!(rules.country_cost_mults("Russians"), [one; 5]);
    assert_eq!(rules.country_cost_mults("Nowhere"), [one; 5]);
}

#[test]
fn ordered_country_side_source_identity_and_case_insensitive_lookup() {
    let ini = IniFile::from_str(
        "[Countries]\n9=Zulu\n2=Alpha\n7=Middle\n\
             [Sides]\nNorth=Alpha,Middle\nSouth=Zulu\n",
    );
    let rules = RuleSet::from_ini(&ini).expect("country/side registries parse");

    assert_eq!(rules.country_index("zulu"), Some(CountryIdx(0)));
    assert_eq!(rules.country_index("ALPHA"), Some(CountryIdx(1)));
    assert_eq!(rules.country_index("Middle"), Some(CountryIdx(2)));
    assert_eq!(rules.country_name(CountryIdx(1)), Some("Alpha"));
    assert_eq!(rules.side_index("north"), Some(SideIdx(0)));
    assert_eq!(rules.side_index("SOUTH"), Some(SideIdx(1)));
    assert_eq!(rules.side_name(SideIdx(0)), Some("North"));
}

#[cfg(feature = "phobos")]
#[test]
fn sidebar_gdi_positions_default_the_first_side_and_read_side_sections() {
    let ini = IniFile::from_str(
        "[Countries]\n0=Alpha\n1=Beta\n2=Gamma\n\
             [Sides]\nNorth=Alpha\nSouth=Beta\nThird=Gamma\n\
             [North]\nSidebar.GDIPositions=no\n\
             [Third]\nSidebar.GDIPositions=yes\n",
    );
    let rules = RuleSet::from_ini(&ini).expect("side sections parse");
    assert!(!rules.side_gdi_positions(0), "explicit no");
    assert!(!rules.side_gdi_positions(1), "default non-first side");
    assert!(rules.side_gdi_positions(2), "explicit yes");
    assert!(!rules.side_gdi_positions(99), "missing side is NOD");
    assert!(!rules.side_gdi_positions(-1), "negative side is NOD");

    let defaults = RuleSet::from_ini(&IniFile::from_str(
        "[Countries]\n0=Alpha\n1=Beta\n[Sides]\nNorth=Alpha\nSouth=Beta\n",
    ))
    .expect("default side positions parse");
    assert!(defaults.side_gdi_positions(0));
    assert!(!defaults.side_gdi_positions(1));
}

#[test]
fn country_color_catalog_survives_handoff_and_is_cleared_by_type_reset() {
    let first = RulesLayerStack::new(IniFile::from_str(
        "[Colors]\nLightGold=25,255,255\nGold=43,239,255\n\
             [Countries]\n0=Americans\n[Americans]\nColor=Gold\n",
    ))
    .process()
    .unwrap();
    let (_, trace) = first.into_ini_and_native_type_construction_trace();
    let second = RulesLayerStack::new(IniFile::from_str("[Americans]\nColor=UnknownName\n"))
        .process_with_fixed_art_and_registry_state(
            &IniFile::empty(),
            trace.into_registry_state_discarding_events(),
        )
        .unwrap();
    let rules = RuleSet::from_processed_rules(&second).unwrap();
    assert_eq!(rules.country_color_scheme("Americans"), 3);
    assert_eq!(
        rules
            .color_schemes
            .iter()
            .map(|scheme| scheme.name.as_str())
            .collect::<Vec<_>>(),
        ["LightGold", "Gold"]
    );
    let (_, trace) = second.into_ini_and_native_type_construction_trace();
    let after_reset = RulesLayerStack::new(IniFile::from_str(
        "[Colors]\nNewAccent=0,0,0\n[Countries]\n0=Americans\n\
             [Americans]\nColor=UnknownName\n",
    ))
    .process_with_fixed_art_and_registry_state(
        &IniFile::empty(),
        trace
            .into_registry_state_discarding_events()
            .destructive_reset(),
    )
    .unwrap();
    let rules = RuleSet::from_processed_rules(&after_reset).unwrap();
    assert_eq!(rules.country_color_scheme("Americans"), 0);
    assert_eq!(
        rules
            .color_schemes
            .iter()
            .map(|scheme| scheme.name.as_str())
            .collect::<Vec<_>>(),
        ["NewAccent"]
    );
}

#[test]
fn trigger_house_type_owner_uses_alias_then_id_and_native_signed_special() {
    let ini = IniFile::from_str(
        "[Countries]\n0=First\n1=Second\n2=Third\n\
             [First]\nName=Shared Alias\n\
             [Second]\nName=Shared Alias\n\
             [Third]\nName=Third Alias\n",
    );
    let rules = RuleSet::from_ini(&ini).expect("country aliases parse");

    assert_eq!(
        rules.trigger_house_type_index("shared alias"),
        Some(CountryIdx(0)),
        "duplicate aliases keep first registration order"
    );
    assert_eq!(
        rules.trigger_house_type_index("second"),
        Some(CountryIdx(1))
    );
    assert_eq!(
        rules.trigger_house_type_index("THIRD ALIAS"),
        Some(CountryIdx(2))
    );
    assert_eq!(
        rules.trigger_house_type_index("<none>"),
        Some(CountryIdx(0))
    );
    assert_eq!(rules.trigger_house_type_index("<random>"), None);
    assert_eq!(rules.trigger_house_type_index("missing"), None);
    assert_eq!(
        rules.scenario_country_name(Some("shared alias")),
        Some("First")
    );
    assert_eq!(rules.scenario_country_name(Some("second")), Some("Second"));
}

#[test]
fn gsi_02_13_ruleset_exposes_parsed_color_add_table() {
    let ini = IniFile::from_str(
        "[ColorAdd]\n\
             First=1,2,3\n\
             StrongGreen=0,63,0\n\
             BrightWhite=31,63,31\n",
    );
    let rules = RuleSet::from_ini(&ini).expect("ColorAdd rules parse");

    assert_eq!(rules.color_add.entries()[0].name.as_deref(), Some("First"));
    assert_eq!(rules.color_add.entries()[0].rgb, [1, 2, 3]);
    assert_eq!(
        rules.color_add.entries()[1].name.as_deref(),
        Some("StrongGreen")
    );
    assert_eq!(rules.color_add.entries()[1].rgb, [0, 63, 0]);
    assert_eq!(rules.color_add.entries()[2].rgb, [31, 63, 31]);
    assert_eq!(
        rules.color_add.entries()[15],
        crate::rules::color_add::ColorAddEntry::default()
    );
}

#[test]
fn ordered_country_side_members_do_not_allocate_unknown_country() {
    let ini = IniFile::from_str(
        "[Countries]\n0=Alpha\n\
             [Sides]\nGDI=Alpha,Beta\n\
             [Beta]\nSide=NewSide\nMultiplayPassive=yes\n",
    );
    let processed = RulesLayerStack::new(ini)
        .process()
        .expect("Side members process");
    let rules = RuleSet::from_processed_rules(&processed).expect("registered Country projects");

    assert_eq!(rules.country_index("Beta"), None);
    assert_eq!(rules.side_index("NewSide"), None);
    assert_eq!(rules.country_side_index("beta"), None);
    assert_eq!(rules.country_side_index("Alpha"), Some(SideIdx(0)));
    assert_eq!(processed.country_color_scheme("Beta"), None);
    assert_eq!(
        processed
            .native_type_construction_trace()
            .registry_state()
            .side_country_members("GDI"),
        Some([0].as_slice()),
        "ReadHouses4767C0 skips unknown Beta; its orphan body is never read",
    );
}

#[test]
fn ordered_country_side_failed_binding_keeps_the_live_vector_until_reset() {
    use crate::rules::process_owner::{NativeRulesProcessOwner, NativeScenarioRulesPrefix};

    let mut owner = NativeRulesProcessOwner::from_cold_start_sources(
        IniFile::from_str("[Countries]\n0=Alpha\n"),
        None,
        IniFile::empty(),
        std::sync::Arc::default(),
        Default::default(),
    )
    .expect("cold Rules owner");
    let broken = IniFile::from_str("[Countries]\n0=Alpha\n[Sides]\nBroken=<random>\n");
    let empty_map = IniFile::empty();
    let error = owner
        .load_scenario(
            NativeScenarioRulesPrefix::Campaign(Some(&broken)),
            &empty_map,
        )
        .err()
        .expect("native Country[-2] binding is outside admitted Rules sources");
    assert!(matches!(
        error,
        RulesError::InvalidValue { section, key, value, .. }
            if section == "Sides" && key == "Broken" && value == "-2"
    ));

    // This next real owner transition resolves the retained Side, then
    // expands its actual signed vector. Losing the failed pass's registry
    // or replacing its vector with empty would incorrectly succeed here.
    let probe = IniFile::from_str("[Sides]\nProbe=Broken\n");
    let error = owner
        .load_scenario(
            NativeScenarioRulesPrefix::Campaign(Some(&probe)),
            &empty_map,
        )
        .err()
        .expect("a failed Process retains its actual Side vector");
    assert!(matches!(
        error,
        RulesError::InvalidValue { section, key, value, .. }
            if section == "Sides" && key == "Probe" && value == "-2"
    ));

    let repair = IniFile::from_str("[Sides]\nBroken=Alpha\n");
    let loaded = owner
        .load_scenario(
            NativeScenarioRulesPrefix::Campaign(Some(&repair)),
            &empty_map,
        )
        .expect("the corrected vector reaches the native destructive reset");
    let (rules, _, _, _) = loaded.into_parts();
    assert_eq!(rules.country_index("Alpha"), Some(CountryIdx(0)));
    assert_eq!(rules.country_side_index("Alpha"), None);
    assert_eq!(rules.side_index("Broken"), None);
    assert_eq!(rules.side_index("Probe"), None);
}

/// NPATCH #2960 (NPExt changelog item 71): an organic VehicleType (dolphin,
/// squid) keeps the country's Cost*Mult but loses the FactoryPlant discount.
/// Native `TechnoTypeClass::Cost_Of` (0x00711F00) selects the slot by RTTI
/// only and has no organic arm.
#[test]
fn npatch_an_industrial_plant_does_not_discount_organic_vehicles() {
    let mut rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=DOLPHIN\n1=TANK\n\
         [InfantryTypes]\n[BuildingTypes]\n[AircraftTypes]\n\
         [DOLPHIN]\nCost=500\nOrganic=yes\n\
         [TANK]\nCost=500\n\
         [PLANT]\nFactoryPlant=yes\nUnitsCostBonus=0.75\n",
    ))
    .expect("organic cost fixture rules");
    let factors = HouseCostFactors {
        country: [NativeF32Bits::ONE; 5],
        factory_plant: [NativeF32Bits::from_bits(0.75_f32.to_bits()); 5],
    };
    let cost =
        |rules: &RuleSet, name: &str| rules.cost_of(rules.object(name).unwrap(), Some(&factors));
    assert_eq!(cost(&rules, "DOLPHIN"), 375, "stock discounts the dolphin");
    assert_eq!(cost(&rules, "TANK"), 375, "stock discounts the tank");
    rules.set_npatch_fixes_for_test(true);
    assert_eq!(
        cost(&rules, "DOLPHIN"),
        500,
        "the plant skips an organic unit"
    );
    assert_eq!(cost(&rules, "TANK"), 375, "the tank keeps its discount");
}
