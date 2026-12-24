use super::super::*;
use super::*;
use crate::rules::retail_ini_fixture::{retail_battle_rules_for_map, retail_ini};
use crate::rules::rule_policy::RulePolicy;
use crate::rules::team_ai_ini::TeamAiIniRegistry;
use crate::sim::components::NavTargetRef;
use crate::sim::mission::{MissionId, MissionType};
use crate::sim::snapshot::GameSnapshot;
use crate::sim::trigger_runtime::install_team_ai_registry;
use crate::sim::world::FrameEffects;
use crate::sim::world::retain_process_state_for_load;
/// The stock six-member Allied base guard loses four members, then reaches
/// the real Team AI under-strength branch with a friendly unarmed base.
#[test]
fn retail_base_guard_survivors_retreat_toward_a_friendly_building() {
    retail_guard_retreat(true);
}

#[test]
#[ignore = "slow; CI runs it"]
fn retail_base_guard_keeps_centre_when_native_entry_refuses_flat_ground() {
    retail_guard_retreat(false);
}

fn retail_guard_retreat(ramp: bool) {
    let Some(retail) = retail_battle_rules_for_map("XMP03T4.MAP") else {
        return;
    };
    let Some(aimd) = retail_ini("aimd.ini") else {
        return;
    };
    let overlays = crate::rules::overlay_types::OverlayTypeRegistry::from_ini(
        &retail.processed_rules,
        Some(&retail.fixed_art),
    );
    let rules = retail.rules;
    let registry = TeamAiIniRegistry::from_sources(
        &aimd,
        &crate::rules::ini_parser::IniFile::from_str(""),
        RulePolicy::stock_multiplayer(),
    );
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 1302);
    let owner = sim.interner.intern("Americans");
    sim.houses
        .insert_for_test(crate::sim::house_state::HouseState::new(
            owner, 0, None, false, 0, 10,
        ));
    install_team_ai_registry(
        &mut sim.interner,
        &mut sim.team_script_vm,
        &mut sim.trigger_runtime,
        &registry,
        &rules,
    );
    sim.session.set_binary_frame_for_test(100);
    sim.spawn_object("GAPOWR", "Americans", 5, 5, 0, &rules)
        .unwrap();
    // A nearer armed building must not become the retreat anchor.
    sim.spawn_object("GAPILL", "Americans", 18, 18, 0, &rules)
        .unwrap();
    for (index, kind) in ["E1", "E1", "E1", "GGI", "GGI", "GGI"].iter().enumerate() {
        sim.spawn_object(
            kind,
            "Americans",
            23 + index as u16 % 3,
            23 + index as u16 / 3,
            0,
            &rules,
        )
        .unwrap();
    }
    let definition = sim.interner.get("08DA30EC-G").unwrap();
    let team = create_team(
        sim.object_placement_scope_depth(),
        &sim.interner,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.team_script_vm,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.trigger_runtime,
        definition,
        Some(owner),
        &rules,
    )
    .unwrap();
    for _ in 0..6 {
        sim.run_team_ai_pass(&rules, None, &mut FrameEffects::default());
        let state = &sim.team_script_vm.teams[&team];
        if state.members.len() == 6 && state.formed {
            break;
        }
    }
    let state = &sim.team_script_vm.teams[&team];
    assert_eq!(state.members.len(), 6, "stock TaskForce must be recruited");
    assert!(state.formed && state.has_been_full);
    let casualties: Vec<_> = state
        .members
        .iter()
        .take(4)
        .map(|member| member.id)
        .collect();
    for member in casualties {
        sim.uninit_with_rules(member, &rules);
    }
    // Original 4CBC40 passes height=-1 plus the edge direction. On
    // level-zero flat cells, Foot4D9C60 refuses these asks. A source ramp
    // admits them (whole original Infantry/Unit controls in team_retreat.json).
    if ramp {
        set_slopes(&mut sim, 1);
    }
    // Exercise the production restore seam on its documented seed-zero
    // Scenario cursor and freshly published map hierarchy (native load rebuilds it).
    sim.map.overlay_grid = Some(crate::sim::overlay_grid::OverlayGrid::new(32, 32));
    sim.restore_map_authority_after_snapshot_load(&rules, &overlays, None)
        .unwrap();
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    // Player load discards active planning (ClearScene6370B0 / TechnoLoad70BF79).
    sim.reset_planning_after_player_load();
    let before_rng = rng(&sim);
    let timers = {
        let state = &sim.team_script_vm.teams[&team];
        (state.guard_timer, state.suspend_timer)
    };
    let mut restored = snapshot_copy(&sim, &rules, &overlays);
    assert_same_hash(&sim, &restored);
    for world in [&mut sim, &mut restored] {
        world.run_team_ai_pass(&rules, None, &mut FrameEffects::default());
        assert_eq!(rng(world), before_rng, "retreat must not draw RNG");
        let state = &world.team_script_vm.teams[&team];
        assert_eq!((state.guard_timer, state.suspend_timer), timers);
    }
    assert_same_hash(&sim, &restored);
    let state = &sim.team_script_vm.teams[&team];
    assert_eq!(state.members.len(), 2);
    assert!(state.under_strength && !state.formed);
    let Some(TeamTarget::Cell { x, y }) = state.focus else {
        panic!("retreat must choose a cell");
    };
    assert_eq!(state.cursor, -1);
    if ramp {
        assert!(
            x < 12 && y < 12,
            "survivors must fall back to their unarmed base: ({x},{y})"
        );
        for member in &state.members {
            let entity = sim.substrate.entities.get(member.id).unwrap();
            assert_eq!(
                entity.mission.effective(),
                MissionId::from_known(MissionType::Move)
            );
            assert_eq!(
                entity.navigation.nav_com(),
                Some(NavTargetRef::cell(x as u16, y as u16))
            );
            assert_eq!(
                sim.team_script_vm.member_team.get(&member.id).copied(),
                Some(team)
            );
        }
    } else {
        assert!(x >= 20 && y >= 20, "original refuses flat nearby cells");
    }
    // Persist the chosen destination/orders and continue the real pass.
    let mut restored = snapshot_copy(&sim, &rules, &overlays);
    assert_same_hash(&sim, &restored);
    for world in [&mut sim, &mut restored] {
        let session = &mut world.session;
        session.set_binary_frame_for_test(session.binary_frame() + 1);
        world.run_team_ai_pass(&rules, None, &mut FrameEffects::default());
    }
    assert_same_hash(&sim, &restored);
}

