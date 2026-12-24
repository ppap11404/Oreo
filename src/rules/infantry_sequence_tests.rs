//! Tests for infantry animation sequence parsing from art.ini.

use super::*;
use crate::rules::ini_parser::IniFile;

#[test]
fn test_parse_sequence_value_with_facing_hint() {
    let entry: InfantrySequenceEntry =
        parse_sequence_value("56,15,0,S").expect("Should parse Idle1=56,15,0,S");
    assert_eq!(entry.start_frame, 56);
    assert_eq!(entry.frames_per_facing, 15);
    assert_eq!(entry.facings, 0);
    assert_eq!(entry.facing_hint, Some(FacingHint::S));
}

#[test]
fn test_parse_sequence_value_invalid_number() {
    assert_eq!(
        parse_sequence_value("abc,6,6").unwrap(),
        InfantrySequenceEntry::default()
    );
    assert_eq!(
        parse_sequence_value("8,xyz,6").unwrap(),
        InfantrySequenceEntry {
            start_frame: 8,
            ..InfantrySequenceEntry::default()
        }
    );
}

#[test]
fn test_sequence_kind_from_ini_key_core_mappings() {
    assert_eq!(
        sequence_kind_from_ini_key("Ready"),
        Some(SequenceKind::Stand)
    );
    assert_eq!(
        sequence_kind_from_ini_key("Guard"),
        Some(SequenceKind::Stand)
    );
    assert_eq!(sequence_kind_from_ini_key("Walk"), Some(SequenceKind::Walk));
    assert_eq!(
        sequence_kind_from_ini_key("FireUp"),
        Some(SequenceKind::Attack)
    );
    assert_eq!(
        sequence_kind_from_ini_key("Idle1"),
        Some(SequenceKind::Idle1)
    );
    assert_eq!(sequence_kind_from_ini_key("Die1"), Some(SequenceKind::Die1));
    assert_eq!(sequence_kind_from_ini_key("Die5"), Some(SequenceKind::Die5));
    assert_eq!(
        sequence_kind_from_ini_key("Prone"),
        Some(SequenceKind::Prone)
    );
    assert_eq!(
        sequence_kind_from_ini_key("Crawl"),
        Some(SequenceKind::Crawl)
    );
    assert_eq!(
        sequence_kind_from_ini_key("FireProne"),
        Some(SequenceKind::FireProne)
    );
    assert_eq!(sequence_kind_from_ini_key("Down"), Some(SequenceKind::Down));
    assert_eq!(sequence_kind_from_ini_key("Up"), Some(SequenceKind::Up));
    assert_eq!(
        sequence_kind_from_ini_key("Cheer"),
        Some(SequenceKind::Cheer)
    );
    assert_eq!(
        sequence_kind_from_ini_key("Paradrop"),
        Some(SequenceKind::Paradrop)
    );
    assert_eq!(
        sequence_kind_from_ini_key("Panic"),
        Some(SequenceKind::Panic)
    );
}

/// The playback speeds those ids actually buy, for the rows that were wrong.
///
/// `SecondaryFire` is the one with teeth: the shot leaves the weapon on a named
/// frame of the sequence, so a delay of 3 instead of 1 tripled the time a Brute
/// needed to land each building smash.
#[test]
fn corrected_action_ids_give_the_native_frame_delays() {
    let expected: &[(SequenceKind, u16, bool)] = &[
        (SequenceKind::SecondaryFire, 1, false),
        (SequenceKind::SecondaryProne, 1, false),
        (SequenceKind::WetAttack, 1, false),
        (SequenceKind::WetIdle1, 3, true),
        (SequenceKind::WetIdle2, 3, true),
        (SequenceKind::Hover, 2, true),
        (SequenceKind::Fly, 1, false),
        (SequenceKind::FireFly, 1, false),
        (SequenceKind::Cheer, 3, true),
        (SequenceKind::Paradrop, 1, false),
        (SequenceKind::Panic, 4, false),
        // Unmoved rows, to catch a renumbering that overshoots.
        (SequenceKind::Walk, 3, false),
        (SequenceKind::Attack, 1, false),
        (SequenceKind::Idle1, 3, true),
        (SequenceKind::Idle2, 3, true),
        (SequenceKind::Prone, 6, false),
    ];
    for &(kind, delay, normalized) in expected {
        assert_eq!(action_timing(kind), (delay, normalized), "{kind:?} timing");
    }
}

/// ReadSequenceData runs at the end of every reached InfantryType ReadINI
/// (`0x0052473A`) and appends without resetting the record's sounds.
#[test]
fn sequence_bank_retains_partial_image_reads_and_saved_records() {
    use crate::rules::process_owner::{NativeRulesProcessOwner, NativeScenarioRulesPrefix};
    use crate::rules::sound_ini::SoundRegistry;
    use std::sync::Arc;
    let root = IniFile::from_str("[InfantryTypes]\n0=TEST\n[TEST]\nImage=A\n");
    let art = IniFile::from_str(
        "[A]\nSequence=First\n[First]\nWalk=8,6,6,S\nWalkSounds=2 First\n\
         [B]\nSequence=Second\n[Second]\nWalk=100\nWalkSounds=3 Second\n[C]\n",
    );
    let mut owner = NativeRulesProcessOwner::from_cold_start_sources(
        root,
        None,
        art,
        Arc::new(SoundRegistry::from_ini(&IniFile::from_str(
            "[SoundList]\n0=First\n1=Second\n",
        ))),
        Arc::default(),
    )
    .unwrap();
    let layer = IniFile::from_str("[TEST]\nImage=B\n");
    let (rules, _, _, _) = owner
        .load_scenario(NativeScenarioRulesPrefix::Campaign(None), &layer)
        .unwrap()
        .into_parts();
    let walk = rules
        .animation_sequence("TEST")
        .unwrap()
        .infantry_action(3)
        .unwrap();
    assert_eq!(
        (walk.start_frame, walk.frames_per_facing, walk.facings),
        (100, 6, 6)
    );
    assert_eq!(walk.facing_hint, Some(FacingHint::S));
    let bytes = crate::util::save_codec::serialize(owner.saved_scenario_rules().unwrap()).unwrap();
    owner.install_saved_scenario_rules(crate::util::save_codec::deserialize(&bytes).unwrap());
    let saved = owner
        .project_saved_scenario_rules(owner.saved_scenario_rules().unwrap())
        .unwrap();
    assert_eq!(
        saved.animation_sequence("TEST").unwrap().infantry_action(3),
        Some(walk)
    );
    let cues: Vec<_> = saved
        .object("TEST")
        .unwrap()
        .sequence_sounds(3)
        .map(|cue| (cue.frame, cue.sound_id.as_str()))
        .collect();
    assert_eq!(cues, [(2, "First"), (3, "Second")]);
}
