//! Replay of the chooser and harvester rows of `tools/ai_team_oracle.json`
//! against the computer's unit choices.
//!
//! Each row carries what the native run's stubs answered (CanBuild, Cost_Of
//! and the money, IsRecruitable, the draws); the Rust chooser must ask in
//! the same order and reach the same choice. The teams it tallies are those
//! the original asked for their needs (`Get_Needed_Types`); which teams
//! qualify (`TeamScriptState::wants_members`) rests on instruction reading.

use super::*;
use crate::sim::house_state::HouseState;
// Ares 100216A0 (hooks 0x4FEA60, 0x4FEEE0, 0x4FF210) draws
// `RandomRanged(0, 99)` first (`ares_the_choice_draws_a_percent`).
/// Ares 100216A0: the first draw is `RandomRanged(0, 99)`, below
/// `FillEarliestTeamProbability` the earliest team's type (4), else a second
/// draw among the most needed (7); and 10023410 admits a harvester with a
/// negative TechLevel, which gamemd's unsigned compare refuses.
#[test]
fn ares_the_choice_draws_a_percent() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let candidates = [
        Candidate {
            index: 4,
            need: 1,
            earliest: 10,
        },
        Candidate {
            index: 7,
            need: 2,
            earliest: 20,
        },
    ];
    for (roll, choice) in [(49, 4), (50, 7)] {
        let mut asked = Vec::new();
        let mut draws = [roll, 0].into_iter();
        let picked = pick(&candidates, 50, true, |low, high| {
            asked.push((low, high));
            draws.next().unwrap()
        });
        assert_eq!(picked, Some(choice), "draw {roll}");
        assert_eq!(asked[0], (0, 99));
    }
    let facts = HarvesterFacts {
        harvester: Some((7, -1)),
        refinery: Some(None),
        gatherers: 0,
        destinations: 1,
        harvesters_per_refinery: 2,
        slave_miners: 0,
        current_iq: 5,
        iq_harvester: 0,
        no_ore: false,
        human: false,
        tech_level: 10,
    };
    assert_eq!(harvester_decision(&facts, true), Some(7));
}

/// A state saved before the NPSE naval slot existed keeps its land channel and
/// loads the naval one as "no choice".
#[test]
fn a_saved_state_without_the_naval_slot_loads_as_none() {
    let choices: HouseAiUnitChoices =
        serde_json::from_str(r#"{"unit":0,"infantry":-1,"aircraft":-1}"#).unwrap();
    assert_eq!(choices.get(UnitChoiceKind::Unit), 0);
    assert_eq!(choices.get(UnitChoiceKind::NavalUnit), -1);
    let round_trip: HouseAiUnitChoices =
        serde_json::from_str(&serde_json::to_string(&choices).unwrap()).unwrap();
    assert_eq!(round_trip, choices);
    let mut restarted = choices;
    restarted.set(UnitChoiceKind::NavalUnit, 1);
    restarted.clear_all();
    assert_eq!(restarted.get(UnitChoiceKind::Unit), -1);
    assert_eq!(
        restarted.get(UnitChoiceKind::NavalUnit),
        1,
        "native restart preserves an unconsumed naval choice"
    );
}

/// NPSE 2.0 House Update C33AB0 asks both channels without a shipyard
/// gate; both calls share the harvester return at C339D0..C33A34. The
/// fixture's `DisableParallelAIQueues=no` is the NPatch key that turns the
/// per-game switch on.
#[test]
fn naval_choice_runs_the_shared_harvester_branch_without_a_shipyard() {
    use crate::rules::ini_parser::IniFile;

    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[General]\nDisableParallelAIQueues=no\nHarvesterUnit=SHIP\n\
         AISlaveMinerNumber=1,1,1\n\
         [IQ]\nHarvester=0\n[Countries]\n0=AI\n[AI]\nSide=GDI\n\
         [VehicleTypes]\n0=SHIP\n[SHIP]\nOwner=AI\nNaval=yes\nTechLevel=1\n",
    ))
    .unwrap();
    assert!(
        rules.npatch(),
        "the fixture's NPatch key turns the switch on"
    );
    let mut sim = Simulation::with_seed(39);
    let owner = sim.interner.intern("AI");
    sim.houses
        .register(HouseState::new(owner, 0, Some(owner), false, 1_000, 10));
    crate::sim::ai_base_building::update_production_choices(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        sim.object_placement_scope_depth(),
        &sim.substrate,
        &sim.interner,
        &sim.type_tech_levels,
        &sim.production,
        &sim.terrain_objects,
        &sim.session,
        &sim.debug_tools,
        &mut sim.scenario_rng,
        &sim.team_script_vm,
        &mut sim.houses,
        sim.map.zone_grid.as_ref(),
        sim.map.path_grid.as_deref(),
        sim.map.resolved_terrain.as_ref(),
        sim.map.overlay_grid.as_ref(),
        &sim.power_states,
        &sim.trigger_runtime,
        &sim.ext_modules,
        &rules,
        owner,
        None,
    );
    let choices = sim.houses[&owner].ai_unit_choices();
    assert_eq!(choices.get(UnitChoiceKind::Unit), -1);
    assert_eq!(choices.get(UnitChoiceKind::NavalUnit), 0);
}

