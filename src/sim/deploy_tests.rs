//! Native deployment/Stop receivers and separate Unit/MCV regressions.

#![cfg(test)]

use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::world::can_undeploy_building_runtime;
use crate::sim::world::Simulation;

const MCV_ART: &str = "[GACNST]\nFoundation=4x3\n\
    [GAPOWR]\nFoundation=1x1\n[YAREFN]\nFoundation=2x2\n\
    [GAREFN]\nFoundation=2x2\n[GAPILE]\nFoundation=2x2\n\
    [GAWEAP]\nFoundation=3x2\n[GAAIRC]\nFoundation=2x2\n[GATECH]\nFoundation=2x2\n";

fn make_recalc_mcv_rules(vector_values: &str) -> RuleSet {
    let text = format!(
        "[General]\n\
         HarvesterUnit=HARV\n\
         AISlaveMinerNumber={vector_values}\n\
         AIExtraRefineries={vector_values}\n\
         AlliedBaseDefenseCounts={vector_values}\n\
         SovietBaseDefenseCounts={vector_values}\n\
         ThirdBaseDefenseCounts={vector_values}\n\
         [AI]\n\
         BuildConst=GACNST\nBuildPower=GAPOWR\nBuildRefinery=GAREFN\n\
         BuildBarracks=GAPILE\nBuildWeapons=GAWEAP\nBuildRadar=GAAIRC\nBuildTech=GATECH\n\
         [Countries]\n0=Americans\n[Sides]\nAllied=Americans\n[Americans]\nSide=Allied\n\
         [InfantryTypes]\n\
         [VehicleTypes]\n0=AMCV\n1=HARV\n2=SMIN\n\
         [AircraftTypes]\n\
         [BuildingTypes]\n0=GACNST\n1=GAPOWR\n2=GAREFN\n3=GAPILE\n4=GAWEAP\n5=GAAIRC\n6=GATECH\n7=YAREFN\n\
         [AMCV]\nStrength=450\nSpeed=5\nDeploysInto=GACNST\n\
         [HARV]\nOwner=Americans\nStrength=100\nSpeed=5\n\
         [SMIN]\nOwner=Americans\nStrength=100\nSpeed=5\nDeploysInto=YAREFN\n\
         [GACNST]\nOwner=Americans\nAIBuildThis=yes\nTechLevel=1\nStrength=1000\nConstructionYard=yes\n\
         [GAPOWR]\nOwner=Americans\nAIBuildThis=yes\nTechLevel=1\nStrength=750\n\
         [GAREFN]\nOwner=Americans\nAIBuildThis=yes\nTechLevel=1\nStrength=1000\n\
         [GAPILE]\nOwner=Americans\nAIBuildThis=yes\nTechLevel=1\nStrength=500\n\
         [GAWEAP]\nOwner=Americans\nAIBuildThis=yes\nTechLevel=1\nStrength=1000\n\
         [GAAIRC]\nOwner=Americans\nAIBuildThis=no\nStrength=600\n\
         [GATECH]\nOwner=Americans\nAIBuildThis=no\nStrength=500\n\
         [YAREFN]\nOwner=Americans\nStrength=1000\n\
         [Clear]\nBuildable=yes\n"
    );
    RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(&text),
        &IniFile::from_str(MCV_ART),
    )
    .expect("Recalc deploy fixture")
}

/// A Simulation on the shared flat arena, whose ground a Construction Yard
/// may stand on.
fn deploy_sim(rules: &RuleSet) -> Simulation {
    let mut sim = Simulation::new();
    crate::sim::arena_fixture::flat_arena(&mut sim, rules);
    sim
}

/// `UnitClass::Deploy` reaches Computer_Paranoid through `0x00505180`
/// (`0x007398D9`, `0x005051AF`), after the base center and before the
/// Recalc: a computer MCV's deploy allies the computer houses against the
/// human.
#[test]
fn a_computer_mcv_deploy_turns_the_computers_paranoid() {
    let mut rules = make_recalc_mcv_rules("0,0,0");
    rules.general.allies_allowed = true;
    let mut sim = deploy_sim(&rules);
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    // Every house is of the fixture's one country, which `[Sides]` lists as
    // Allied: a type outside every list would answer Find_Index's -1 for a
    // ruleset without a `Civilian` side, and Can_Ally refuses that house.
    let americans = sim.interner.intern("Americans");
    for (owner, human) in [("Player", true), ("Americans", false), ("Computer2", false)] {
        let id = sim.interner.intern(owner);
        sim.houses
            .register(crate::sim::house_state::HouseState::new(
                id,
                0,
                Some(americans),
                human,
                5000,
                10,
            ));
    }
    let mcv = sim
        .spawn_object("AMCV", "Americans", 20, 22, 128, &rules)
        .expect("spawn MCV");
    assert!(sim.house_alliances.as_map().is_empty());
    assert!(sim.deploy_mcv(
        mcv,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default()
    ));
    let allies = |name: &str| sim.house_alliances.as_map()[&name.to_ascii_uppercase()].clone();
    assert!(allies("Americans").contains("COMPUTER2"));
    assert!(allies("Computer2").contains("AMERICANS"));
    let player = sim.interner.get("Player").unwrap();
    for computer in ["Americans", "Computer2"] {
        let id = sim.interner.get(computer).unwrap();
        assert_eq!(sim.houses[&id].enemy_house(), Some(player), "{computer}");
    }
}

fn add_house(sim: &mut Simulation, owner: &str, is_human: bool) {
    let owner_id = sim.interner.intern(owner);
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            owner_id,
            0,
            Some(owner_id),
            is_human,
            5000,
            10,
        ));
}

#[test]
fn mcv_redeploy_option_does_not_gate_non_conyard_undeploys_into() {
    let ini = IniFile::from_str(
        "\
[InfantryTypes]
[VehicleTypes]
0=SMIN
[AircraftTypes]
[BuildingTypes]
0=YAREFN
[SMIN]
Strength=2000
Speed=3
[YAREFN]
Strength=1000
UndeploysInto=SMIN
",
    );
    let rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &IniFile::from_str(MCV_ART))
        .expect("rules");
    let mut sim = Simulation::new();
    add_house(&mut sim, "Americans", true);
    let refinery = sim
        .spawn_object("YAREFN", "Americans", 19, 21, 0, &rules)
        .expect("spawn refinery");
    sim.session.game_options_mut_for_test().mcv_redeploy = false;

    assert!(can_undeploy_building_runtime(
        &sim.substrate.entities,
        &sim.interner,
        &sim.session,
        &sim.houses,
        refinery,
        false,
        &rules
    ));
}
