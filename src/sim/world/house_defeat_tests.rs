//! Tests for the house defeat. `native_defeat_gate_corpus` and
//! `native_blowup_all_corpus` compare against
//! `tools/spatial_oracle/house_defeat_gate.json` and `house_blowup_all.json`,
//! produced by running the original code under Unicorn; the rest are Rust
//! regression tests of the production pass.

use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::house_state::HouseState;
use crate::sim::intern::InternedId;
use crate::sim::world::house_defeat::local_player_defeated;
use crate::sim::world::lifecycle::install_watcher;
use crate::sim::world::shroud_refresh::reveal_entire_map;
use crate::sim::world::sim_state_access::install_session_admission;
use crate::sim::world::Simulation;
use crate::util::save_codec;

/// `[Sides]` listing country `Country{n}` as side `n`, the one at
/// `civilian_side` named `Civilian` (absent past the list, as when no house
/// has that side).
fn rules(civilian_side: usize) -> RuleSet {
    let mut sides = String::from("[Countries]\n0=Country0\n1=Country1\n2=Country2\n3=Country3\n");
    sides.push_str("[Country0]\n[Country1]\n[Country2]\n[Country3]\n[Sides]\n");
    for index in 0..4 {
        if index == civilian_side {
            sides.push_str(&format!("Civilian=Country{index}\n"));
        } else {
            sides.push_str(&format!("Side{index}=Country{index}\n"));
        }
    }
    let text = format!(
        "{sides}\
[General]
BaseUnit=AMCV,SMCV,PCV
[AI]
BuildRefinery=NAREFN,GAREFN,YAREFN
[CombatDamage]
C4Warhead=Super
[InfantryTypes]
0=CLEG
[VehicleTypes]
0=TANK
1=AMCV
2=SMCV
3=PCV
4=SHIP
[AircraftTypes]
0=AIR
[BuildingTypes]
0=NAREFN
1=GAREFN
2=YAREFN
[CLEG]
Strength=125
Primary=NeutronRifle
[TANK]
Strength=1000
Armor=heavy
[AMCV]
Strength=1000
[SMCV]
Strength=1000
[PCV]
Strength=1000
[SHIP]
Strength=1000
Naval=yes
[AIR]
Strength=1000
[NAREFN]
Strength=1000
[GAREFN]
Strength=1000
[YAREFN]
Strength=1000
[NeutronRifle]
Damage=8
Projectile=Invisible
Warhead=ChronoBeam
[Invisible]
Inviso=yes
[Warheads]
0=Super
1=ChronoBeam
[Super]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
[ChronoBeam]
Temporal=yes
"
    );
    RuleSet::from_ini(&IniFile::from_str(&text)).expect("house defeat rules")
}

/// Houses `house0..` of type `Country{side}` (side `side` in [`rules`]) for
/// the given side indices, in that array order, in a non-campaign game past
/// frame zero.
fn sim_with_houses(sides: &[u8]) -> (Simulation, Vec<InternedId>) {
    let mut sim = Simulation::with_seed(5);
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    sim.session.set_binary_frame_for_test(100);
    let houses = sides
        .iter()
        .enumerate()
        .map(|(n, &side)| {
            let id = sim.interner.intern(&format!("house{n}"));
            let country = sim.interner.intern(&format!("Country{side}"));
            sim.houses
                .register(HouseState::new(id, side, Some(country), false, 0, 10));
            id
        })
        .collect();
    (sim, houses)
}

