//! TechnoType's shared signed Ammo/InitialAmmo/PipWrap reader projections.
use crate::rules::ini_parser::IniFile;
use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
use crate::rules::ruleset::RuleSet;

#[test]
fn signed_ammo_readers_keep_current_defaults_through_production_passes() {
    // Constructor710D40/7110E6/7110EC and ReadInt714188/71475B/714775.
    // ReadInt owns decimal/hex/empty semantics; these exercise projection
    // and admitted/missing-key passes, rather than adding another parser.
    let mut layers = RulesLayerStack::new(IniFile::from_str(
        "[AircraftTypes]\n0=ORCA\n[ORCA]\nPipWrap=-1\nInitialAmmo=-2\nAmmo=2147483647\n",
    ));
    for (kind, patch, expected) in [
        (
            RulesLayerKind::LangRule,
            "[OTHER]\nPipWrap=99\n",
            (-1, -2, i32::MAX),
        ),
        (
            RulesLayerKind::GameMode,
            "[ORCA]\npipwrap=12\nStrength=150\n",
            (-1, -2, i32::MAX),
        ),
        (
            RulesLayerKind::Scenario,
            "[ORCA]\nPipWrap=$80000000\nInitialAmmo=-2147483648\nAmmo=-1\n",
            (i32::MIN, i32::MIN, -1),
        ),
        // Physical empty values are omitted by the INI loader, so these
        // admitted fields retain their current values.
        (
            RulesLayerKind::Scenario,
            "[ORCA]\nPipWrap=\nInitialAmmo=\nAmmo=\n",
            (i32::MIN, i32::MIN, -1),
        ),
        (
            RulesLayerKind::Scenario,
            "[ORCA]\nPipWrap=invalid\nInitialAmmo=invalid\nAmmo=invalid\n",
            (0, 0, 0),
        ),
    ] {
        layers.push(kind, IniFile::from_str(patch));
        let rules = RuleSet::from_rules_layers(&layers).unwrap();
        let object = rules.object("ORCA").unwrap();
        assert_eq!(
            (object.pip_wrap(), object.initial_ammo, object.ammo),
            expected,
            "{kind:?}: {patch}"
        );
    }
}

/// Ares TechnoTypeClass_GetPipMax_MindControl (1004B910, hook 0x7162B0):
/// a MindControl pip scale counts the first MindControl weapon's Damage,
/// here the secondary's, where stock reads the primary's.
#[test]
fn ares_mind_control_pips_take_the_mind_control_weapon() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[InfantryTypes]\n0=PSI\n[PSI]\nPipScale=MindControl\nPrimary=Gun\nSecondary=Mind\n\
         [Gun]\nDamage=25\nWarhead=AP\n[Mind]\nDamage=3\nWarhead=MC\n\
         [AP]\nVerses=100%\n[MC]\nMindControl=yes\n",
    ))
    .unwrap();
    assert_eq!(rules.object("PSI").unwrap().pip_max(&rules), 3);
}
