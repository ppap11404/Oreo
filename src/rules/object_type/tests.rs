//! Object type reader tests: retail and layered rules.ini reads of object
//! keys through `ObjectType::from_ini_section` and `RuleSet`.

#[test]
fn half_damage_smoke_location_retains_stock_battle_building_values() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let authored = retail
        .authored_rules
        .section("GAREFN")
        .expect("stock Allied refinery section");
    assert_eq!(
        authored.read_coord3("HalfDamageSmokeLocation1", [9, 9, 9]),
        [0, 0, 0]
    );
    assert!(!authored.is_present("HalfDamageSmokeLocation2"));

    let building = retail
        .rules
        .object("GAREFN")
        .expect("stock Allied refinery BuildingType");
    assert_eq!(building.category, super::ObjectCategory::Building);
    assert_eq!(building.half_damage_smoke_location1, [0, 0, 0]);
    assert_eq!(building.half_damage_smoke_location2, [0, 0, 0]);
}

#[test]
fn half_damage_smoke_location_retains_native_current_values_across_rules_layers() {
    use crate::rules::ini_parser::IniFile;
    use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
    use crate::rules::ruleset::RuleSet;

    let mut layers = RulesLayerStack::new(IniFile::from_str(
        "[BuildingTypes]\n0=HUT\n[VehicleTypes]\n0=HUTVEH\n[HUT]\nHalfDamageSmokeLocation1=11,22,33\n\
         HalfDamageSmokeLocation2=-4,5,6\n[HUTVEH]\n\
         HalfDamageSmokeLocation1=91,92,93\nHalfDamageSmokeLocation2=-94,95,96\n",
    ));
    layers.push(
        RulesLayerKind::GameMode,
        IniFile::from_str("[HUT]\nHalfDamageSmokeLocation1=-7,8,9\n"),
    );
    layers.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[HUT]\nStrength=100\n"),
    );

    let rules = RuleSet::from_rules_layers(&layers).expect("production layered rules");
    let building = rules.object("HUT").expect("registered BuildingType");
    assert_eq!(building.half_damage_smoke_location1, [-7, 8, 9]);
    assert_eq!(building.half_damage_smoke_location2, [-4, 5, 6]);
    let vehicle = rules.object("HUTVEH").expect("registered VehicleType");
    assert_eq!(vehicle.category, super::ObjectCategory::Vehicle);
    assert_eq!(vehicle.half_damage_smoke_location1, [0; 3]);
    assert_eq!(vehicle.half_damage_smoke_location2, [0; 3]);
}

#[test]
fn invisible_in_game_forces_building_flags_and_retains_them_across_layers() {
    use crate::rules::ini_parser::IniFile;
    use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
    use crate::rules::ruleset::RuleSet;

    let mut layers = RulesLayerStack::new(IniFile::from_str(
        "[BuildingTypes]\n0=HIDDEN\n[VehicleTypes]\n0=VISIBLE\n\
         [HIDDEN]\nInvisible=no\nInvisibleInGame=yes\nRadarVisible=yes\n\
         [VISIBLE]\nInvisible=no\nInvisibleInGame=yes\nRadarVisible=yes\n",
    ));
    let flags = |layers: &RulesLayerStack, name: &str| {
        let rules = RuleSet::from_rules_layers(layers).unwrap();
        let object = rules.object(name).unwrap();
        (
            object.invisible_in_game,
            object.invisible,
            object.radar_visible,
        )
    };
    assert_eq!(flags(&layers, "HIDDEN"), (true, true, false));
    assert_eq!(flags(&layers, "VISIBLE"), (true, false, true));

    // Clearing the building-only key does not undo earlier derived writes.
    // Invalid base-reader values retain those writes as their defaults.
    layers.push(
        RulesLayerKind::GameMode,
        IniFile::from_str(
            "[HIDDEN]\nInvisibleInGame=no\nInvisible=invalid\nRadarVisible=invalid\n",
        ),
    );
    assert_eq!(flags(&layers, "HIDDEN"), (false, true, false));
    layers.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[HIDDEN]\nInvisible=no\nRadarVisible=yes\n"),
    );
    assert_eq!(flags(&layers, "HIDDEN"), (false, false, true));

    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")
    else {
        return;
    };
    let lamp = retail.rules.object("INGALITE").unwrap();
    assert!(lamp.invisible_in_game && lamp.invisible);
    assert!(!lamp.radar_visible);
}

