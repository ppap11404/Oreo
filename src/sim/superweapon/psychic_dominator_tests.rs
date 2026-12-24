//! The Psychic Dominator (`psychic_dominator`): its native comparisons
//! against `tools/superweapon_oracle.json` (`psydom_process`,
//! `psydom_start`, `update_lighting`, `ambient_step`,
//! `dominator_lighting_read`; `--check` regenerates them), and a strike on
//! retail rules through production frames.

use super::chronosphere_tests::{charge_super, retail_rules_binding, step, world_with};
use crate::rules::ruleset::RuleSet;
use crate::rules::superweapon_type::SuperWeaponKind;
use crate::sim::intern::InternedId;
use crate::sim::mission::MissionType;
use crate::sim::world::Simulation;
const DOMINATOR: &str = "PsychicDominatorSpecial";
const TARGET: (u16, u16) = (40, 40);

/// `PDFXCLD.SHP`'s and `PDFXLOC.SHP`'s frame counts.
const FIRST_ANIM_FRAMES: i32 = 60;
const SECOND_ANIM_FRAMES: i32 = 21;

fn retail_rules() -> Option<RuleSet> {
    retail_rules_binding(&[
        ("PDFXCLD", FIRST_ANIM_FRAMES),
        ("PDFXLOC", SECOND_ANIM_FRAMES),
        ("MINDANIM", 8),
        ("MINDANIMR", 8),
    ])
}

fn spawn(sim: &mut Simulation, rules: &RuleSet, kind: &str, owner: &str, at: (u16, u16)) -> u64 {
    sim.spawn_object_at_height(kind, owner, at.0, at.1, 0, 0, rules)
        .unwrap_or_else(|| panic!("{kind} stands at {at:?}"))
}

fn owner_name(sim: &Simulation, id: u64) -> &str {
    let owner = sim.substrate.entities.get(id).expect("alive").owner();
    sim.interner.resolve(owner)
}

/// The keys the chain reads, through the production readers on the retail
/// INIs.
#[test]
fn retail_dominator_rules() {
    let Some(rules) = retail_rules() else {
        return;
    };
    let general = &rules.general;
    assert_eq!(
        (
            general.dominator_warhead.as_str(),
            general.dominator_first_anim.as_str(),
            general.dominator_second_anim.as_str(),
        ),
        ("DominatorWH", "PDFXCLD", "PDFXLOC")
    );
    assert_eq!(
        (
            general.dominator_fire_at_percentage,
            general.dominator_capture_range,
            general.dominator_damage,
        ),
        (20, 1, 1000)
    );
    assert_eq!(
        rules.mind_control.perma_controlled_anim.as_deref(),
        Some("MINDANIMR")
    );
    assert_eq!(
        general.psychic_dominator_activate_sound.as_deref(),
        Some("PsychicDominatorActivate")
    );
    let sw = rules.super_weapon(DOMINATOR).unwrap();
    assert_eq!(sw.kind, SuperWeaponKind::PsychicDominator);
    assert!(!sw.pre_click && !sw.post_click);
}

/// Process's single steps against the native rows: each status's move, the
/// strike (MindControlArea, here the real one), the end of the strike's
/// writes and UpdateLighting, and the fade back's end. Statuses 6 and -1
/// do nothing natively and VERA has no value for them. The followed anim is
/// one of the retail types bound with the row's frame count; a row with no
/// frames uses no anim, which VERA reads as finished (its stage is then its
/// frame count, 0, so the stage-5 row is replayed through the test alone).
// Stock PsyDom Start/Process (0x0053AE50, 0x0053AF40); installed Ares runs
// SW_PsychicDominator's state machine (10070BA0) and Fire hook (10037840)
// instead. Ares coverage: `ares_stock_types_tests`.
/// A computer house's strike sends its captives hunting
/// (`0x0053B3A6..0x0053B3C4`).
#[test]
fn retail_computer_dominator_sends_its_captives_hunting() {
    let Some(rules) = retail_rules() else {
        return;
    };
    let (rules, mut sim, _) = world_with(rules, 64, &[]);
    let russians: InternedId = sim.interner.intern("Russians");
    let tank = spawn(&mut sim, &rules, "MTNK", "Americans", TARGET);
    let gi = spawn(&mut sim, &rules, "E1", "Americans", (39, 40));
    let sw_type = charge_super(&mut sim, russians, DOMINATOR);
    // A computer House fires through its AI's Fire_SW (0x004FAE50), never an
    // event: the DoList skips computer Houses' events (0x0064C4FB..0x0064C50D).
    assert!(sim.fire_super_weapon(
        &rules,
        russians,
        sw_type,
        TARGET,
        None,
        &mut crate::sim::world::FrameEffects::default(),
        true,
    ));
    let mut frames = 0;
    while sim.psychic_dominator.status_number() != 3 {
        step(&mut sim, &rules);
        frames += 1;
        assert!(frames < 200, "no strike");
    }
    for id in [tank, gi] {
        assert_eq!(owner_name(&sim, id), "Russians");
        let mission = sim.substrate.entities.get(id).unwrap().mission.clone();
        assert!(
            [mission.current().known(), mission.queued().known()]
                .contains(&Some(MissionType::Hunt)),
            "{id}: {mission:?}"
        );
    }
}