#[test]
fn observer_defeat_waits_for_hostile_players_then_finishes_without_loss_voice() {
    use crate::sim::scenario_session::ScenarioGameMode;
    use crate::sim::world::SimSoundEvent;
    // A VERA room's two spectators; this client watches as the first, which
    // [0xAC1198] (the last observer) would not name.
    let (mut sim, owners) = sim_with_houses(&[0, 1, 2, 3]);
    sim.session.set_game_mode(ScenarioGameMode::Lan);
    sim.session.install_network_timing(10);
    sim.session.set_current_house_for_test(Some(owners[0]));
    sim.session.install_multiplayer_house_identity(
        crate::skirmish_modes::MpModeClass::Battle,
        vec![owners[0], owners[1]],
    );
    for (index, owner) in owners.iter().enumerate() {
        let house = sim.houses.get_mut(owner).unwrap();
        house.set_is_human_for_test(true);
        house
            .tracking_mut_for_test()
            .set_for_test(i32::from(index >= 2), &[], (0, 0, 0), &[]);
    }
    sim.check_defeat(None, None);
    // MPlayer_Defeated's local branch (0x004FC1B0) runs for an observer's
    // PlayerPtr too: the app closes its command bar from this output.
    let defeats = |sim: &mut Simulation| -> Vec<_> {
        sim.lifecycle_outputs
            .take()
            .into_iter()
            .filter_map(|output| match output {
                crate::sim::world::LifecycleOutput::MultiplayerHouseDefeated {
                    owner,
                    match_decided,
                } => Some((owner, match_decided)),
                _ => None,
            })
            .collect()
    };
    assert_eq!(defeats(&mut sim), [(owners[0], false), (owners[1], false)]);
    for observer in &owners[..2] {
        assert!(sim.houses[observer].is_defeated());
        assert!(
            !sim.houses[observer].has_lost(),
            "observers watch the two hostile human players"
        );
        assert!(sim.houses[observer].map_is_clear());
    }
    assert!(
        !sim.sound_events
            .iter()
            .any(|event| matches!(event, SimSoundEvent::PlayerDefeated { .. }))
    );
    sim.houses
        .get_mut(&owners[2])
        .unwrap()
        .tracking_mut_for_test()
        .set_for_test(0, &[], (0, 0, 0), &[]);
    sim.check_defeat(None, None);
    assert_eq!(defeats(&mut sim), [(owners[2], true)]);
    assert!(sim.houses[&owners[0]].has_lost());
    assert_eq!(
        sim.houses[&owners[0]].outcome_timer(),
        crate::sim::timer::CdTimer::started(100, 30)
    );
    assert!(sim.houses[&owners[1]].has_lost());
    assert!(sim.houses[&owners[2]].has_lost());
    assert!(
        sim.houses[&owners[3]].has_won(),
        "VERA retains each network human's result identically on all clients"
    );
    assert!(
        !sim.sound_events
            .iter()
            .any(|event| matches!(event, SimSoundEvent::MatchOutcome { .. }))
    );
}

#[test]
fn offline_observer_keeps_watching_two_hostile_computers() {
    let (mut sim, owners) = sim_with_houses(&[0, 1, 2]);
    let [observer, computer1, computer2] = owners.as_slice() else {
        panic!("expected an observer and two computers");
    };
    sim.session.set_current_house_for_test(Some(*observer));
    sim.session.install_multiplayer_house_identity(
        crate::skirmish_modes::MpModeClass::Battle,
        vec![*observer],
    );
    sim.houses
        .get_mut(observer)
        .unwrap()
        .set_is_human_for_test(true);
    for owner in [computer1, computer2] {
        sim.houses
            .get_mut(owner)
            .unwrap()
            .tracking_mut_for_test()
            .set_for_test(1, &[], (0, 0, 0), &[]);
    }

    sim.check_defeat(None, None);
    assert!(sim.houses[observer].is_defeated());
    assert!(!sim.houses[observer].has_lost());

    sim.houses
        .get_mut(computer1)
        .unwrap()
        .tracking_mut_for_test()
        .set_for_test(0, &[], (0, 0, 0), &[]);
    sim.check_defeat(None, None);
    assert!(sim.houses[observer].has_lost());
}

/// A watcher on the observer's sidebar takes no side: the House it stands
/// in wins without a verdict said to it, though the House's result stands.
#[test]
fn a_watcher_on_the_observers_view_hears_no_verdict() {
    use crate::sim::scenario_session::ScenarioGameMode;
    use crate::sim::world::SimSoundEvent;
    let verdicts = |observing: bool| {
        let (mut sim, owners) = sim_with_houses(&[0, 1]);
        sim.session.set_game_mode(ScenarioGameMode::Wol);
        sim.session.install_network_timing(10);
        sim.session.set_current_house_for_test(Some(owners[0]));
        for (index, owner) in owners.iter().enumerate() {
            let house = sim.houses.get_mut(owner).unwrap();
            house.set_is_human_for_test(index == 0);
            house
                .tracking_mut_for_test()
                .set_for_test(i32::from(index == 0), &[], (0, 0, 0), &[]);
        }
        install_watcher(&mut sim.session);
        if observing {
            assert!(sim.observe());
        }
        sim.check_defeat(None, None);
        assert!(sim.houses[&owners[0]].has_won());
        sim.sound_events
            .iter()
            .filter(|event| matches!(event, SimSoundEvent::MatchOutcome { .. }))
            .count()
    };
    assert_eq!(verdicts(false), 1);
    assert_eq!(verdicts(true), 0);
}