fn snapshot_copy(
    sim: &Simulation,
    rules: &RuleSet,
    overlays: &crate::rules::overlay_types::OverlayTypeRegistry,
) -> Simulation {
    let bytes = GameSnapshot::save_validated(sim, 0, 0, "retail-guard-retreat", 0);
    let mut restored = GameSnapshot::load_validated(&bytes, 0, 0, sim.session.map_name())
        .unwrap()
        .sim;
    retain_process_state_for_load(
        &mut restored.substrate.raw_cell_occupation,
        &mut restored.session,
        &mut restored.main_rng,
        &mut restored.mapgen_rng,
        &mut restored.map.resolved_terrain,
        &mut restored.map.shared_cell_dummy,
        crate::sim::world::SnapshotProcessState::Live(sim),
    );
    restored.restore_after_snapshot_load().unwrap();
    restored.rebuild_caches_after_load(
        sim.map.resolved_terrain.as_ref().unwrap().clone(),
        sim.terrain_speed_config().clone(),
        rules,
    );
    restored
        .restore_map_authority_after_snapshot_load(rules, overlays, None)
        .unwrap();
    restored.resolve_type_handles(rules);
    restored
}

fn assert_same_hash(first: &Simulation, second: &Simulation) {
    assert_eq!(
        first.state_hash(),
        second.state_hash(),
        "source owners {:?}; restored owners {:?}",
        first.hash_owner_diagnostics_for_test(),
        second.hash_owner_diagnostics_for_test()
    );
}

fn rng(sim: &Simulation) -> [String; 3] {
    [
        sim.scenario_rng.native_state_hex(),
        sim.main_rng.native_state_hex(),
        sim.mapgen_rng.native_state_hex(),
    ]
}

fn set_slopes(sim: &mut Simulation, slope: u8) {
    let terrain = sim.map.resolved_terrain.as_mut().unwrap();
    for y in 0..32 {
        for x in 0..32 {
            terrain.cell_mut_for_test(x, y).unwrap().slope_type = slope;
        }
    }
}