/// Original RA2 rules (`-ra2`) for country `Comp`: harvester HARV, `[AI]
/// BuildRefinery=REF,REF2` and a scalar `HarvestersPerRefinery=3`.
fn ra2_harvester_rules() -> RuleSet {
    use crate::rules::ini_parser::IniFile;

    let ini = IniFile::from_str(
        "[General]\nHarvesterUnit=HARV\nHarvestersPerRefinery=3\n\
         [IQ]\nHarvester=0\n[Countries]\n0=Comp\n[Comp]\nSide=GDI\n\
         [AI]\nBuildRefinery=REF,REF2\n\
         [VehicleTypes]\n0=MCV\n1=HARV\n[HARV]\nOwner=Comp\nTechLevel=1\n\
         [BuildingTypes]\n0=REF\n1=REF2\n[REF]\nOwner=Comp\n[REF2]\nOwner=Comp\n",
    );
    crate::util::ra2_launch::set_override(true);
    let rules = RuleSet::from_ini(&ini);
    crate::util::ra2_launch::clear_override();
    rules.unwrap()
}

/// The Unit choice house `Comp`'s chooser block makes at `frame` with
/// `harvesters` HARV and one REF2 on the map.
fn chooser_block_unit_choice(rules: &RuleSet, frame: u32, harvesters: i32) -> i32 {
    let mut sim = Simulation::with_seed(5);
    let owner = sim.interner.intern("Comp");
    let harvester = sim.interner.intern("HARV");
    let refinery = sim.interner.intern("REF2");
    sim.session.set_binary_frame_for_test(frame);
    let house = sim
        .houses
        .register(HouseState::new(owner, 0, Some(owner), false, 1_000, 10));
    let tracking = house.tracking_mut_for_test();
    tracking.set_active_for_test(EntityCategory::Unit, harvester, harvesters);
    tracking.set_active_for_test(EntityCategory::Structure, refinery, 1);
    crate::sim::ai_base_building::update_production_choices(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        sim.object_placement_scope_depth(),
        &sim.substrate,
        &sim.interner,
        &sim.type_tech_levels,
        &sim.production,
        &sim.terrain_objects,
        &sim.session,
        &sim.debug_tools,
        &mut sim.scenario_rng,
        &sim.team_script_vm,
        &mut sim.houses,
        sim.map.zone_grid.as_ref(),
        sim.map.path_grid.as_deref(),
        sim.map.resolved_terrain.as_ref(),
        sim.map.overlay_grid.as_ref(),
        &sim.power_states,
        &sim.trigger_runtime,
        &sim.ext_modules,
        rules,
        owner,
        None,
    );
    sim.houses[&owner]
        .ai_unit_choices()
        .get(UnitChoiceKind::Unit)
}

/// Original RA2's harvester branch (game.exe `0x004E9C90`): one
/// `HarvestersPerRefinery=` for every difficulty (the house plays Normal)
/// against its on-map HARV and its first two BuildRefinery= buildings.
#[test]
fn ra2_keeps_harvesters_per_refinery_on_the_map() {
    let rules = ra2_harvester_rules();
    assert_eq!(rules.ra2_harvesters_per_refinery, 3);
    assert_eq!(chooser_block_unit_choice(&rules, 0, 2), 1, "2 < 3 * 1");
    assert_eq!(chooser_block_unit_choice(&rules, 0, 3), -1, "3 = 3 * 1");
}

/// Original RA2's chooser block runs every frame (`HouseClass::AI @
/// 0x004E4110`, `0x004E4C23..0x004E4DE9`); gamemd's every eighth.
#[test]
fn ra2_chooses_production_on_every_frame() {
    let mut rules = ra2_harvester_rules();
    assert_eq!(chooser_block_unit_choice(&rules, 1, 2), 1);
    rules.set_ra2_for_test(false);
    assert_eq!(chooser_block_unit_choice(&rules, 1, 2), -1);
}