#[test]
fn cooperative_defeated_local_waits_for_partner_and_shares_completed_victory() {
    use crate::sim::scenario_session::ScenarioGameMode;
    let (mut sim, owners) = sim_with_houses(&[0, 1, 2]);
    sim.session.set_game_mode(ScenarioGameMode::Lan);
    sim.session.install_network_timing(10);
    sim.session.set_current_house_for_test(Some(owners[0]));
    sim.session.install_multiplayer_house_identity(
        crate::skirmish_modes::MpModeClass::Cooperative,
        Vec::new(),
    );
    for (index, owner) in owners.iter().enumerate() {
        let house = sim.houses.get_mut(owner).unwrap();
        house.set_is_human_for_test(index < 2);
        house
            .tracking_mut_for_test()
            .set_for_test(i32::from(index != 0), &[], (0, 0, 0), &[]);
    }
    let mut individual = sim.clone();
    install_session_admission(
        &mut individual.session,
        &mut individual.mapgen_rng,
        ScenarioGameMode::Lan,
        Some(crate::skirmish_modes::MpModeClass::Cooperative),
        sim.session.rule_policy().with_shared_allied_victory(false),
    );

    for (mut world, shared_victory) in [(sim, true), (individual, false)] {
        world.check_defeat(None, None);
        assert!(world.houses[&owners[0]].is_defeated());
        assert!(!world.houses[&owners[0]].has_lost());
        world
            .houses
            .get_mut(&owners[2])
            .unwrap()
            .tracking_mut_for_test()
            .set_for_test(0, &[], (0, 0, 0), &[]);
        world.check_defeat(None, None);
        assert_eq!(world.houses[&owners[0]].has_won(), shared_victory);
        assert!(world.houses[&owners[1]].has_won());
    }
}

