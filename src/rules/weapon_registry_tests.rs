//! Action42 consumes the existing process-resident Weapon family by ordinal.
//! Numeric/reference goldens are from original771C70/772080 execution; the
//! retained-state and safe-admission checks exercise the production Rules owner.
use super::*;
use crate::rules::ruleset::RuleSet;
#[test]
fn ambiguous_truncated_weapon_or_warhead_refuses_only_the_ordinal_slot() {
    // Explicit Rust safety boundary for issue1784, not native aliasing parity.
    let prefix = "ABCDEFGHIJKLMNOPQRSTUVWX";
    for (registry, first, second) in [
        ("", format!("{prefix}A"), format!("{prefix}B")),
        (
            &format!("[Warheads]\n0={prefix}A\n1={prefix}B\n"),
            "First".to_owned(),
            "Second".to_owned(),
        ),
    ] {
        let pass = IniFile::from_str(&format!(
            "{registry}[VehicleTypes]\n0=CarrierA\n1=CarrierB\n2=CarrierC\n\
             [CarrierA]\nPrimary={first}\n[CarrierB]\nPrimary={second}\n\
             [CarrierC]\nPrimary=Unrelated\n\
             [First]\nWarhead={prefix}\n[Second]\nWarhead={prefix}\n",
        ));
        let rules = RuleSet::from_ini(&pass).unwrap();
        assert!(rules.weapon_by_array_index(0).is_none());
        assert!(rules.weapon_by_array_index(1).is_none());
        assert_eq!(rules.weapon_by_array_index(2).unwrap().id, "Unrelated");
    }
}
