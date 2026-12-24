//! ReadPip's frame/index trap through its production reader and type-pass owner.
use crate::rules::ini_parser::{IniFile, IniSection};
use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
use crate::rules::ruleset::RuleSet;

/// Ares replaces ReadPip (hook 0x004748A0): a missing value keeps the current
/// frame instead of reading it as a name index, and an integer is a frame.
#[test]
fn ares_read_pip_keeps_the_frame_and_takes_integers() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let mut section = IniSection::new("E1".to_owned());
    for (key, value) in [
        ("Named", "PersonBlue"),
        ("Number", "6"),
        ("Junk", "striped"),
    ] {
        section.set(key, value);
    }
    assert_eq!(section.read_pip("Missing", 7), 7);
    assert_eq!(section.read_pip("Named", 7), 11);
    assert_eq!(section.read_pip("Number", 7), 6);
    assert_eq!(section.read_pip("Junk", 7), 7);
}

/// NPatch item 88 / issue #2929: a keyless pass keeps the current frame; a
/// held name still scans and an unknown name still returns 1.
#[test]
fn npatch_read_pip_keeps_the_frame_without_a_key() {
    let _stock = crate::rules::ares_switch::read_ares_way(false);
    let mut section = IniSection::new("E1".to_owned());
    section.set("Named", "red");
    section.set("Junk", "junk");
    assert_eq!(section.read_pip_with("Missing", 3, true), 3);
    assert_eq!(section.read_pip_with("Missing", 11, true), 11);
    assert_eq!(section.read_pip_with("Named", 3, true), 4);
    assert_eq!(section.read_pip_with("Junk", 7, true), 1);
}

/// NPatch item 88 / issue #2929: the per-game master switch, not a build
/// feature, keeps both pip frames across a keyless later Rules pass.
#[test]
fn npatch_keeps_pips_across_keyless_rules_passes() {
    let with_npatch = || {
        let mut stack = RulesLayerStack::new(IniFile::from_str(
            "[General]\nNPatch=yes\n[InfantryTypes]\n0=E1\n\
             [E1]\nPip=white\nOccupyPip=PersonBlue\n",
        ));
        stack.push(
            RulesLayerKind::GameMode,
            IniFile::from_str("[E1]\nStrength=100\n"),
        );
        stack.process().unwrap()
    };
    let rules = RuleSet::from_processed_rules(&with_npatch()).unwrap();
    let infantry = rules.object("E1").unwrap();
    assert_eq!((infantry.pip(), infantry.occupy_pip()), (3, 11));

    let mut stock = RulesLayerStack::new(IniFile::from_str(
        "[InfantryTypes]\n0=E1\n[E1]\nPip=white\nOccupyPip=PersonBlue\n",
    ));
    stock.push(
        RulesLayerKind::GameMode,
        IniFile::from_str("[E1]\nStrength=100\n"),
    );
    let rules = RuleSet::from_processed_rules(&stock.process().unwrap()).unwrap();
    let infantry = rules.object("E1").unwrap();
    assert_eq!((infantry.pip(), infantry.occupy_pip()), (4, 1));
}
