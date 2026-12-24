//! The Psychic Reveal (`psychic_reveal`): its native comparison against
//! `tools/superweapon_oracle.json` `psychic_launch` (`--check` regenerates
//! it), and a production launch against the cells RevealArea maps in
//! `tools/spatial_oracle/reveal_area.json`.

use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
use crate::sim::superweapon::chronosphere_tests::{
    charge_super, world_with,
};
use crate::sim::world::install_session_admission;
use crate::sim::world::Simulation;
const REVEAL: &str = "PsychicRevealSpecial";

fn ares_scene(range: &str) -> (RuleSet, Simulation, crate::sim::intern::InternedId) {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let ini = IniFile::from_str(&format!(
        "[AudioVisual]\nPsychicRevealActivateSound=RevealCue\n[CombatDamage]\nPsychicRevealRadius=2\n[SuperWeaponTypes]\n0={REVEAL}\n\
         [{REVEAL}]\nType=PsychicReveal\nAction=None\nSW.Range={range}\n",
    ));
    let rules = RuleSet::from_ini_with_fixed_art_and_sounds_for_test(
        &ini,
        &IniFile::empty(),
        &["RevealCue"],
    )
    .unwrap();
    let (rules, mut sim, owner) = world_with(rules, 64, &[]);
    sim.set_playfield_bounds_for_test(Some(crate::sim::cell_rect::PlayfieldBounds {
        base: 24,
        off_fc: -64,
        off_100: -64,
        off_104: 128,
        off_108: 128,
    }));
    sim.set_playfield_size_height_for_test(Some(24));
    charge_super(&mut sim, owner, REVEAL);
    (rules, sim, owner)
}

#[test]
fn ares_reveal_exclusions_follow_the_admitted_rules_in_network_play() {
    use crate::sim::scenario_session::ScenarioGameMode;
    use crate::skirmish_modes::MpModeClass;

    let class = Some(MpModeClass::Battle);
    let lan = ScenarioGameMode::Lan;
    let local = ScenarioGameMode::Skirmish;
    let stock = lan.stock_rule_policy(class);
    for (mode, policy, reveals_excluded_cell) in [
        (lan, stock, false),
        (lan, stock.with_ares_psychic_reveal_exclusions(false), true),
        (local, local.stock_rule_policy(class), true),
    ] {
        let (rules, mut sim, owner) = ares_scene("3,3");
        install_session_admission(&mut sim.session, &mut sim.mapgen_rng, mode, class, policy);
        // This direct launch omits the frame's fog-dimension update.
        sim.fog = crate::sim::vision::FogState::new(64, 64);
        let sw_type = sim.interner.get(REVEAL).unwrap();
        let sw = rules.super_weapon(REVEAL).unwrap();
        super::ares_launch(
            sim.playfield_bounds(),
            sim.playfield_size_height(),
            sim.object_placement_scope_depth(),
            &sim.substrate.occupancy,
            &mut sim.substrate.entities,
            &mut sim.substrate.discovery_follow_ups,
            &sim.interner,
            &sim.session,
            &mut sim.fog,
            &sim.house_alliances,
            &mut sim.houses,
            &sim.reveal_viewers,
            sim.map.resolved_terrain.as_ref(),
            &mut sim.map.native_allocated_cell_cursor,
            &mut sim.dirty_cells,
            &mut sim.power_states,
            &sim.super_weapons,
            &sim.trigger_runtime,
            &rules,
            owner,
            sw_type,
            sw,
            (7, 29),
        );

        // With Size=(24,24), (7,29) is one of RevealHelper's excluded cells.
        assert_eq!(
            sim.fog.is_cell_revealed(owner, 7, 29),
            reveals_excluded_cell
        );
        assert!(sim.fog.is_cell_revealed(owner, 8, 29));
    }
}
