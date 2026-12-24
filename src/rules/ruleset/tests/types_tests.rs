//! Tests of the type registries, name and handle lookups, ART merging and
//! the bounds on out-of-range rules numbers.

use super::*;

#[test]
fn ares_emp_ai_global_mission_uses_production_layers_and_config_hash() {
    use crate::rules::{
        mission_data::MissionType,
        native_processing::{RulesLayerKind, RulesLayerStack},
    };
    for ares_way in [false, true] {
        let _ares = crate::rules::ares_switch::read_ares_way(ares_way);
        let root = "[VehicleTypes]\n0=TANK\n[TANK]\nStrength=400\n[CombatDamage]\nEMPAIRecoverMission=Guard\n";
        let make = |language: &str| {
            let mut layers = RulesLayerStack::new(IniFile::from_str(root));
            layers.push(
                RulesLayerKind::LangRule,
                IniFile::from_str(&format!("[CombatDamage]\nEMPAIRecoverMission={language}\n")),
            );
            layers.push(
                RulesLayerKind::GameMode,
                IniFile::from_str("[CombatDamage]\nEMPAIRecoverMission=junk\n"),
            );
            layers.push(
                RulesLayerKind::Scenario,
                IniFile::from_str("[CombatDamage]\nEMPAIRecoverMission=\n"),
            );
            RuleSet::from_processed_rules(&layers.process().unwrap()).unwrap()
        };
        let rules = make("Area Guard");
        let expected = ares_way.then_some(MissionType::AreaGuard);
        assert_eq!(rules.ares_emp_ai_recover_mission(), expected);
        let retained_hash = rules.simulation_config_hash();
        let mut changed = make("Hunt");
        // Source identity deliberately includes layer history, even when the
        // final merged text agrees. Normalize only this private test input to
        // isolate the retained extension state in the compatibility hash.
        assert_ne!(rules.source_ini_hash(), changed.source_ini_hash());
        changed.source_ini_hash = rules.source_ini_hash;
        assert_eq!(
            changed.ares_emp_ai_recover_mission(),
            ares_way.then_some(MissionType::Hunt)
        );
        assert_eq!(retained_hash == changed.simulation_config_hash(), !ares_way);
        let fresh = RuleSet::from_processed_rules(
            &RulesLayerStack::new(IniFile::from_str(
                "[VehicleTypes]\n0=TANK\n[TANK]\nStrength=400\n",
            ))
            .process()
            .unwrap(),
        )
        .unwrap();
        assert!(
            fresh.ares_emp_ai_recover_mission().is_none(),
            "new RulesClass constructor"
        );
    }
}

#[test]
fn registry_only_warhead_loads_through_rules_layer_stack() {
    let mut layers = RulesLayerStack::new(IniFile::from_str("[General]\n"));
    layers.push(
        RulesLayerKind::Scenario,
        IniFile::from_str(
            "[Warheads]\n\
                 0=RegistryOnlyWH\n\
                 [RegistryOnlyWH]\n\
                 CellSpread=2\n\
                 PercentAtMax=.5\n\
                 Verses=100%,90%,80%,70%,60%,50%,40%,30%,20%,10%,0%\n",
        ),
    );

    let rules = RuleSet::from_rules_layers(&layers).expect("layered registry-only rules parse");
    assert_eq!(
        rules.weapon_count(),
        0,
        "the fixture must not smuggle the warhead in through a weapon"
    );
    assert_eq!(rules.warhead_count(), 1);

    let lower = rules
        .warhead("registryonlywh")
        .expect("scenario-created registry warhead resolves case-insensitively");
    let mixed = rules
        .warhead("RegistryOnlyWh")
        .expect("mixed-case registry warhead lookup resolves");
    assert!(std::ptr::eq(lower, mixed));
    assert_eq!(lower.id, "RegistryOnlyWH");
    assert_eq!(lower.percent_at_max_f64, 0.5);
    let expected = [1.0, 0.9, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.2, 0.1, 0.0];
    for (name, expected) in crate::rules::armor::RETAIL_ARMOR_NAMES
        .into_iter()
        .zip(expected)
    {
        let actual = f64::from_bits(
            lower
                .interaction(crate::rules::armor::armor_index(name))
                .multiplier()
                .bits(),
        );
        assert!((actual - expected).abs() < 1e-9);
    }
}