/// `RevealToAll=` through the production reader on the retail layers.
#[test]
#[ignore = "slow; run when changing what it covers"]
fn reveal_to_all_reads_the_seven_stock_types() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")
    else {
        return;
    };
    let mut types: Vec<_> = retail
        .rules
        .all_objects()
        .filter(|object| object.reveal_to_all)
        .map(|object| object.id.as_str())
        .collect();
    types.sort_unstable();
    assert_eq!(
        types,
        [
            "GACSPH", "GADUMY", "GAWEAT", "NAIRON", "NAMISL", "YAGNTC", "YAPPET"
        ]
    );
}

use super::*;
use crate::rules::ini_parser::IniFile;

/// Phobos `UnitTypeExt`'s three `OreGathering.*` vectors through the
/// production layered reader: an absent key retains the whole list, a
/// present one replaces it, and an `Anims=` token the AnimType array lacks
/// drops out instead of holding a null slot.
#[test]
#[cfg(feature = "phobos")]
fn ore_gathering_lists_replace_retain_and_drop_unknown_anims() {
    use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
    use crate::rules::ruleset::RuleSet;

    let base = IniFile::from_str(
        "[VehicleTypes]\n0=HARV\n[Animations]\n0=GATHA\n\
         [HARV]\nHarvester=yes\nOreGathering.Anims=GATHA,NOPE,GATHB\n\
         OreGathering.Tiberiums=0,1\nOreGathering.FramesPerDir=10,20\n",
    );
    let rules = RuleSet::from_rules_layers(&RulesLayerStack::new(base))
        .expect("authored phobos gather lists");
    let gathering = rules.object("HARV").expect("HARV").ore_gathering();
    assert_eq!(gathering.anims, ["GATHA"], "the unknown token drops out");
    assert_eq!(gathering.tiberiums, [0, 1]);
    assert_eq!(gathering.frames_per_dir, [10, 20]);

    let mut layers = RulesLayerStack::new(IniFile::from_str(
        "[VehicleTypes]\n0=HARV\n[Animations]\n0=GATHA\n\
         [HARV]\nHarvester=yes\nOreGathering.Anims=GATHA\n\
         OreGathering.Tiberiums=0,1\nOreGathering.FramesPerDir=10,20\n",
    ));
    layers.push(
        RulesLayerKind::GameMode,
        IniFile::from_str("[HARV]\nOreGathering.Tiberiums=2\n"),
    );
    let rules = RuleSet::from_rules_layers(&layers).expect("layered phobos gather lists");
    let gathering = rules.object("HARV").expect("HARV").ore_gathering();
    assert_eq!(gathering.tiberiums, [2], "the named list replaces");
    assert_eq!(gathering.frames_per_dir, [10, 20], "the others retain");

    let stock = RuleSet::from_rules_layers(&RulesLayerStack::new(IniFile::from_str(
        "[VehicleTypes]\n0=HARV\n[HARV]\nHarvester=yes\n",
    )))
    .expect("stock harvester rules");
    assert_eq!(
        stock.object("HARV").expect("HARV").ore_gathering(),
        &crate::rules::object_type::PhobosOreGathering::default(),
        "a type authoring none keeps every empty list"
    );
}

#[test]
fn weapon_count_stops_at_the_vera_bound() {
    let rules = crate::rules::ruleset::RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=GUN\n[GUN]\nTurretCount=1\nWeaponCount=5000\nWeapon1=AG1\n",
    ))
    .unwrap();
    let gun = rules.object("GUN").unwrap();
    assert_eq!(gun.weapon_count, WEAPON_COUNT_LIMIT);
    assert_eq!(gun.weapon_list[0].as_deref(), Some("AG1"));
}

#[test]
fn retail_mtnk_and_e1_sizes_read_through_battle_layers() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")
    else {
        return;
    };

    assert_eq!(retail.rules.object("MTNK").unwrap().size, 3.0);
    assert_eq!(retail.rules.object("E1").unwrap().size, 1.0);
}

#[test]
fn turret_spins_reads_constructor_default_and_rule_layer_overrides() {
    use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
    use crate::rules::ruleset::RuleSet;

    let mut layers = RulesLayerStack::new(IniFile::from_str(
        "[VehicleTypes]\n0=DISK\n[DISK]\nTurret=yes\n",
    ));
    assert!(
        !RuleSet::from_rules_layers(&layers)
            .unwrap()
            .object("DISK")
            .unwrap()
            .turret_spins
    );

    for (kind, patch, expected) in [
        (RulesLayerKind::LangRule, "TurretSpins=yes", true),
        (RulesLayerKind::GameMode, "TurretSpins=malformed", true),
        (RulesLayerKind::Scenario, "TurretSpins=no", false),
        (RulesLayerKind::Scenario, "TurretSpins=yes", true),
    ] {
        layers.push(kind, IniFile::from_str(&format!("[DISK]\n{patch}\n")));
        let rules = RuleSet::from_rules_layers(&layers).unwrap();
        assert_eq!(
            rules.object("DISK").unwrap().turret_spins,
            expected,
            "{patch}"
        );
    }
}

