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

/// A real owner index and team membership map. The old local walk read
/// every owned vehicle before discovering whether it had a team.
fn recruitment_fixture() -> (Simulation, InternedId, InternedId, InternedId, InternedId) {
    let mut sim = Simulation::new();
    let owner = sim.interner.intern("Americans");
    let other = sim.interner.intern("Russians");
    let light = sim.interner.intern("LIGHT");
    let heavy = sim.interner.intern("HEAVY");
    let building = sim.interner.intern("OTHER");
    for id in 1..=1024 {
        let (house, category, ty) = match id {
            132 | 133 => (owner, EntityCategory::Unit, heavy),
            1..=512 => (owner, EntityCategory::Unit, light),
            513..=768 => (other, EntityCategory::Unit, light),
            _ => (owner, EntityCategory::Structure, building),
        };
        let mut unit = GameEntity::new_at_frame_zero_for_test(
            id,
            2,
            2,
            0,
            0,
            house,
            crate::sim::combat::Health::new(100),
            ty,
            category,
            0,
            5,
            category == EntityCategory::Unit,
        );
        unit.lifecycle.set_object_alive_for_test(true);
        unit.lifecycle.set_in_limbo_for_test(id == 129);
        unit.mission
            .set_current_for_test(crate::sim::mission::MissionId::NONE, 0);
        unit.seldom
            .base_defense_response
            .set_recruitable_a_for_test(id != 130);
        sim.substrate.entities.insert(unit);
    }
    crate::sim::team_script_vm::join_team_for_test(
        &sim.substrate.entities,
        &mut sim.interner,
        &mut sim.team_script_vm,
        &(1..=128).collect::<Vec<_>>(),
        false,
        false,
    );
    (sim, owner, other, light, heavy)
}

#[test]
fn recruitment_stops_on_last_demand_without_skipping_the_choice_draw() {
    let (sim, owner, _, light, heavy) = recruitment_fixture();
    let store = &sim.substrate.entities;
    let rules = RuleSet::empty_for_test();
    let old_reads = store.owned_ids(owner, EntityCategory::Unit).len();
    let mut fetched = Vec::new();
    let rows =
        recruitment_rows(store, &sim.team_script_vm, owner, EntityCategory::Unit).map(|entity| {
            fetched.push(entity.stable_id());
            assert!(entity.type_ref() == light || entity.type_ref() == heavy);
            (usize::from(entity.type_ref() == heavy), entity)
        });
    let before = store.lookups().0;
    let result = tally(
        2,
        [(0, vec![0, 1])],
        rows,
        |entity| is_recruitable(rules, entity),
        1000,
        |_| panic!("no remaining build check"),
        |_| panic!("no remaining cost query"),
    );
    let reads = store.lookups().0 - before;
    assert!(result.is_empty());
    assert_eq!(
        fetched,
        [129, 130, 131, 132],
        "limbo and recruit byte still apply"
    );
    assert_eq!((old_reads, reads), (512, 4));
    let mut draws = Vec::new();
    assert_eq!(
        pick(&result, 0, true, |lo, hi| {
            draws.push((lo, hi));
            lo
        }),
        None
    );
    assert_eq!(draws, [(0, 99)]);
    eprintln!(
        "P02.2 recruitment roster={} old_owned_reads={old_reads} entity_reads={reads} saved_reads={}",
        store.len(),
        old_reads - reads as usize,
    );
}

#[test]
fn recruitment_matches_ordered_live_roster_after_capture_conversion_and_removal() {
    let (mut sim, owner, other, light, heavy) = recruitment_fixture();
    let entities = &mut sim.substrate.entities;
    let teams = &sim.team_script_vm;
    let verify = |entities: &EntityStore| {
        let full: Vec<_> = entities
            .iter_sorted()
            .filter_map(|(id, e)| {
                (e.category() == EntityCategory::Unit
                    && e.owner() == owner
                    && teams.team_of(id).is_none())
                .then_some((id, e.type_ref()))
            })
            .collect();
        let indexed: Vec<_> = recruitment_rows(entities, teams, owner, EntityCategory::Unit)
            .map(|e| (e.stable_id(), e.type_ref()))
            .collect();
        assert_eq!(indexed, full);
        indexed
    };
    assert_eq!(verify(entities).len(), 384);
    entities.change_owner(131, other);
    entities.change_owner(513, owner);
    entities.get_mut(133).unwrap().set_type_ref_for_test(light);
    assert!(entities.remove(132).is_some());
    let after = verify(entities);
    assert_eq!(after.len(), 383);
    assert_eq!(after.last(), Some(&(513, light)));
    assert!(after.iter().all(|&(_, ty)| ty != heavy));
    let rows = recruitment_rows(entities, teams, owner, EntityCategory::Unit)
        .map(|e| (usize::from(e.type_ref() == heavy), e));
    let mut builds = Vec::new();
    let mut costs = Vec::new();
    let rules = RuleSet::empty_for_test();
    let choices = tally(
        5,
        [(12, vec![0, 1, 2, 3]), (5, vec![1, 2, 2, 4])],
        rows,
        |e| is_recruitable(rules, e),
        1000,
        |i| {
            builds.push(i);
            if i == 3 { CanBuild::No } else { CanBuild::Yes }
        },
        |i| {
            costs.push(i);
            if i == 4 { 1001 } else { 1000 }
        },
    );
    assert_eq!(builds, [1, 2, 3, 4]);
    assert_eq!(costs, [1, 2, 4]);
    assert_eq!(
        choices,
        [
            Candidate {
                index: 1,
                need: 2,
                earliest: 5
            },
            Candidate {
                index: 2,
                need: 3,
                earliest: 5
            },
        ]
    );
}
