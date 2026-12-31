use super::RuleSet;
use crate::rules::ini_parser::IniFile;
use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
use crate::rules::phobos_shields::shield_fixture_ini;

fn load(text: &str) -> RuleSet {
    RuleSet::from_ini(&IniFile::from_str(text)).expect("valid shield fixture")
}

fn digest(text: &str) -> u64 {
    load(text).shield_definition_hash()
}

fn source(ty: &str, wh: &str) -> String {
    shield_fixture_ini("Shield.Capacity=100", 200, ty, wh)
}

fn with_effects(enabled: bool, wh: &str) -> u64 {
    let switch = if enabled { "yes" } else { "no" };
    digest(&format!(
        "{}[Capabilities]\ncombat.shield.warheads={switch}\n",
        source("", wh)
    ))
}

#[test]
fn shield_aliases_layering_and_defaults_are_one_combat_definition() {
    let base = source("", "");
    let expected = digest(&base);
    for variant in [
        shield_fixture_ini("Strength=100", 200, "", ""),
        shield_fixture_ini("Strength=100\nShield.Capacity=100", 200, "", ""),
        source("InitialStrength=100\nApplyArmorMult=no", ""),
        source(
            "InitialStrength=200\nPassPercent=-0",
            "Shield.AbsorbPercent=1",
        ),
        base.replace("TestShield", "testSHIELD"),
        base.replace("Strength=200", "Strength=300"),
        format!("{base}[Capabilities]\ncombat.shield=yes\n"),
    ] {
        assert_eq!(expected, digest(&variant), "{variant}");
    }
    let mut layers = RulesLayerStack::new(IniFile::from_str(&shield_fixture_ini(
        "Strength=20",
        200,
        "",
        "",
    )));
    layers.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[TestShield]\nShield.Capacity=100\n"),
    );
    assert_eq!(
        expected,
        RuleSet::from_rules_layers(&layers)
            .unwrap()
            .shield_definition_hash()
    );
}

#[test]
fn shield_config_hash_preserves_source_and_adds_the_effective_payload() {
    let mut rules = load(&source("", ""));
    let original = rules.simulation_config_hash();
    let combat = rules.shield_definition_hash();
    rules.source_ini_hash ^= 1;
    assert_eq!(combat, rules.shield_definition_hash());
    assert_ne!(original, rules.simulation_config_hash());
    // Inject a single definition drift while retaining the original input
    // identity. A raw file digest alone cannot catch this difference.
    rules.source_ini_hash ^= 1;
    rules.shield_types = load(&shield_fixture_ini("Strength=101", 200, "", "")).shield_types;
    assert_ne!(combat, rules.shield_definition_hash());
    assert_ne!(original, rules.simulation_config_hash());
}

#[test]
fn disabled_and_unavailable_shields_ignore_dormant_rules() {
    let base = source("", "");
    let disabled = |s: &str| digest(&format!("{s}[Capabilities]\ncombat.shield=no\n"));
    assert_ne!(disabled(&base), digest(&base));
    assert_eq!(
        disabled(&base),
        disabled(&source("Respawn=0.5", "Shield.Penetrate=yes"))
    );
    assert_eq!(disabled(&base), disabled(""));
    let none = digest("[Capabilities]\ncombat.shield=yes\n");
    assert_eq!(
        none,
        digest(&shield_fixture_ini(
            "Strength=0",
            200,
            "Powered=yes",
            "Shield.Break=yes"
        ))
    );
    assert_ne!(none, digest(&base));
    assert_ne!(
        digest(&base),
        digest(&base.replace("ShieldType=TestShield", "ShieldType=Missing"))
    );
}

#[test]
fn presentation_only_rules_are_absent_from_the_combat_payload() {
    let visual = source(
        "Pips=1,2,3\nPips.Building=4,5,6\nPips.Building.Empty=7\nBracketDelta=8\n\
         ConditionYellow=0.9\nConditionRed=0.3\nTint.Color=80,90,100\nTint.Intensity=0.8\n\
         Tint.VisibleToHouses=owner\nHitFlash=yes\nHitAnim=Hit\nBreakAnim=Break\nRespawn.Anim=Restore",
        "",
    );
    let mut changed = load(&format!(
        "{visual}[AudioVisual]\nPips.Shield=3,2,1\nShield.ConditionYellow=0.8\nShield.ConditionRed=0.4\n"
    ));
    assert!(changed.shield_type("TestShield").unwrap().has_tint());
    let base = load(&source("", ""));
    assert_eq!(
        changed.shield_definition_hash(),
        base.shield_definition_hash()
    );
    changed.source_ini_hash = base.source_ini_hash;
    assert_eq!(
        changed.simulation_config_hash(),
        base.simulation_config_hash()
    );
}