/// MPlayer_Defeated (`0x004FC0BC..0x004FC10D`): a computer house at
/// `MaxIQLevels`, defeated under `[AI] Paranoid`, turns the computers left
/// paranoid. Computer_Paranoid skips the defeated house.
#[test]
fn a_computer_defeat_turns_the_computers_left_paranoid() {
    let mut rules = rules(3);
    rules.general.allies_allowed = true;
    let (mut sim, houses) = sim_with_houses(&[0, 1, 1, 1]);
    sim.session.game_options_mut_for_test().short_game = true;
    sim.houses
        .get_mut(&houses[0])
        .unwrap()
        .set_is_human_for_test(true);
    for computer in &houses[1..] {
        sim.houses
            .get_mut(computer)
            .unwrap()
            .set_current_iq_for_test(rules.general.max_iq_levels);
    }
    // Every house but house3 holds a counted building.
    for (n, refinery) in ["GAREFN", "NAREFN", "NAREFN"].into_iter().enumerate() {
        sim.spawn_object_at_height(
            refinery,
            &format!("house{n}"),
            10 + 10 * n as u16,
            10,
            0,
            0,
            &rules,
        )
        .unwrap();
    }
    for _ in 0..3 {
        if sim.houses[&houses[3]].is_defeated() {
            break;
        }
        sim.advance_tick(&[], Some(&rules), None, None, 67);
    }
    assert!(sim.houses[&houses[3]].is_defeated());
    let allies = |n: usize| {
        sim.house_alliances()
            .as_map()
            .get(&format!("HOUSE{n}"))
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(
        allies(1),
        std::collections::BTreeSet::from(["HOUSE2".to_string()])
    );
    assert_eq!(
        allies(2),
        std::collections::BTreeSet::from(["HOUSE1".to_string()])
    );
    assert!(allies(0).is_empty() && allies(3).is_empty());
    assert_eq!(sim.houses[&houses[1]].enemy_house(), Some(houses[0]));
}

/// Two houses on a bare 40x40 plane in a short game, `house0` the current
/// house; each owns one counted building.
fn two_house_plane(rules: &RuleSet) -> (Simulation, Vec<InternedId>, [u64; 2]) {
    let (mut sim, houses) = sim_with_houses(&[0, 1]);
    sim.fog.set_width_for_test(40);
    sim.fog.set_height_for_test(40);
    sim.session.game_options_mut_for_test().short_game = true;
    sim.session.set_current_house_for_test(Some(houses[0]));
    let own = sim
        .spawn_object_at_height("GAREFN", "house0", 10, 10, 0, 0, rules)
        .unwrap();
    let enemy = sim
        .spawn_object_at_height("NAREFN", "house1", 30, 30, 0, 0, rules)
        .unwrap();
    (sim, houses, [own, enemy])
}

const CORNERS: [(u16, u16); 4] = [(0, 0), (39, 0), (0, 39), (39, 39)];

/// MPlayer_Defeated's local branch through the production frame: the current
/// house's defeat explores its whole plane (RevealEntireMap), writes its
/// map-clear byte and switches its radar on, which no later House update
/// rechecks (`0x004F84FB`).
#[test]
fn a_local_defeat_reveals_the_whole_map_and_keeps_the_radar_on() {
    let rules = rules(3);
    let (mut sim, houses, [own, _]) = two_house_plane(&rules);
    let step = |sim: &mut Simulation| {
        sim.advance_tick(&[], Some(&rules), None, None, 67);
    };
    step(&mut sim);
    for (x, y) in CORNERS {
        assert!(!sim.fog.is_cell_revealed(houses[0], x, y));
    }
    assert!(!crate::sim::radar::has_radar_for_owner(
        &sim, &rules, "house0"
    ));

    sim.uninit_with_rules(own, &rules);
    step(&mut sim);
    step(&mut sim);
    let local = &sim.houses[&houses[0]];
    assert!(local.is_defeated() && local.map_is_clear());
    assert!(local_player_defeated(&sim.session, &sim.houses));
    assert!(sim.fog.whole_map_revealed_for_owner(houses[0]));
    for (x, y) in CORNERS {
        assert!(sim.fog.is_cell_revealed(houses[0], x, y), "{x},{y}");
        assert!(sim.fog.is_ground_unshrouded(houses[0], x, y), "{x},{y}");
        assert!(!sim.fog.is_cell_revealed(houses[1], x, y), "{x},{y}");
    }
    assert!(!sim.fog.whole_map_revealed_for_owner(houses[1]));
    assert!(crate::sim::radar::has_radar_for_owner(
        &sim, &rules, "house0"
    ));
    sim.power_states
        .get_mut(&houses[0])
        .unwrap()
        .recheck_radar();
    step(&mut sim);
    assert!(
        crate::sim::radar::has_radar_for_owner(&sim, &rules, "house0"),
        "no House rechecks radar after the local defeat"
    );
}

/// RevealEntireMap's guards (`0x00577F30..0x00577FAD`): NULL reveals to the
/// current house without a map-clear byte; once House+240 is set a second
/// call only writes the named house's byte; another house gets its byte and
/// nothing else.
#[test]
fn reveal_entire_map_reveals_once_and_only_to_the_current_house() {
    let (mut sim, houses) = sim_with_houses(&[0, 1]);
    sim.fog.set_width_for_test(8);
    sim.fog.set_height_for_test(8);
    let mut context = crate::sim::world::UninitContext::default();
    reveal_entire_map(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &mut sim.substrate.discovery_follow_ups,
        &sim.interner,
        &sim.session,
        &mut sim.fog,
        &mut sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.map.native_allocated_cell_cursor,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        None,
        context.reborrow(),
    );
    assert!(
        !sim.fog.whole_map_revealed_for_owner(houses[0]),
        "no current house, no PlayerPtr"
    );

    sim.session.set_current_house_for_test(Some(houses[0]));
    reveal_entire_map(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &mut sim.substrate.discovery_follow_ups,
        &sim.interner,
        &sim.session,
        &mut sim.fog,
        &mut sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.map.native_allocated_cell_cursor,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        None,
        context.reborrow(),
    );
    assert!(!sim.houses[&houses[0]].map_is_clear());
    assert!(sim.fog.whole_map_revealed_for_owner(houses[0]));
    assert!(sim.fog.is_cell_revealed(houses[0], 7, 7));
    let plane = save_codec::serialize(&sim.fog.by_owner()[&houses[0]]).unwrap();

    reveal_entire_map(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &mut sim.substrate.discovery_follow_ups,
        &sim.interner,
        &sim.session,
        &mut sim.fog,
        &mut sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.map.native_allocated_cell_cursor,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        Some(houses[0]),
        context.reborrow(),
    );
    assert!(sim.houses[&houses[0]].map_is_clear());
    assert_eq!(
        save_codec::serialize(&sim.fog.by_owner()[&houses[0]]).unwrap(),
        plane
    );

    reveal_entire_map(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &mut sim.substrate.discovery_follow_ups,
        &sim.interner,
        &sim.session,
        &mut sim.fog,
        &mut sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.map.native_allocated_cell_cursor,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        Some(houses[1]),
        context,
    );
    assert!(sim.houses[&houses[1]].map_is_clear());
    assert!(!sim.fog.whole_map_revealed_for_owner(houses[1]));
    assert!(!sim.fog.is_cell_revealed(houses[1], 7, 7));
}
