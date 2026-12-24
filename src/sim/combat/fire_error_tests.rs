use super::*;
/// Retail `rulesmd.ini` through the production reader: the type flags and the
/// weapon flag GetFireError reads land on the stock types that author them.
#[test]
fn retail_fire_error_flags() {
    let Some(rules) = crate::rules::retail_ini_fixture::retail_rulesmd_rules() else {
        return;
    };
    let object = |name: &str| rules.object(name).unwrap_or_else(|| panic!("{name}"));
    // T14: the dogs and animals never attack Brutes, Yuri Prime, Mummies or
    // the Boomer.
    for natural in [
        "ADOG", "DOG", "YADOG", "YDOG", "COW", "ALL", "POLARB", "JOSH", "CAML",
    ] {
        assert!(object(natural).natural, "{natural}");
    }
    for unnatural in ["BRUTE", "YURIPR", "MUMY", "BSUB"] {
        assert!(object(unnatural).unnatural, "{unnatural}");
    }
    assert!(!object("E1").natural);
    // T13: berserk units spare the Chaos Drone.
    assert!(object("CAOS").berserk_friendly);
    // I6: only the Cosmonaut turns in flight; the Rocketeer does not.
    assert!(object("LUNR").jumpjet_turn);
    assert!(!object("JUMPJET").jumpjet_turn);
    // U8: only the Floating Disc's drain beam holds fire while moving.
    assert!(!rules.weapon("DiskDrain").unwrap().fire_while_moving);
    assert!(rules.weapon("DiskLaser").unwrap().fire_while_moving);
    // U7's key is unset in retail: every type keeps the constructor's yes.
    assert!(object("MTNK").mobile_fire);
}