#[test]
fn each_shield_combat_input_changes_the_digest() {
    let base = source("", "");
    let expected = digest(&base);
    for field in [
        "InitialStrength=30",
        "InheritArmorFromTechno=yes",
        "ApplyArmorMult=yes",
        "Powered=yes",
        "Respawn=0.5",
        "Respawn.Rate=0.2",
        "Respawn.RestartInCombat=no",
        "Respawn.RestartInCombatDelay=8",
        "SelfHealing=0.5",
        "SelfHealing.Rate=0.2",
        "SelfHealing.RestartInCombat=no",
        "SelfHealing.RestartInCombatDelay=8",
        "AbsorbOverDamage=yes",
        "ImmuneToBerserk=yes",
        "ImmuneToCrit=yes",
        "AbsorbPercent=0.8",
        "PassPercent=0.2",
        "ReceivedDamage.Minimum=3",
        "ReceivedDamage.Maximum=17",
    ] {
        assert_ne!(expected, digest(&source(field, "")), "{field}");
    }
    assert_ne!(expected, digest(&base.replace("Armor=none", "Armor=light")));
    let globals = "[CombatDamage]\nShieldApplyArmorMult=yes\n";
    assert_ne!(expected, digest(&format!("{base}{globals}")));
    assert_eq!(
        expected,
        digest(&format!("{}{globals}", source("ApplyArmorMult=no", "")))
    );
    let inherit = "InheritArmorFromTechno=yes\nInheritArmor.Allowed=TEST";
    let allowed = digest(&source(inherit, ""));
    assert_ne!(
        allowed,
        digest(&source(
            &format!("{inherit}\nInheritArmor.Disallowed=Test"),
            ""
        ))
    );
    assert_eq!(allowed, digest(&source(&format!("{inherit},test"), "")));
}

#[test]
fn only_effective_hit_rules_change_the_digest() {
    for enabled in [false, true] {
        let base = with_effects(enabled, "");
        for field in [
            "Shield.Penetrate=yes",
            "Shield.AbsorbPercent=0.4",
            "Shield.PassPercent=0.1",
            "Shield.ReceivedDamage.Minimum=2",
            "Shield.ReceivedDamage.Maximum=20",
            "Shield.ReceivedDamage.MinMultiplier=0.5",
            "Shield.ReceivedDamage.MaxMultiplier=0.5",
        ] {
            assert_ne!(base, with_effects(enabled, field), "{field}");
        }
        for ignored in [
            "Shield.Penetrate=yes\nShield.Penetrate.Types=NotDeclared",
            "Shield.AbsorbPercent=0.4\nShield.AffectTypes=NotDeclared",
            "Shield.ReceivedDamage.Maximum=2147483647",
            "Shield.Break=yes\nShield.AffectTypes=NotDeclared",
            "Shield.AttachTypes=NotDeclared",
            "Shield.ReplaceNonRespawning=yes",
        ] {
            assert_eq!(base, with_effects(enabled, ignored), "{ignored}");
        }
        for field in ["Shield.Break=yes", "Shield.AttachTypes=TestShield"] {
            assert_eq!(enabled, base != with_effects(enabled, field), "{field}");
        }
    }
    assert_ne!(with_effects(true, ""), with_effects(false, ""));
    assert_ne!(
        with_effects(true, "Shield.AttachTypes=TestShield"),
        with_effects(
            true,
            "Shield.AttachTypes=TestShield\nShield.ReplaceNonRespawning=yes"
        )
    );
    assert_eq!(
        with_effects(true, "Shield.Penetrate=yes\nShield.AffectTypes=TestShield"),
        with_effects(
            true,
            "Shield.Penetrate=yes\nShield.Penetrate.Types=TESTSHIELD,testshield"
        )
    );
    assert_eq!(
        with_effects(true, "Shield.ReceivedDamage.Maximum=10"),
        with_effects(
            true,
            "Shield.ReceivedDamage.Maximum=20\nShield.ReceivedDamage.MaxMultiplier=0.5"
        )
    );
}

#[test]
fn equivalent_recovery_points_share_a_digest_and_preserve_replacement_rules() {
    for (left, right) in [
        ("Respawn=0.5", "Respawn=50"),
        ("Respawn=110", "Respawn=100"),
        ("SelfHealing=0.25", "SelfHealing=25"),
        ("SelfHealing=-0.25", "SelfHealing=-25"),
    ] {
        assert_eq!(digest(&source(left, "")), digest(&source(right, "")));
    }
    assert_ne!(
        digest(&source("Respawn=0.001", "")),
        digest(&source("Respawn=0", "")),
    );
}
