//! Ordinary allied-House MTNK object actions through the shared production
//! query, real hover picker and existing clicked-Move owner. Native:
//! DetermineAction692610 -> Unit73FD50 -> Foot4DDED0 -> Techno6FFEC0;
//! ally rejection700391..70040E, identity tail70058D..70059B and
//! Unit7403EB..740419. Display maps NoMove2 to row19 and dispatches it.
//! The supplied flat arena is not a native destination or movement golden.

use super::*;
use crate::rules::ruleset::RuleSet;
use crate::sim::house_state::HouseState;
use crate::sim::world::Simulation;

fn object_pair(rules: &RuleSet, actor_kind: &str, relation: &str) -> (Simulation, u64, u64) {
    let mut sim = Simulation::with_seed(0xC9_0001);
    crate::sim::arena_fixture::flat_ground(&mut sim, rules);
    *sim.fog_mut_for_test() = crate::sim::vision::FogState::new(32, 32);
    for (index, (name, human)) in [("Americans", true), ("Russians", false)]
        .into_iter()
        .enumerate()
    {
        let owner = sim.intern(name);
        sim.houses_mut_for_test().register(HouseState::new(
            owner,
            index as u8,
            None,
            human,
            10_000,
            10,
        ));
    }
    let owner = sim.interner().get("Americans").unwrap();
    sim.session_mut_for_test()
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(owner));
    if relation == "ally" || relation == "reverse-ally" {
        let (asker, other) = if relation == "ally" {
            ("AMERICANS", "RUSSIANS")
        } else {
            ("RUSSIANS", "AMERICANS")
        };
        // An admitted directional alliance is an input to this component
        // scene; production House diplomacy owns installing/mutating it.
        sim.house_alliances_mut_for_test()
            .entry(asker.into())
            .or_default()
            .insert(other.into());
    }
    let actor = sim
        .spawn_object(actor_kind, "Americans", 10, 10, 0, rules)
        .unwrap();
    let target = sim
        .spawn_object(
            "MTNK",
            if relation == "own" {
                "Americans"
            } else {
                "Russians"
            },
            14,
            10,
            0,
            rules,
        )
        .unwrap();
    sim.fog_mut_for_test().reveal_all_for_owner(owner);
    sim.entity_mut_for_test(actor)
        .unwrap()
        .seldom
        .selection
        .set_selected_for_test(true);
    (sim, actor, target)
}

/// Ctrl+Alt on a member of the group: Techno's guard rung has no identity
/// test (`0x00700191`, `Is_Ally_ByObject @ 0x004F9A90`), so the tank guards
/// itself, and Foot's AreaGuard case asks IsActive first (`0x004D7543`), so
/// the unarmed MCV beside it orders nothing.
#[test]
fn ctrl_alt_on_a_member_guards_it_and_skips_an_unarmed_receiver() {
    let Some(battle) = crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")
    else {
        return;
    };
    let overlays = crate::rules::overlay_types::OverlayTypeRegistry::from_ini(
        &battle.processed_rules,
        Some(&battle.fixed_art),
    );
    let (mut sim, tank, other) = object_pair(&battle.rules, "MTNK", "own");
    let mcv = sim
        .spawn_object("AMCV", "Americans", 10, 12, 0, &battle.rules)
        .unwrap();
    let owner = sim.entities().get(tank).unwrap().owner();
    let guard = |actor, target| {
        object_attack_click_command(
            &sim,
            &battle.rules,
            &overlays,
            owner,
            OrderMode::Move,
            OrderModifier::GuardArea,
            true,
            actor,
            target,
        )
    };
    let guards = |actor, target| {
        Some(Command::Guard {
            entity_id: actor,
            target: Some(TargetKind::Entity(target)),
        })
    };
    assert_eq!(guard(tank, other), guards(tank, other));
    assert_eq!(guard(tank, tank), guards(tank, tank));
    assert_eq!(guard(mcv, other), None);
}

