//! Focused native-contract tests for the House base-defence responder.

use super::*;
use crate::map::entities::EntityCategory;
use crate::rules::ini_parser::IniFile;
use crate::rules::object_type::ObjectCategory;
use crate::rules::team_ai_ini::TeamAiDefinitionSource;
use crate::sim::game_entity::GameEntity;
use crate::sim::house_state::HouseState;
use crate::sim::intern::{test_intern, test_interner};
use crate::sim::rng::SimRng;
use crate::sim::team_script_vm::{
    TeamMemberTypeIdentity, TeamScriptAction, TeamScriptDefinition, TeamScriptMember,
    TeamTaskForceDefinition, TeamTaskForceEntry, TeamTypeDefinition,
};
use crate::sim::timer::CdTimer;

#[test]
fn gsi_04_05_response_delay_is_the_native_ftol() {
    assert_eq!(response_delay_frames(0.25), 225);
    assert_eq!(response_delay_frames(-0.25), -225);
}

/// A game-mode-nonzero world at `frame` whose Victim and Enemy houses are
/// computer players, with the victim building (1) and the attacking unit (2).
/// Fixture names go through the thread-local test interner; [`respond`]
/// hands the world a copy of it.
fn response_world(frame: u32, attacker_at: (u16, u16)) -> Simulation {
    let mut sim = Simulation::new();
    sim.session.set_binary_frame_for_test(frame);
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    for (name, side) in [("Victim", 0), ("Enemy", 1)] {
        let id = test_intern(name);
        sim.houses
            .register(HouseState::new(id, side, None, false, 0, 10));
    }
    let victim = GameEntity::test_default_of_category(
        1,
        "VICTIM",
        "Victim",
        4,
        attacker_at.1,
        EntityCategory::Structure,
    );
    sim.substrate.entities.insert(victim);
    let mut attacker =
        GameEntity::test_default(2, "ATTACKER", "Enemy", attacker_at.0, attacker_at.1);
    attacker.lifecycle.set_in_limbo_for_test(false);
    attacker.lifecycle.set_cell_marked_for_test(true);
    sim.substrate.entities.insert(attacker);
    sim
}

/// The victim building (1) calls for help against the attacker (2).
fn respond(sim: &mut Simulation, rules: &RuleSet) {
    sim.interner = test_interner();
    respond_to_base_attack(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &sim.bombs,
        &mut sim.substrate.call_follow_ups,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.object_placement_scope,
        &mut sim.scenario_rng,
        &sim.fog,
        &sim.house_alliances,
        &sim.active_wave_links,
        &mut sim.team_script_vm,
        &sim.houses,
        &sim.map,
        &sim.power_states,
        &mut sim.trigger_runtime,
        rules,
        1,
        2,
    );
    sim.apply_call_follow_ups(rules, &mut crate::sim::world::FrameEffects::default());
}

#[test]
fn gsi_04_05_zero_budget_still_suspends_low_priority_teams_before_scan_exit() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[General]\nSuspendPriority=1\nSuspendDelay=2\n\
         [AI]\nComputerBaseDefenseResponse=0\n\
         [VehicleTypes]\n0=ATTACKER\n\
         [BuildingTypes]\n0=VICTIM\n\
         [ATTACKER]\nStrength=100\nArmor=heavy\nCost=100\n\
         [VICTIM]\nStrength=100\nArmor=wood\n",
    ))
    .expect("zero-budget response fixture");
    let mut sim = response_world(9, (6, 4));
    let victim_owner = test_intern("Victim");
    let member_type = test_intern("DEFENDER");
    let script_id = test_intern("LOW_SCRIPT");
    let task_force_id = test_intern("LOW_TASK_FORCE");
    let team_type_id = test_intern("LOW_TEAM");
    let teams = &mut sim.team_script_vm;
    let member_identity = TeamMemberTypeIdentity {
        category: ObjectCategory::Infantry,
        id: member_type,
    };
    teams.register_script(TeamScriptDefinition {
        id: script_id,
        source: TeamAiDefinitionSource::FixedAimd,
        actions: vec![TeamScriptAction {
            action_id: 2,
            argument: 0,
        }],
    });
    teams.register_task_force(TeamTaskForceDefinition {
        id: task_force_id,
        source: TeamAiDefinitionSource::FixedAimd,
        group: -1,
        entries: vec![TeamTaskForceEntry {
            member_type: member_identity,
            count: 1,
        }],
    });
    teams.register_team_type(TeamTypeDefinition {
        id: team_type_id,
        script_id,
        task_force_id,
        priority: 0,
        is_base_defense: false,
        suicide: false,
        aggressive: false,
        combined_movement_zone: crate::rules::locomotor_type::MovementZone::Fly,
        base_zone_relation_enforced: true,
        transport_crossing_required: false,
    });
    let team_id = teams.create_team_from_type(
        victim_owner,
        team_type_id,
        &[TeamScriptMember {
            entity_id: 99,
            member_type: member_identity,
        }],
        0,
    );
    sim.scenario_rng = SimRng::new(0x0405);
    let rng_before = sim.scenario_rng.logical_state();

    respond(&mut sim, &rules);

    assert!(sim.team_script_vm.team(team_id).unwrap().member_count() == 0);
    assert_eq!(
        sim.team_script_vm
            .team(team_id)
            .unwrap()
            .response_suspension_state(),
        (true, true, true, 9, 1800)
    );
    assert_eq!(sim.scenario_rng.logical_state(), rng_before);
    assert_eq!(
        sim.substrate
            .entities
            .get(2)
            .unwrap()
            .seldom
            .base_defense_response
            .cooldown,
        CdTimer::from_raw(-1, 0)
    );
}

#[test]
fn gsi_04_05_draw_boundary_and_strict_budget_overshoot_are_literal() {
    assert_eq!(response_mission(65, false), ResponseMission::Rescue);
    assert_eq!(response_mission(66, false), ResponseMission::AreaGuard);
    assert_eq!(response_mission(0, true), ResponseMission::AreaGuard);

    assert_eq!(add_assigned_threat(0, 100, 100), (100, false));
    assert_eq!(add_assigned_threat(100, 1, 100), (101, true));
    assert_eq!(add_assigned_threat(i32::MAX, 1, -1), (i32::MIN, false));
}