/// The production rules reader on the stock battle source stack. DISK is
/// the authored `TurretSpins=yes` type; an ordinary tank remains the
/// default-false control.
#[test]
fn retail_flying_disk_turret_spins_reads_from_battle_rules_layers() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")
    else {
        return;
    };
    assert!(retail.rules.object("DISK").unwrap().turret_spins);
    assert!(!retail.rules.object("MTNK").unwrap().turret_spins);
}

#[test]
fn techno_category_retains_stock_battle_values() {
    let Some(battle) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };

    assert_eq!(
        battle.rules.object("E1").expect("stock E1").techno_category,
        TechnoTypeCategory::Soldier
    );
    assert_eq!(
        battle
            .rules
            .object("MTNK")
            .expect("stock MTNK")
            .techno_category,
        TechnoTypeCategory::ArmoredFightingVehicle
    );
}

#[test]
#[ignore = "slow; CI runs it"]
fn techno_category_uses_native_names_and_current_default_per_pass() {
    use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
    use crate::rules::ruleset::RuleSet;

    let Some(battle) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let mut layers = RulesLayerStack::new((*battle.authored_rules).clone());
    layers.push(
        RulesLayerKind::GameMode,
        IniFile::from_str("[E1]\nCategory=Armored Fighting Vehicle\n[MTNK]\nCategory=AFV\n"),
    );
    let named = RuleSet::from_rules_layers(&layers).expect("production Category pass");
    assert_eq!(
        named.object("E1").expect("registered E1").techno_category,
        TechnoTypeCategory::ArmoredFightingVehicle
    );
    assert_eq!(
        named
            .object("MTNK")
            .expect("registered MTNK")
            .techno_category,
        TechnoTypeCategory::ArmoredFightingVehicle
    );

    layers.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[E1]\nCost=1\n[MTNK]\nCategory=not-a-native-category\n"),
    );
    let missing_and_unknown =
        RuleSet::from_rules_layers(&layers).expect("production Category boundaries");
    assert_eq!(
        missing_and_unknown
            .object("E1")
            .expect("registered E1")
            .techno_category,
        TechnoTypeCategory::ArmoredFightingVehicle
    );
    assert_eq!(
        missing_and_unknown
            .object("MTNK")
            .expect("registered MTNK")
            .techno_category,
        TechnoTypeCategory::Unknown
    );

    layers.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[E1]\nCategory=not-a-native-category\n[MTNK]\nCost=1\n"),
    );
    let unknown = RuleSet::from_rules_layers(&layers).expect("production layered Category");
    assert_eq!(
        unknown.object("E1").expect("registered E1").techno_category,
        TechnoTypeCategory::Unknown
    );
    assert_eq!(
        unknown
            .object("MTNK")
            .expect("registered MTNK")
            .techno_category,
        TechnoTypeCategory::Unknown
    );
}

#[test]
fn health_bar_switches_bind_and_open_the_phobos_switch() {
    use crate::rules::ini_parser::IniFile;
    use crate::rules::ruleset::RuleSet;

    let stock = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=TEST\n[TEST]\nStrength=100\n",
    ))
    .expect("stock object");
    let stock = stock.object("TEST").expect("stock TEST");
    assert!(!stock.health_bar_permanent());
    assert!(!stock.health_bar_hide());
    assert!(!stock.health_bar_hide_pips());
    assert!(!stock.health_bar_permanent_pip_scale());

    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=TEST\n[TEST]\nStrength=100\n\
         HealthBar.Permanent=yes\nHealthBar.Hide=yes\n\
         HealthBar.HidePips=yes\nHealthBar.Permanent.PipScale=yes\n",
    ))
    .expect("health bar switches");
    assert!(rules.phobos(), "a HealthBar key opens the runtime switch");
    let object = rules.object("TEST").expect("TEST");
    assert!(object.health_bar_permanent());
    assert!(object.health_bar_hide());
    assert!(object.health_bar_hide_pips());
    assert!(object.health_bar_permanent_pip_scale());
}