/// NPatch (NPExt bug-fix changelog item 28, issue #2979): a chrono
/// legionnaire still warping in takes the warp rung over an entity target
/// too — native's warp-in arm is Cell-only, so the pure weapon-range
/// alternative showed a force-attack cursor over a friendly.
#[test]
fn npatch_a_warping_in_legionnaire_takes_no_attack_cursor_over_a_friendly() {
    use crate::sim::movement::teleport_movement::{TeleportPhase, TeleportState};
    let mut rules = RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
        "[InfantryTypes]\n0=CLEG\n1=GI\n[CLEG]\nStrength=200\nArmor=none\nPrimary=Tor\n[VehicleTypes]\n0=MTNK\n[MTNK]\nStrength=300\nArmor=heavy\n\
         [GI]\nStrength=100\nArmor=none\n\n\
         [Tor]\nDamage=120\nROF=50\nRange=6\nWarhead=WH\nOmniFire=yes\n\
         [WH]\nCellSpread=0\nVersus.none=100%\nVersus.none=100%\n",
    ))
    .unwrap();
    rules.set_npatch_for_test(true);
    let (mut sim, actor, target) = object_pair(&rules, "CLEG", "own");
    sim.entity_mut_for_test(actor)
        .unwrap()
        .install_teleport_state_for_test(Some(TeleportState::for_test(
            TeleportPhase::ChronoDelay,
            8,
            8,
            1,
        )));
    assert!(
        sim.entities().get(actor).unwrap().is_warping_in(),
        "the fixture actor is still warping in"
    );
    let forced = attack_action(&sim, &rules, actor, &TargetKind::Entity(target), true, None);
    assert_ne!(
        forced,
        AttackAction::Attack,
        "a warping-in actor takes the warp rung over an entity"
    );
}
/// NPATCH (NPExt bug-fix item 92, issue #2952): an unforced attack on a
/// target the selected warhead cannot affect through ReceiveDamage's vanilla
/// receiver-side immunity gets no Attack action; stock keeps the cursor, a
/// forced order stays the player override. The Infiltrate/C4 arm keeps its
/// building order through [`shot_is_illegal`]'s infiltrate test.
#[test]
fn npatch_the_attack_cursor_refuses_a_type_immune_target() {
    for (warhead, target_flag) in [
        ("Radiation=yes", "ImmuneToRadiation=yes"),
        ("PsychicDamage=yes", "ImmuneToPsionicWeapons=yes"),
        ("Poison=yes", "ImmuneToPoison=yes"),
    ] {
        let rules = RuleSet::from_ini(
            &crate::rules::ini_parser::IniFile::from_str(&format!(
                "[InfantryTypes]\n0=DESO\n[DESO]\nStrength=200\nArmor=none\nPrimary=TestWeapon\n\
                 [VehicleTypes]\n0=MTNK\n[MTNK]\nStrength=300\nArmor=heavy\n{target_flag}\n\
                 [TestWeapon]\nDamage=100\nROF=100\nRange=8\nProjectile=Inviso\nWarhead=TestWarhead\nReport=NONE\n\
                 [Inviso]\nInviso=yes\nAG=yes\nAA=no\n\
                 [TestWarhead]\n{warhead}\nVerses.heavy=100%\n"
            )),
        )
        .unwrap();
        let (sim, actor, target) = object_pair(&rules, "DESO", "enemy");
        let target = TargetKind::Entity(target);
        assert_eq!(
            attack_action(&sim, &rules, actor, &target, false, None),
            AttackAction::Attack,
            "stock keeps the attack cursor for {warhead}"
        );
        let mut rules = rules;
        rules.set_npatch_fixes_for_test(true);
        assert_ne!(
            attack_action(&sim, &rules, actor, &target, false, None),
            AttackAction::Attack,
            "an immune target takes no attack cursor for {warhead}"
        );
        assert_eq!(
            attack_action(&sim, &rules, actor, &target, true, None),
            AttackAction::Attack,
            "a forced order stays the override for {warhead}"
        );
    }
}