#[test]
fn harvester_scan_radii_use_defaults_when_missing() {
    let ini = IniFile::from_str(
        "[InfantryTypes]\n\
             [VehicleTypes]\n\
             [AircraftTypes]\n\
             [BuildingTypes]\n\
             [General]\n\
             FixtureOnly=1\n",
    );
    let rules = RuleSet::from_ini(&ini).expect("Should parse");
    // The RulesClass constructor's leptons (`0x00667638`, `0x00667642`).
    assert_eq!(rules.general.tiberium_short_scan, 0x600);
    assert_eq!(rules.general.tiberium_long_scan, 0x2000);
    assert_eq!(rules.general.harvester_load_rate, 2);
    assert_eq!(rules.general.slave_miner_short_scan, 0x500);
    assert_eq!(rules.general.slave_miner_slave_scan, 0x1000);
    assert_eq!(rules.general.slave_miner_long_scan, 0x5000);
    assert_eq!(rules.general.slave_miner_scan_correction, 0x300);
    assert_eq!(rules.general.slave_miner_kick_frame_delay, 0x7FFF_FFFF);
    assert_eq!(rules.general.approach_target_reset_multiplier, 1);
    assert_eq!(rules.general.harvester_too_far_distance, 5);
    assert_eq!(rules.general.maximum_queued_objects, 5);
    assert_eq!(rules.general.chrono_harv_too_far_distance, 50);
    assert_eq!(rules.general.purifier_bonus.bits(), 0x3E80_0000);
}

/// ReadDouble -> FSTP float retains the exact stored binary32, including
/// fractions that neither whole percent nor PPM represent exactly.
#[test]
fn purifier_bonus_keeps_fractional_precision() {
    let ini = IniFile::from_str(
        "[InfantryTypes]\n\
             [VehicleTypes]\n\
             [AircraftTypes]\n\
             [BuildingTypes]\n\
             [General]\n\
             PurifierBonus=.333\n",
    );
    let rules = RuleSet::from_ini(&ini).expect("Should parse");
    assert_eq!(rules.general.purifier_bonus.bits(), 0x3EAA_7EFA);
    assert_ne!(rules.general.purifier_bonus.bits(), 0x3EA8_F5C2);
}

fn make_particle_test_rules(extra: &str) -> String {
    // Minimal rules that load into a RuleSet — empty registries for the
    // unit categories so RuleSet::from_ini doesn't reject the input.
    format!(
        "\
[General]
BuildSpeed=0.75
MultipleFactory=0.7
LowPowerPenaltyModifier=1.25
MinLowPowerProductionSpeed=0.4
MaxLowPowerProductionSpeed=0.85

[InfantryTypes]
[VehicleTypes]
[AircraftTypes]
[BuildingTypes]

{extra}",
    )
}

#[test]
fn factory_resolves_holds_what() {
    let extra = "\
[Particles]
1=Smoke1

[ParticleSystems]
1=BigSmoke

[BigSmoke]
HoldsWhat=Smoke1
BehavesLike=Smoke

[Smoke1]
BehavesLike=Smoke
";
    let ini = IniFile::from_str(&make_particle_test_rules(extra));
    let rs = RuleSet::from_ini(&ini).unwrap();
    let s = rs.ps_type_id_by_name("BigSmoke").unwrap();
    let p = rs.p_type_id_by_name("Smoke1").unwrap();
    assert_eq!(rs.particle_system_type(s).holds_what, Some(p));
}
