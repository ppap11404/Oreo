//! Native comparisons for a computer house's superweapon use
//! (`tools/superweapon_oracle.py` sections `ai_best_rally_target`,
//! `ai_try_fire`, `ai_ground_rally_point` and `ai_genetic_mutator`; `--check`
//! regenerates them), then the chain on retail rules.

use super::*;
/// Ares 10034C50 (hook 0x50CFAA): a cloaked enemy is worth nothing and is no
/// candidate, so the visible one wins whatever their values, and the cloaked
/// entry draws nothing (the single pick's `RandomRanged(0, 0)` draws none).
#[test]
fn ares_a_cloaked_rally_target_is_skipped_without_a_draw() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let entry = |cell, value, cloaked| RallyEntry {
        candidate: true,
        value,
        cell,
        in_playfield: true,
        cloaked,
    };
    let entries = [entry((5, 5), 900, true), entry((9, 9), 1, false)];
    let mut rng = SimRng::new(0x50CFAA);
    assert_eq!(
        pick_best_rally_target(&entries, &mut rng, true, false),
        (9, 9)
    );
    assert_eq!(rng.logical_state(), SimRng::new(0x50CFAA).logical_state());
}

/// The keys the chain reads, through the production reader on the retail
/// INIs: the AIIonCannon values (three of them commented out), the alert's
/// length and the IQ that fires; no retail building sets HoverPad=,
/// IsTemple= or IsPlug=, so those values never decide.
#[test]
fn retail_ai_fire_rules() {
    let Some(rules) = crate::rules::retail_ini_fixture::retail_unlayered_rules() else {
        return;
    };
    let values = &rules.general.ai_ion_cannon_values;
    let hundred = vec![100, 100, 100];
    let one = vec![1, 1, 1];
    assert_eq!(values.con_yard, hundred);
    assert_eq!(values.war_factory, hundred);
    assert_eq!(values.power, vec![60, 100, 100]);
    assert_eq!(values.tech_center, hundred);
    for list in [
        &values.engineer,
        &values.thief,
        &values.harvester,
        &values.mcv,
        &values.apc,
    ] {
        assert_eq!(list, &one);
    }
    assert_eq!(values.base_defense, vec![35, 35, 35]);
    assert!(values.plug.is_empty() && values.helipad.is_empty() && values.temple.is_empty());
    assert_eq!(rules.general.ai_super_defense_frames, 50);
    assert_eq!(rules.general.iq_super_weapons, 4);
    assert!(
        rules
            .all_objects()
            .all(|ty| !ty.hover_pad && !ty.is_temple && !ty.is_plug)
    );
}

/// NPatch (NPExt bug-fix changelog item 9, issue #2935): a fully cloaked
/// candidate no longer draws `RandomRanged(0, best + 10)` against the real
/// candidates — the AI super weapon skips it outright, draws nothing for it,
/// and fires at nothing when only cloaked entries remain.
#[test]
fn npatch_rally_target_skips_fully_cloaked_entries() {
    let real = RallyEntry {
        candidate: true,
        value: 4,
        cell: (5, 6),
        in_playfield: true,
        cloaked: false,
    };
    let cloaked_high = RallyEntry {
        candidate: true,
        value: 9,
        cell: (7, 8),
        in_playfield: true,
        cloaked: true,
    };
    let cloaked_only = RallyEntry {
        candidate: true,
        value: 9,
        cell: (7, 8),
        in_playfield: true,
        cloaked: true,
    };
    for seed in [1u64, 0x5EED, 0xDEAD_BEEF] {
        let mut rng = SimRng::new(seed);
        assert_eq!(
            pick_best_rally_target(&[real, cloaked_high], &mut rng, false, true),
            (5, 6),
            "seed {seed}"
        );
    }
    let mut rng = SimRng::new(7);
    let before = rng.native_state_hex();
    assert_eq!(
        pick_best_rally_target(&[cloaked_only], &mut rng, false, true),
        NO_CELL
    );
    assert_eq!(
        rng.native_state_hex(),
        before,
        "a skipped entry draws nothing"
    );
}

/// VERA's Tiberian Sun Ion Cannon (`Type=IonCannon`, docs/en/ts-ion-cannon.md)
/// is a type neither game.exe nor gamemd has: RA2 Mode's computers keep
/// firing it, as game.exe's switch leaves only the original types out.
#[test]
fn ra2_mode_keeps_veras_ion_cannon_arm() {
    for ra2 in [false, true] {
        assert_eq!(
            AiFireArm::of(SuperWeaponKind::IonCannon, false, ra2),
            AiFireArm::IonCannon,
            "RA2 Mode {ra2}"
        );
    }
    assert_eq!(
        AiFireArm::of(SuperWeaponKind::PsychicDominator, false, true),
        AiFireArm::None
    );
}
