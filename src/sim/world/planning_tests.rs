//! Production planning-state regression checks against the bounded native corpus.

use crate::rules::ruleset::RuleSet;
use crate::sim::command::{Command, CommandRecord};
use crate::sim::intern::InternedId;
use crate::sim::mission::mega_mission::mega_mission;
use crate::sim::world::Simulation;
use crate::sim::world::command_schedule::admit_native_command_record;
use crate::sim::world::command_schedule::pending_command_snapshot;
use crate::sim::world::command_schedule::take_due_commands;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::command_schedule::take_frame_commands_for_test;
use crate::sim::world::network_commands::network_command_queues;
use crate::sim::world::planning::apply_planning_record;
use crate::sim::world::planning::encode_plan_commit_record;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::planning::encode_plan_connect_record;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::planning::encode_plan_node_delete_record;
use crate::sim::world::planning::encode_plan_node_delete_record_for_node;
use crate::sim::world::planning::encode_planning_order_record;
use crate::sim::world::planning::planning_acknowledge;
use crate::sim::world::planning::planning_connect_actors;
use crate::sim::world::planning::planning_detach_actor;
use crate::sim::world::planning::planning_draw_graph;
use crate::sim::world::planning::planning_has_remaining_nodes;
use crate::sim::world::planning::planning_hover_node;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::planning::planning_node_at_cell;
use crate::sim::world::planning::planning_node_coords;
use crate::sim::world::planning::planning_paths;
use crate::sim::world::planning::planning_start_actor;
use crate::sim::world::planning::publish_planning_commands;
use crate::sim::world::planning::validate_planning_references;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::sim_frame_upkeep::install_fixture_path_grid;
use crate::sim::world::sim_state_access::effective_shared_cell_dummy;
use crate::sim::world::sim_state_access::install_control_grants;
use crate::sim::world::sim_state_access::install_resolved_terrain_for_new_map;
use crate::sim::world::world_commands::decode_native_command_record;
use crate::util::save_codec;
/// A destroyed token leaves the registration order; the others keep their
/// places, an actor without a token changes nothing, and a new token joins
/// the end.
#[test]
fn destroying_a_token_keeps_the_others_in_registration_order() {
    let mut sim = Simulation::new();
    for actor in [7, 3, 9, 5] {
        super::initialize_planning_token(&mut sim.planning, actor);
    }
    for actor in [3, 4, 3] {
        super::destroy_planning_token(
            &sim.substrate.entities,
            &sim.session,
            &sim.houses,
            &mut sim.planning,
            actor,
        );
    }
    assert_eq!(sim.planning.token_order_for_test(), [7, 9, 5]);
    assert_eq!(sim.planning.registered_tokens_for_test(), [5, 7, 9]);
    super::initialize_planning_token(&mut sim.planning, 3);
    assert_eq!(sim.planning.token_order_for_test(), [7, 9, 5, 3]);
}

#[test]
fn tombstoned_token_compaction_preserves_order_and_save_codec_roundtrip() {
    let mut sim = Simulation::new();
    for actor in 1..=300u64 {
        super::initialize_planning_token(&mut sim.planning, actor);
    }
    // Remove > half of the 300 tokens to trigger lazy compaction (> 256 && live*2 < len).
    for actor in (1..=300u64).filter(|a| a % 3 != 0) {
        super::destroy_planning_token(
            &sim.substrate.entities,
            &sim.session,
            &sim.houses,
            &mut sim.planning,
            actor,
        );
    }
    let expected: Vec<u64> = (1..=300u64).filter(|a| a % 3 == 0).collect();
    assert_eq!(sim.planning.token_order_for_test(), expected);
    assert_eq!(sim.planning.registered_tokens_for_test(), expected);
    // Re-add one token at the end, then verify save_codec wire round-trip.
    super::initialize_planning_token(&mut sim.planning, 999);
    let mut expected_after = expected;
    expected_after.push(999);
    assert_eq!(sim.planning.token_order_for_test(), expected_after);
    let encoded = crate::util::save_codec::serialize(&sim.planning).expect("save_codec serialize");
    let decoded: super::PlanningState =
        crate::util::save_codec::deserialize(&encoded).expect("save_codec deserialize");
    assert_eq!(decoded.token_order_for_test(), expected_after);
    assert_eq!(decoded.registered_tokens_for_test(), expected_after);
}

#[test]
fn edit_append_commit_preserves_missions_and_shares_same_frame_nodes() {
    let (mut sim, rules, owner) = fixture();
    let before = sim.substrate.entities.get(1).unwrap().mission.clone();
    append(&mut sim, &rules, owner, 1, (12, 15));
    append(&mut sim, &rules, owner, 2, (12, 15));
    assert_eq!(sim.planning.nodes.len(), 1);
    assert_eq!(
        sim.planning.nodes[&0]
            .orders
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(sim.substrate.entities.get(1).unwrap().mission, before);
    assert!(
        planning_paths(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner
        )
        .iter()
        .all(|view| view.editing)
    );
    let commit = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
    apply(&mut sim, &rules, commit);
    assert!(
        planning_paths(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner
        )
        .iter()
        .all(|view| !view.editing)
    );
    let session = &mut sim.session;
    session.set_binary_frame_for_test(session.binary_frame() + 1);
    append(&mut sim, &rules, owner, 1, (16, 15));
    assert_eq!(sim.planning.paths[&1].pending, 1);
    assert_eq!(
        planning_paths(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner
        )[0]
        .cells,
        vec![(12, 15), (16, 15)]
    );
}

/// `0x00639A50`: an append from one member of a shared tail puts every member
/// on the new node with itself as source, and that member's own same-frame
/// event then finds the node and adds nothing (`0x00638208`).
#[test]
fn appending_from_a_shared_tail_moves_the_whole_group() {
    let (mut sim, rules, owner) = fixture();
    append(&mut sim, &rules, owner, 1, (12, 15));
    append(&mut sim, &rules, owner, 2, (12, 15));
    append(&mut sim, &rules, owner, 1, (16, 15));
    assert_eq!(sim.planning.paths[&2].nodes, sim.planning.paths[&1].nodes);
    let tail = *sim.planning.paths[&2].nodes.last().unwrap();
    let source = sim.planning.nodes[&tail].order(2).unwrap().payload()[0..4].to_vec();
    assert_eq!(source, 2i32.to_le_bytes());
    sim.sound_events.clear_for_test();
    append(&mut sim, &rules, owner, 2, (16, 15));
    assert_eq!(sim.planning.paths[&2].nodes.len(), 2);
    assert_eq!(sim.planning.nodes.len(), 2);
    // 0x00638210 jumps past the command sound for a joining member.
    assert!(sim.sound_events.as_slice().is_empty());
}

fn fixture() -> (Simulation, RuleSet, InternedId) {
    let rules = RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
        "[VehicleTypes]\n0=TEST\n[TEST]\nStrength=100\nSpeed=4\nLocomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\nMovementZone=Normal\n",
    )).unwrap();
    let mut sim = Simulation::new();
    let grid = crate::sim::pathfinding::PathGrid::new(40, 40);
    install_fixture_path_grid(&mut sim.map.path_grid, Some(&grid));
    let owner = sim.interner.intern("Americans");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 0, 10,
        ));
    sim.session.set_current_house_for_test(Some(owner));
    for actor in 1..=3 {
        assert_eq!(sim.substrate.allocate_stable_id(), actor);
        crate::sim::world::lifecycle_tests::insert_entity(
            &mut sim,
            actor,
            crate::map::entities::EntityCategory::Unit,
        );
        let entity = sim.substrate.entities.get_mut(actor).unwrap();
        entity.lifecycle.set_in_limbo_for_test(false);
        entity.seldom.in_logic_vector.set_for_test(true);
        entity.locomotor = Some(
            crate::sim::movement::locomotor::LocomotorState::from_object_type(
                rules.object("TEST").unwrap(),
                0,
            ),
        );
    }
    sim.substrate.logic.set_order_for_test(vec![1, 2, 3]);
    (sim, rules, owner)
}

fn apply(sim: &mut Simulation, rules: &RuleSet, record: CommandRecord) {
    let envelope = decode_native_command_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &record,
        sim.session.tick(),
    )
    .unwrap();
    assert!(sim.apply_command("Americans", &envelope.payload, Some(rules)));
    // This component fixture closes the post-DoList publication rung.
    publish_planning_commands(
        &sim.session,
        &mut sim.pending_commands,
        &sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        &mut sim.planning,
    );
}

fn append(sim: &mut Simulation, rules: &RuleSet, owner: InternedId, actor: u64, cell: (u16, u16)) {
    let record = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        owner,
        &Command::Move {
            entity_id: actor,
            target_rx: cell.0,
            target_ry: cell.1,
        },
        None,
    )
    .unwrap();
    apply(sim, rules, record);
}

fn shared_plan_world() -> (Simulation, RuleSet, InternedId) {
    use crate::sim::control_authority::{ControlGrant, ControlGrantLevel};
    use crate::sim::house_state::HouseState;
    use crate::sim::scenario_session::ScenarioGameMode;
    use std::num::NonZeroU8;

    let (mut sim, rules, primary) = fixture();
    let beta = sim.intern("Beta");
    let gamma = sim.intern("Gamma");
    sim.houses
        .register(HouseState::new(beta, 1, None, false, 0, 10));
    sim.houses
        .register(HouseState::new(gamma, 2, None, false, 0, 10));
    sim.change_owner(1, beta);
    sim.change_owner(2, beta);
    sim.change_owner(3, gamma);
    sim.session.set_game_mode(ScenarioGameMode::Lan);
    sim.session.install_network_timing(10);
    sim.session
        .install_shared_house_sources(vec![0, 0], Some(0));
    network_command_queues(
        &sim.substrate.entities,
        &mut sim.session,
        &sim.houses,
        &mut sim.pending_commands,
        &mut sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        sim.replaying_recorded_commands,
    )
    .install_timing(0, NonZeroU8::new(5).unwrap(), [0, 1]);
    install_control_grants(
        &mut sim.session,
        &sim.houses,
        vec![
            ControlGrant {
                source: 0,
                house: 1,
                level: ControlGrantLevel::FullControl,
            },
            ControlGrant {
                source: 1,
                house: 1,
                level: ControlGrantLevel::UnitsOnly,
            },
            ControlGrant {
                source: 0,
                house: 2,
                level: ControlGrantLevel::UnitsOnly,
            },
        ],
    )
    .unwrap();
    (sim, rules, primary)
}

fn execute_shared_plan(
    sim: &mut Simulation,
    rules: &RuleSet,
    sender: i8,
    mut record: CommandRecord,
) {
    record.set_issue_header(record.opcode(), i32::from(sender), record.frame_stamp());
    assert!(admit_native_command_record(
        &sim.session,
        &mut sim.pending_commands,
        &sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        record
    ));
    sim.apply_due_commands(
        &[],
        rules,
        sim.session.tick(),
        &mut crate::sim::world::FrameEffects::default(),
    );
}

fn append_shared(
    sim: &mut Simulation,
    rules: &RuleSet,
    primary: InternedId,
    sender: i8,
    actor: u64,
    cell: (u16, u16),
) {
    let record = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        primary,
        &Command::Move {
            entity_id: actor,
            target_rx: cell.0,
            target_ry: cell.1,
        },
        None,
    )
    .unwrap();
    execute_shared_plan(sim, rules, sender, record);
}

#[test]
fn custom_snapshot_resumes_a_shared_plan_through_source_scoped_commands() {
    use crate::sim::mission::{MissionId, MissionType};
    use crate::sim::snapshot::GameSnapshot;

    let (mut sim, rules, primary) = shared_plan_world();
    for actor in [1, 2] {
        sim.substrate
            .entities
            .get_mut(actor)
            .unwrap()
            .mission
            .set_current_for_test(MissionId::from_known(MissionType::Guard), 0);
    }
    append_shared(&mut sim, &rules, primary, 0, 1, (12, 15));
    append_shared(&mut sim, &rules, primary, 1, 2, (12, 15));

    let bytes = GameSnapshot::save_validated(&sim, 17, 19, "shared plan", 0);
    let snapshot = GameSnapshot::load_validated(&bytes, 17, 19, sim.session.map_name()).unwrap();
    let mut restored = snapshot.restore_references_for_test().unwrap();
    assert_eq!(restored.state_hash(), sim.state_hash());

    let commit = encode_plan_commit_record(&sim.session, &sim.houses, primary).unwrap();
    execute_shared_plan(&mut restored, &rules, 1, commit.clone());
    execute_shared_plan(&mut sim, &rules, 1, commit);
    assert!(restored.planning.paths[&1].executing && restored.planning.paths[&2].executing);
    assert_eq!(restored.state_hash(), sim.state_hash());
}

/// The node start queues Deliberate with commence 1 (`0x00638606`), so a
/// ready object makes it current at once and queues nothing.
#[test]
fn guard_commit_consumes_first_node_stages_deliberate_and_retains_next_node() {
    let (mut sim, rules, owner) = fixture();
    append(&mut sim, &rules, owner, 1, (12, 15));
    append(&mut sim, &rules, owner, 1, (16, 15));
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .mission
        .set_current_for_test(
            crate::sim::mission::MissionId::from_known(crate::sim::mission::MissionType::Guard),
            0,
        );
    // Default rate5 makes the following frame a real publication boundary.
    sim.session.set_binary_frame_for_test(4);
    let commit = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
    apply(&mut sim, &rules, commit);
    let path = &sim.planning.paths[&1];
    assert!(path.executing);
    assert_eq!(path.nodes.len(), 1);
    assert_eq!(path.pending, -1);
    assert_eq!(path.current.as_ref().unwrap().payload()[22], 2);
    let mission = &sim.substrate.entities.get(1).unwrap().mission;
    assert_eq!(
        mission.current().known(),
        Some(crate::sim::mission::MissionType::Deliberate)
    );
    assert_eq!(mission.queued(), crate::sim::mission::MissionId::NONE);
    assert!(take_due_commands(&sim.session, &mut sim.pending_commands).is_empty());
    let session = &mut sim.session;
    session.set_tick_for_test(session.tick() + 1);
    session.set_binary_frame_for_test(session.binary_frame().wrapping_add(1));
    let due = take_frame_commands_for_test(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &mut sim.pending_commands,
        &mut sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        sim.replaying_recorded_commands,
    );
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].execute_tick, sim.session.tick() + 1);
    assert!(matches!(&due[0].payload, Command::PlanningRecord { record }
        if record.payload()[22] == 2 && record.frame_stamp() == sim.session.binary_frame() as i32));
}

#[test]
fn planning_internal_checkpoint_restores_shared_nodes_loops_current_records_and_hash() {
    use crate::sim::snapshot::GameSnapshot;
    let (mut sim, rules, owner) = fixture();
    // Snapshot loading intentionally reseeds the unsaved Scenario RNG to zero.
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    let empty_hash = sim.state_hash();
    for actor in [1, 2] {
        append(&mut sim, &rules, owner, actor, (12, 15));
    }
    append(&mut sim, &rules, owner, 1, (16, 15));
    let connect = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        1,
        (12, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, connect);
    let mut record = sim.planning.nodes[&0].order(1).unwrap().clone();
    record.payload_mut()[22] = 2;
    let path = sim.planning.paths.get_mut(&1).unwrap();
    path.current = Some(record);
    path.executing = true;
    let hash = sim.state_hash();
    assert_ne!(hash, empty_hash);
    let bytes = GameSnapshot::save(&sim, 0, 0, "planning", 0);
    let mut restored = GameSnapshot::load(&bytes).unwrap().sim;
    assert_eq!(restored.state_hash(), hash);
    assert_eq!(
        save_codec::serialize(&restored.planning).unwrap(),
        save_codec::serialize(&sim.planning).unwrap()
    );
    assert_eq!(restored.planning.paths[&1].loop_start, Some(0));
    assert!(restored.planning.paths[&1].executing);
    restored.planning.paths.get_mut(&1).unwrap().pending += 1;
    assert_ne!(restored.state_hash(), hash);
}

#[test]
fn ownership_transfer_detaches_path_preserves_generated_event_and_restores_snapshot() {
    use crate::sim::mission::{MissionId, MissionType};
    use crate::sim::snapshot::GameSnapshot;
    let (mut sim, rules, owner) = fixture();
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    for cell in [(12, 15), (16, 15), (20, 15)] {
        append(&mut sim, &rules, owner, 1, cell);
    }
    append(&mut sim, &rules, owner, 2, (20, 15));
    for (actor, mission) in [(1, MissionType::Guard), (2, MissionType::Move)] {
        sim.substrate
            .entities
            .get_mut(actor)
            .unwrap()
            .mission
            .set_current_for_test(MissionId::from_known(mission), 0);
    }
    sim.session.set_binary_frame_for_test(4);
    let commit = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
    let envelope = decode_native_command_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &commit,
        sim.session.tick(),
    )
    .unwrap();
    assert!(sim.apply_command("Americans", &envelope.payload, Some(&rules)));
    let pending = sim.planning.pending_publication.clone();
    assert_eq!(pending.len(), 1);
    assert!(
        pending_command_snapshot(
            &sim.substrate.entities,
            &sim.session,
            &sim.houses,
            &sim.pending_commands,
            &sim.local_commands
        )
        .is_empty()
    );
    let new_owner = sim.interner.intern("Russians");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            new_owner, 1, None, false, 0, 10,
        ));
    // Techno701585 ->638840 clears the path, not PlanMgr's independent copy.
    sim.change_owner(1, new_owner);
    assert_eq!(sim.substrate.entities.get(1).unwrap().owner(), new_owner);
    assert!(sim.planning.paths[&1].nodes.is_empty());
    assert!(sim.planning.paths[&1].executing);
    assert_eq!(sim.planning.nodes.len(), 1);
    assert!(
        sim.planning
            .nodes
            .values()
            .all(|node| !node.orders.contains_key(&1))
    );
    assert_eq!(
        planning_paths(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner
        )[0]
        .cells,
        vec![(20, 15)]
    );
    assert_eq!(sim.planning.pending_publication, pending);
    let hash = sim.state_hash();
    let bytes = GameSnapshot::save(&sim, 0, 0, "planning", 0);
    let mut restored = save_codec::deserialize::<GameSnapshot>(&bytes).unwrap().sim;
    restored.restore_after_snapshot_load().unwrap();
    assert_eq!(restored.state_hash(), hash);
    assert!(restored.planning.paths[&1].nodes.is_empty());
    assert!(restored.planning.paths[&1].executing);
    assert_eq!(
        planning_paths(
            &restored.substrate.entities,
            &restored.substrate.voxel_anims,
            &restored.terrain_objects,
            restored.map.resolved_terrain.as_ref(),
            &restored.planning,
            owner
        )[0]
        .cells,
        vec![(20, 15)]
    );
    assert_eq!(restored.planning.pending_publication, pending);
    publish_planning_commands(
        &sim.session,
        &mut sim.pending_commands,
        &sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        &mut sim.planning,
    );
    publish_planning_commands(
        &restored.session,
        &mut restored.pending_commands,
        &restored.local_commands,
        &restored.dispatch_reserved_slots,
        &mut restored.frame_command_admissions,
        &mut restored.planning,
    );
    let generated = pending_command_snapshot(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &sim.pending_commands,
        &sim.local_commands,
    );
    assert_eq!(generated.len(), 1);
    assert_eq!(
        pending_command_snapshot(
            &restored.substrate.entities,
            &restored.session,
            &restored.houses,
            &restored.pending_commands,
            &restored.local_commands
        ),
        generated
    );
    assert!(sim.planning.pending_publication.is_empty());
    assert_eq!(restored.state_hash(), sim.state_hash());
    let session = &mut sim.session;
    session.set_tick_for_test(session.tick() + 1);
    session.set_binary_frame_for_test(session.binary_frame().wrapping_add(1));
    let due = take_frame_commands_for_test(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &mut sim.pending_commands,
        &mut sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        sim.replaying_recorded_commands,
    );
    assert_eq!(due, generated);
    sim.apply_due_commands(
        &due,
        &rules,
        sim.session.tick() + 1,
        &mut crate::sim::world::FrameEffects::default(),
    );
    assert_eq!(
        sim.substrate.entities.get(1).unwrap().navigation.nav_com(),
        Some(crate::sim::components::NavTargetRef::cell(12, 15)),
        "a published flag2 event still executes after capture"
    );
    assert_eq!(sim.substrate.entities.get(1).unwrap().owner(), new_owner);
    assert!(!planning_has_remaining_nodes(&sim.planning, 1));
    assert!(!sim.planning.paths[&1].executing);
}

#[test]
fn same_batch_commit_precedes_staged_edit_and_next_batch_commit_starts_path() {
    use crate::sim::command::CommandEnvelope;
    use crate::sim::world::FrameEffects;
    let (mut sim, rules, owner) = fixture();
    sim.session.set_binary_frame_for_test(4);
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .mission
        .set_current_for_test(
            crate::sim::mission::MissionId::from_known(crate::sim::mission::MissionType::Guard),
            0,
        );
    let edit = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        owner,
        &Command::Move {
            entity_id: 1,
            target_rx: 12,
            target_ry: 15,
        },
        None,
    )
    .unwrap();
    let commit = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
    let batch = [edit, commit]
        .map(|record| CommandEnvelope::new(owner, 1, Command::PlanningRecord { record }));
    sim.apply_due_commands(&batch, &rules, 1, &mut FrameEffects::default());
    publish_planning_commands(
        &sim.session,
        &mut sim.pending_commands,
        &sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        &mut sim.planning,
    );
    assert_eq!(
        sim.planning.paths[&1].pending, 0,
        "commit runs before staged flag1 even when flag1 was inserted first"
    );
    assert!(!sim.planning.paths[&1].executing);
    assert!(take_due_commands(&sim.session, &mut sim.pending_commands).is_empty());
    let commit = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
    let batch = [CommandEnvelope::new(
        owner,
        2,
        Command::PlanningRecord { record: commit },
    )];
    sim.session.set_tick_for_test(1);
    sim.apply_due_commands(&batch, &rules, 2, &mut FrameEffects::default());
    publish_planning_commands(
        &sim.session,
        &mut sim.pending_commands,
        &sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        &mut sim.planning,
    );
    assert_eq!(sim.planning.paths[&1].pending, -1);
    assert!(sim.planning.paths[&1].executing);
    assert!(take_due_commands(&sim.session, &mut sim.pending_commands).is_empty());
    let session = &mut sim.session;
    session.set_tick_for_test(session.tick() + 1);
    session.set_binary_frame_for_test(session.binary_frame().wrapping_add(1));
    let due = take_frame_commands_for_test(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &mut sim.pending_commands,
        &mut sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        sim.replaying_recorded_commands,
    );
    assert_eq!(due.len(), 1);
    assert!(
        matches!(&due[0].payload, Command::PlanningRecord { record } if record.payload()[22] == 2)
    );
}

#[test]
fn planning_restore_rejects_broken_graph_record_actor_and_house_references() {
    use crate::sim::snapshot::GameSnapshot;
    let (mut sim, rules, owner) = fixture();
    append(&mut sim, &rules, owner, 1, (12, 15));
    for corrupt in 0..8 {
        let mut planning = sim.planning.clone();
        match corrupt {
            0 => planning.next_node = 0,
            1 => planning.nodes.get_mut(&0).unwrap().id = 9,
            2 => planning.paths.get_mut(&1).unwrap().nodes[0] = 9,
            3 => planning.paths.get_mut(&1).unwrap().pending = 2,
            4 => planning.paths.get_mut(&1).unwrap().loop_start = Some(1),
            5 => planning.nodes.get_mut(&0).unwrap().member_order.clear(),
            6 => planning.paths.get_mut(&1).unwrap().nodes.clear(),
            7 => {
                let record = planning
                    .nodes
                    .get_mut(&0)
                    .unwrap()
                    .orders
                    .get_mut(&1)
                    .unwrap()
                    .front_mut()
                    .unwrap();
                record.record.payload_mut()[0..4].copy_from_slice(&2_i32.to_le_bytes());
            }
            _ => unreachable!(),
        }
        let bytes = save_codec::serialize(&planning).unwrap();
        assert!(
            save_codec::deserialize::<super::PlanningState>(&bytes).is_err(),
            "corrupt planning case {corrupt}"
        );
    }
    for missing_actor in [true, false] {
        let (mut sim, rules, owner) = fixture();
        append(&mut sim, &rules, owner, 1, (12, 15));
        if missing_actor {
            sim.substrate.entities.remove(1);
        } else {
            sim.houses.remove_for_test(&owner);
        }
        let bytes = GameSnapshot::save(&sim, 0, 0, "planning", 0);
        let mut restored = save_codec::deserialize::<GameSnapshot>(&bytes).unwrap().sim;
        assert!(matches!(
            restored.restore_after_snapshot_load(),
            Err(crate::sim::snapshot::SnapshotRestoreError::InvalidPlanningReferences { .. })
        ));
    }
}

#[test]
fn planning_restore_retains_stale_encounter_entries_after_member_detach() {
    let (mut sim, rules, owner) = fixture();
    for actor in [1, 2] {
        append(&mut sim, &rules, owner, actor, (12, 15));
    }
    planning_detach_actor(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &mut sim.planning,
        1,
    );
    assert_eq!(sim.planning.nodes[&0].member_order, vec![1, 2]);
    let bytes = save_codec::serialize(&sim.planning).unwrap();
    sim.planning = save_codec::deserialize(&bytes).unwrap();
    let connect = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        3,
        (12, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, connect);
    assert_eq!(sim.planning.paths[&3].nodes, sim.planning.paths[&2].nodes);
}

fn planning_spawn_fixture() -> (
    Simulation,
    RuleSet,
    crate::rules::overlay_types::OverlayTypeRegistry,
    InternedId,
) {
    let (mut sim, rules, registry) = crate::sim::world::entry_test_fixture::fixture_with_rules(
        "[VehicleTypes]\n0=PLANNER\n[PLANNER]\nStrength=100\nSpeed=8\nSpeedType=Track\nMovementZone=Normal\nLocomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n",
    );
    let owner = sim.interner.intern("Americans");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 0, 10,
        ));
    sim.session.set_current_house_for_test(Some(owner));
    (sim, rules, registry, owner)
}

#[test]
fn two_planned_move_legs_progress_through_spawn_and_master_frame_lifecycle() {
    use crate::sim::command::CommandEnvelope;
    let (mut sim, rules, registry, owner) = planning_spawn_fixture();
    let actor = sim
        .spawn_object_with_overlay_registry("PLANNER", "Americans", 15, 15, 0, &rules, &registry)
        .unwrap();
    let initial = sim.substrate.entities.get(actor).unwrap().position;
    for cell in [(16, 15), (17, 15)] {
        append(&mut sim, &rules, owner, actor, cell);
    }
    let record = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
    let commit = CommandEnvelope::new(
        owner,
        sim.session.tick() + 1,
        Command::PlanningRecord { record },
    );
    let grid = sim.map.path_grid.clone();
    sim.advance_tick(
        &[commit],
        Some(&rules),
        grid.as_deref(),
        Some(&registry),
        67,
    );
    let mut saw_first = false;
    let mut finished = false;
    for _ in 0..600 {
        let due = take_due_commands(&sim.session, &mut sim.pending_commands);
        sim.advance_tick(&due, Some(&rules), grid.as_deref(), Some(&registry), 67);
        let entity = sim.substrate.entities.get(actor).unwrap();
        saw_first |= entity.position.rx() == 16 && entity.position.ry() == 15;
        if entity.position.rx() == 17
            && entity.position.ry() == 15
            && entity.navigation.nav_com().is_none()
        {
            finished = true;
            break;
        }
    }
    assert!(saw_first, "production movement must visit the first leg");
    assert!(
        finished,
        "production Move completion/idle must start and finish the second leg"
    );
    let position = sim.substrate.entities.get(actor).unwrap().position;
    assert_ne!((position.rx(), position.ry()), (initial.rx(), initial.ry()));
    assert!(
        planning_paths(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner
        )
        .is_empty(),
        "finished nonloop route releases its path"
    );
}

#[test]
fn object_nodes_follow_live_xyz_share_and_retain_target_through_connect_delete() {
    let (mut sim, rules, owner) = fixture();
    sim.substrate
        .entities
        .get_mut(3)
        .unwrap()
        .position
        .set_rx_for_test(20);
    sim.substrate
        .entities
        .get_mut(3)
        .unwrap()
        .position
        .set_ry_for_test(18);
    let record = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        owner,
        &Command::Attack {
            attacker_id: 1,
            target_id: 3,
        },
        None,
    )
    .unwrap();
    apply(&mut sim, &rules, record);
    assert_eq!(
        planning_paths(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner
        )[0]
        .cells,
        vec![(20, 18)]
    );
    sim.substrate
        .entities
        .get_mut(3)
        .unwrap()
        .position
        .set_rx_for_test(21);
    assert!(!planning_node_at_cell(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (20, 18)
    ));
    assert!(planning_node_at_cell(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (21, 18)
    ));
    let record = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        owner,
        &Command::Attack {
            attacker_id: 2,
            target_id: 3,
        },
        None,
    )
    .unwrap();
    apply(&mut sim, &rules, record);
    assert_eq!(
        sim.planning.nodes.len(),
        1,
        "live XYZ and frame share the moved object node"
    );
    let connect = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        3,
        (21, 18),
    )
    .unwrap();
    assert_eq!(
        super::read_target(&connect, 5),
        Some(crate::sim::command::MegaMissionTarget::Object { id: 3 })
    );
    apply(&mut sim, &rules, connect);
    assert_eq!(sim.planning.paths[&3].nodes, sim.planning.paths[&1].nodes);
    let delete = encode_plan_node_delete_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (21, 18),
    )
    .unwrap();
    sim.substrate
        .entities
        .get_mut(3)
        .unwrap()
        .position
        .set_rx_for_test(22);
    apply(&mut sim, &rules, delete);
    assert!(sim.planning.nodes.is_empty());
    assert!(
        sim.planning
            .paths
            .values()
            .all(|path| path.nodes.is_empty())
    );
}

#[test]
fn object_node_sharing_compares_z_and_screen_hit_box_is_half_open() {
    let (mut sim, rules, owner) = fixture();
    for actor in [2, 3] {
        let position = &mut sim.substrate.entities.get_mut(actor).unwrap().position;
        position.set_rx_for_test(20);
        position.set_ry_for_test(18);
        position.set_exact_z_leptons_for_test(Some(if actor == 2 { 0 } else { 104 }));
    }
    for (actor, target) in [(1, 2), (2, 3)] {
        let record = encode_planning_order_record(
            &sim.substrate.entities,
            &sim.session,
            &sim.houses,
            owner,
            &Command::Attack {
                attacker_id: actor,
                target_id: target,
            },
            None,
        )
        .unwrap();
        apply(&mut sim, &rules, record);
    }
    assert_eq!(
        sim.planning.nodes.len(),
        2,
        "same cell with different Z does not share"
    );
    let coord = planning_node_coords(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        1,
    )
    .unwrap();
    let (x, y) = crate::util::lepton::absolute_leptons_to_screen(coord.x, coord.y, coord.z);
    let point = [x as i32, y as i32];
    assert!(
        planning_hover_node(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner,
            &[],
            [point[0] - 8, point[1] - 8]
        )
        .is_some()
    );
    assert!(
        planning_hover_node(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner,
            &[],
            [point[0] + 8, point[1]]
        )
        .is_none()
    );
    let node = planning_hover_node(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        &[],
        point,
    )
    .unwrap();
    let delete = encode_plan_node_delete_record_for_node(
        &sim.substrate.entities,
        &sim.interner,
        &sim.session,
        &sim.houses,
        &sim.planning,
        owner,
        node,
    )
    .unwrap();
    assert_eq!(
        super::read_target(&delete, 0),
        Some(crate::sim::command::MegaMissionTarget::Object { id: 3 })
    );
}

#[test]
fn planning_target_priority_is_secondary_auxiliary_destination() {
    use crate::sim::command::{MegaMissionOrder, MegaMissionRecord, MegaMissionTarget};
    let mut record = CommandRecord::encode(4, 0, 0, &[]).unwrap();
    MegaMissionRecord {
        auxiliary: MegaMissionTarget::Null,
        house_id: 0,
        frame: 0,
        source_id: 1,
        order: MegaMissionOrder::AttackMove {
            target: MegaMissionTarget::Object { id: 3 },
            destination: MegaMissionTarget::Cell { x: 20, y: 18 },
        },
    }
    .write_into(&mut record)
    .unwrap();
    assert_eq!(
        super::planning_record_target(&record),
        Some(MegaMissionTarget::Object { id: 3 })
    );
    record.payload_mut()[11] = 0;
    let (value, kind) = MegaMissionTarget::Object { id: 2 }.token().unwrap();
    record.payload_mut()[17..21].copy_from_slice(&value.to_le_bytes());
    record.payload_mut()[21] = kind;
    assert_eq!(
        super::planning_record_target(&record),
        Some(MegaMissionTarget::Object { id: 2 })
    );
    record.payload_mut()[21] = 0;
    assert_eq!(
        super::planning_record_target(&record),
        Some(MegaMissionTarget::Cell { x: 20, y: 18 })
    );
}

#[test]
fn planning_append_rejects_exact_sixteen_and_any_loop() {
    use super::PlanningAppendMessage::{NodeMaximum, PostLoop};
    use crate::sim::world::lifecycle::LifecycleOutput::{
        PlanningAppendRefused, PlanningFramePassQueued,
    };
    let (mut sim, rules, owner) = fixture();
    // Distinct cells: a same-frame append onto a node the actor is already on
    // adds nothing (0x00638208).
    for x in 4..19 {
        append(&mut sim, &rules, owner, 1, (x, 10));
    }
    // 0x006383B4: the sixteenth node queues NodeMaximum for the frame pass.
    sim.lifecycle_outputs.clear_for_test();
    append(&mut sim, &rules, owner, 1, (19, 10));
    assert!(
        sim.lifecycle_outputs
            .as_slice()
            .contains(&PlanningFramePassQueued {
                owner,
                message: NodeMaximum,
            })
    );
    sim.lifecycle_outputs.clear_for_test();
    let record = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        owner,
        &Command::Move {
            entity_id: 1,
            target_rx: 16,
            target_ry: 15,
        },
        None,
    )
    .unwrap();
    assert!(!apply_planning_record(
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &mut sim.lifecycle_outputs,
        &mut sim.sound_events,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.planning,
        None,
        "Americans".into(),
        &record,
        crate::rules::ruleset::RuleSet::empty_for_test()
    ));
    assert_eq!(sim.planning.paths[&1].nodes.len(), 16);
    assert_eq!(
        sim.lifecycle_outputs.as_slice(),
        [PlanningAppendRefused {
            owner,
            message: NodeMaximum,
        }]
    );
    append(&mut sim, &rules, owner, 2, (20, 15));
    let record = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        2,
        (20, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, record);
    sim.lifecycle_outputs.clear_for_test();
    let record = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        owner,
        &Command::Move {
            entity_id: 2,
            target_rx: 16,
            target_ry: 15,
        },
        None,
    )
    .unwrap();
    assert!(!apply_planning_record(
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &mut sim.lifecycle_outputs,
        &mut sim.sound_events,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.planning,
        None,
        "Americans".into(),
        &record,
        crate::rules::ruleset::RuleSet::empty_for_test()
    ));
    assert_eq!(
        sim.lifecycle_outputs.as_slice(),
        [PlanningAppendRefused {
            owner,
            message: PostLoop,
        }]
    );
}

#[test]
fn connect_rotates_source_loop_suffix_and_preserves_auxiliary_provenance() {
    for clicked in [0, 1, 2] {
        let (mut sim, rules, owner) = fixture();
        for cell in [(12, 15), (16, 15), (20, 15)] {
            append(&mut sim, &rules, owner, 1, cell);
        }
        let loop_record = encode_plan_connect_record(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            &sim.session,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner,
            1,
            (16, 15),
        )
        .unwrap();
        apply(&mut sim, &rules, loop_record);
        let target_cell = [(12, 15), (16, 15), (20, 15)][clicked];
        let connect = encode_plan_connect_record(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            &sim.session,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner,
            2,
            target_cell,
        )
        .unwrap();
        apply(&mut sim, &rules, connect);
        let expected = match clicked {
            0 => vec![0, 1, 2],
            1 => vec![1, 2],
            _ => vec![2, 1],
        };
        assert_eq!(sim.planning.paths[&2].nodes, expected);
        assert_eq!(
            sim.planning.paths[&2].loop_start,
            Some(usize::from(clicked == 0))
        );
        assert!(sim.planning.paths[&2].loop_changed);
        let template = sim.planning.nodes[&(clicked as u64)].order(1).unwrap();
        let record = sim.planning.nodes[&(clicked as u64)].order(2).unwrap();
        assert_eq!(
            i32::from_le_bytes(record.payload()[0..4].try_into().unwrap()),
            2
        );
        assert_eq!(
            &record.payload()[17..22],
            &template.payload()[17..22],
            "connect rewrites only source, preserving native auxiliary provenance"
        );
        let bytes = save_codec::serialize(&sim.planning).unwrap();
        sim.planning = save_codec::deserialize(&bytes).unwrap();
    }
}

#[test]
fn connect_actor_group_follows_tail_encounter_order_and_deduplicates() {
    let (mut sim, rules, owner) = fixture();
    for actor in [2, 1] {
        append(&mut sim, &rules, owner, actor, (12, 15));
    }
    assert_eq!(
        planning_connect_actors(&sim.planning, &[1, 2, 3]),
        vec![2, 1, 3]
    );
    planning_detach_actor(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &mut sim.planning,
        2,
    );
    assert_eq!(planning_connect_actors(&sim.planning, &[1, 3]), vec![1, 3]);
}

#[test]
fn deleting_loop_node_cancels_too_short_loop_and_normalizes_last_pending() {
    let (mut sim, rules, owner) = fixture();
    for cell in [(12, 15), (16, 15), (20, 15)] {
        append(&mut sim, &rules, owner, 1, cell);
    }
    let record = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        1,
        (12, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, record);
    let delete = encode_plan_node_delete_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (16, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, delete);
    assert_eq!(sim.planning.paths[&1].loop_start, None);
    let delete = encode_plan_node_delete_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (12, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, delete);
    sim.planning.paths.get_mut(&1).unwrap().executing = true;
    let delete = encode_plan_node_delete_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (20, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, delete);
    assert_eq!(sim.planning.paths[&1].pending, -1);
}

#[test]
fn cell_attack_and_area_guard_tails_are_terminal_for_append() {
    use crate::sim::command::{MegaMissionOrder, MegaMissionRecord, MegaMissionTarget};
    for order in [
        MegaMissionOrder::Attack {
            target: MegaMissionTarget::Cell { x: 12, y: 15 },
        },
        MegaMissionOrder::AreaGuard {
            post: MegaMissionTarget::Cell { x: 12, y: 15 },
        },
    ] {
        let (mut sim, rules, owner) = fixture();
        let mut record = CommandRecord::encode(4, 0, 0, &[]).unwrap();
        MegaMissionRecord {
            auxiliary: MegaMissionTarget::Null,
            house_id: 0,
            frame: 0,
            source_id: 1,
            order,
        }
        .write_into(&mut record)
        .unwrap();
        record.payload_mut()[22] = 1;
        apply(&mut sim, &rules, record);
        let record = encode_planning_order_record(
            &sim.substrate.entities,
            &sim.session,
            &sim.houses,
            owner,
            &Command::Move {
                entity_id: 1,
                target_rx: 16,
                target_ry: 15,
            },
            None,
        )
        .unwrap();
        sim.lifecycle_outputs.clear_for_test();
        assert!(!apply_planning_record(
            &sim.substrate.occupancy,
            &mut sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &mut sim.lifecycle_outputs,
            &mut sim.sound_events,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            &mut sim.planning,
            None,
            "Americans".into(),
            &record,
            crate::rules::ruleset::RuleSet::empty_for_test()
        ));
        assert_eq!(sim.planning.paths[&1].nodes.len(), 1);
        // 638CE0 answers 2: PostContinualCommand (0x0063831B).
        assert_eq!(
            sim.lifecycle_outputs.as_slice(),
            [
                crate::sim::world::lifecycle::LifecycleOutput::PlanningAppendRefused {
                    owner,
                    message: super::PlanningAppendMessage::PostContinualCommand,
                }
            ]
        );
    }
}

#[test]
fn planned_force_attack_preserves_admitted_friendly_target_through_native_dispatch() {
    let (mut sim, rules, owner) = fixture();
    assert_eq!(
        sim.substrate.entities.get(1).unwrap().owner(),
        sim.substrate.entities.get(2).unwrap().owner()
    );
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .mission
        .set_current_for_test(
            crate::sim::mission::MissionId::from_known(crate::sim::mission::MissionType::Guard),
            0,
        );
    let record = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        owner,
        &Command::Attack {
            attacker_id: 1,
            target_id: 2,
        },
        None,
    )
    .unwrap();
    apply(&mut sim, &rules, record);
    append(&mut sim, &rules, owner, 1, (16, 15));
    sim.session.set_binary_frame_for_test(4);
    let commit = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
    apply(&mut sim, &rules, commit);
    let session = &mut sim.session;
    session.set_tick_for_test(session.tick() + 1);
    session.set_binary_frame_for_test(session.binary_frame().wrapping_add(1));
    let due = take_frame_commands_for_test(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &mut sim.pending_commands,
        &mut sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        sim.replaying_recorded_commands,
    );
    assert_eq!(due.len(), 1);
    assert!(
        matches!(&due[0].payload, Command::PlanningRecord { record } if record.payload()[22] == 2)
    );
    assert!(
        sim.apply_command("Americans", &due[0].payload, Some(&rules)),
        "native Attack event retains the Ctrl-admitted friendly target"
    );
    assert_eq!(
        sim.substrate
            .entities
            .get(1)
            .unwrap()
            .attack_target
            .target(),
        Some(crate::sim::combat::TargetKind::Entity(2))
    );
    assert_eq!(
        sim.planning.paths[&1].nodes.len(),
        1,
        "executing the planned attack preserves the following leg"
    );
}

#[test]
fn captured_actor_path_commits_for_current_house_and_preserves_original_issuer() {
    let (mut sim, rules, owner) = fixture();
    let new_owner = sim.interner.intern("Russians");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            new_owner, 1, None, false, 0, 10,
        ));
    append(&mut sim, &rules, owner, 2, (12, 15));
    sim.change_owner(1, new_owner);
    // The old issuer's delayed flag1 is admitted after capture. Its actor's
    // current house determines node grouping and commit; event bytes keep issuer.
    append(&mut sim, &rules, owner, 1, (12, 15));
    assert_eq!(
        sim.planning.nodes.len(),
        1,
        "same-coordinate firstmember house still matches the old issuer"
    );
    // Detach the first member before the next leg: while it shares actor 1's
    // tail, 0x00639A50 would put it on that leg too.
    planning_detach_actor(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &mut sim.planning,
        2,
    );
    assert!(
        planning_node_at_cell(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            &sim.session,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            new_owner,
            (12, 15)
        ),
        "removing the first member exposes the captured actor's current group"
    );
    assert!(!planning_node_at_cell(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (12, 15)
    ));
    append(&mut sim, &rules, owner, 1, (16, 15));
    assert!(planning_node_at_cell(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        new_owner,
        (16, 15)
    ));
    assert!(!planning_node_at_cell(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (16, 15)
    ));
    assert_eq!(
        planning_paths(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            new_owner
        )
        .len(),
        1
    );
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .mission
        .set_current_for_test(
            crate::sim::mission::MissionId::from_known(crate::sim::mission::MissionType::Guard),
            0,
        );
    sim.session.set_binary_frame_for_test(4);
    let record = encode_plan_commit_record(&sim.session, &sim.houses, new_owner).unwrap();
    let envelope = decode_native_command_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &record,
        sim.session.tick(),
    )
    .unwrap();
    assert!(sim.apply_command("Russians", &envelope.payload, Some(&rules)));
    publish_planning_commands(
        &sim.session,
        &mut sim.pending_commands,
        &sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        &mut sim.planning,
    );
    let generated = pending_command_snapshot(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &sim.pending_commands,
        &sim.local_commands,
    );
    assert_eq!(generated.len(), 1);
    assert_eq!(generated[0].owner, owner);
    assert!(
        matches!(&generated[0].payload, Command::PlanningRecord { record } if record.house_id() == 0)
    );
    let bytes = save_codec::serialize(&sim.planning).unwrap();
    sim.planning = save_codec::deserialize(&bytes).unwrap();
    validate_planning_references(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &sim.planning,
    )
    .unwrap();
    let session = &mut sim.session;
    session.set_tick_for_test(session.tick() + 1);
    session.set_binary_frame_for_test(session.binary_frame().wrapping_add(1));
    let due = take_frame_commands_for_test(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &mut sim.pending_commands,
        &mut sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        sim.replaying_recorded_commands,
    );
    assert!(sim.apply_command("Americans", &due[0].payload, Some(&rules)));
    assert_eq!(
        sim.substrate.entities.get(1).unwrap().navigation.nav_com(),
        Some(crate::sim::components::NavTargetRef::cell(12, 15))
    );
    assert!(planning_node_at_cell(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        new_owner,
        (16, 15)
    ));
}

#[test]
fn overlapping_connect_delete_removes_each_occurrence_and_restores_graph() {
    let (mut sim, rules, owner) = fixture();
    append(&mut sim, &rules, owner, 1, (12, 15));
    append(&mut sim, &rules, owner, 1, (20, 15));
    append(&mut sim, &rules, owner, 2, (16, 15));
    append(&mut sim, &rules, owner, 2, (20, 15));
    let connect = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        1,
        (16, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, connect);
    assert_eq!(sim.planning.paths[&1].nodes, vec![0, 1, 2, 1]);
    let delete = encode_plan_node_delete_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (20, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, delete);
    assert_eq!(sim.planning.paths[&1].nodes, vec![0, 2]);
    let bytes = save_codec::serialize(&sim.planning).unwrap();
    sim.planning = save_codec::deserialize(&bytes).unwrap();
}

#[test]
fn overlapping_connect_consumption_preserves_occurrences_and_loop_first_record() {
    for looped in [false, true] {
        let (mut sim, rules, owner) = fixture();
        let position = &mut sim.substrate.entities.get_mut(3).unwrap().position;
        position.set_rx_for_test(20);
        position.set_ry_for_test(15);
        position.set_sub_x_for_test(crate::util::lepton::CELL_CENTER_LEPTON);
        position.set_sub_y_for_test(crate::util::lepton::CELL_CENTER_LEPTON);
        append(&mut sim, &rules, owner, 1, (12, 15));
        let attack = encode_planning_order_record(
            &sim.substrate.entities,
            &sim.session,
            &sim.houses,
            owner,
            &Command::Attack {
                attacker_id: 1,
                target_id: 3,
            },
            None,
        )
        .unwrap();
        apply(&mut sim, &rules, attack);
        append(&mut sim, &rules, owner, 2, (16, 15));
        append(&mut sim, &rules, owner, 2, (20, 15));
        let connect = encode_plan_connect_record(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            &sim.session,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            &sim.planning,
            owner,
            1,
            (16, 15),
        )
        .unwrap();
        apply(&mut sim, &rules, connect);
        assert_eq!(sim.planning.paths[&1].nodes, vec![0, 1, 2, 1]);
        assert_eq!(sim.planning.nodes[&1].orders[&1].len(), 2);
        if looped {
            let connect = encode_plan_connect_record(
                &sim.substrate.entities,
                &sim.substrate.voxel_anims,
                &sim.terrain_objects,
                &sim.session,
                &sim.houses,
                sim.map.resolved_terrain.as_ref(),
                &sim.planning,
                owner,
                1,
                (12, 15),
            )
            .unwrap();
            apply(&mut sim, &rules, connect);
        }
        // Keep fixture actors on Move, so commit does not start consumption.
        let commit = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
        apply(&mut sim, &rules, commit);
        for (step, mission) in [2, 1, 2, if looped { 1 } else { 2 }]
            .into_iter()
            .enumerate()
        {
            assert!(planning_start_actor(
                &sim.substrate.occupancy,
                &mut sim.substrate.entities,
                &sim.interner,
                &sim.session,
                &sim.houses,
                sim.map.resolved_terrain.as_ref(),
                &mut sim.planning,
                1,
                crate::rules::ruleset::RuleSet::empty_for_test()
            ));
            assert_eq!(
                sim.planning.paths[&1].current.as_ref().unwrap().payload()[5],
                mission,
                "looped={looped}, consume step={step}"
            );
            if step == 1 {
                assert_eq!(
                    sim.planning.nodes[&1].orders[&1].len(),
                    if looped { 2 } else { 1 }
                );
            }
            let bytes = save_codec::serialize(&sim.planning).unwrap();
            sim.planning = save_codec::deserialize(&bytes).unwrap();
            planning_acknowledge(&mut sim.planning, 1);
        }
        if looped {
            assert_eq!(sim.planning.paths[&1].nodes, vec![0, 1, 2, 1]);
            assert_eq!(sim.planning.nodes[&1].orders[&1].len(), 2);
        } else {
            assert!(!planning_has_remaining_nodes(&sim.planning, 1));
            assert!(!sim.planning.nodes[&1].orders.contains_key(&1));
        }
    }
}

#[test]
fn connect_suffix_copies_the_selected_source_actor_order_at_shared_node() {
    let (mut sim, rules, owner) = fixture();
    let position = &mut sim.substrate.entities.get_mut(1).unwrap().position;
    position.set_rx_for_test(20);
    position.set_ry_for_test(15);
    position.set_sub_x_for_test(crate::util::lepton::CELL_CENTER_LEPTON);
    position.set_sub_y_for_test(crate::util::lepton::CELL_CENTER_LEPTON);
    append(&mut sim, &rules, owner, 2, (16, 15));
    let attack = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        owner,
        &Command::Attack {
            attacker_id: 3,
            target_id: 1,
        },
        None,
    )
    .unwrap();
    apply(&mut sim, &rules, attack);
    append(&mut sim, &rules, owner, 2, (20, 15));
    assert_eq!(
        sim.planning.paths[&2].nodes[1],
        sim.planning.paths[&3].nodes[0]
    );
    let connect = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        1,
        (16, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, connect);
    let node = sim.planning.paths[&1].nodes[1];
    let record = sim.planning.nodes[&node].order(1).unwrap().clone();
    assert_eq!(
        record.payload()[5],
        2,
        "source actor Move survives a different first member Attack"
    );
}

#[test]
fn draw_graph_merges_equal_predecessor_coords_and_tracks_commit_boundary() {
    let (mut sim, rules, owner) = fixture();
    for actor in [2, 1] {
        append(&mut sim, &rules, owner, actor, (12, 15));
        append(&mut sim, &rules, owner, actor, (16, 15));
    }
    let graph = planning_draw_graph(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        &sim.planning,
        owner,
        None,
        None,
    );
    assert_eq!(
        graph.nodes.iter().map(|node| node.id).collect::<Vec<_>>(),
        vec![0, 1]
    );
    assert_eq!(graph.nodes[0].members, vec![2, 1]);
    assert!(graph.nodes[0].incoming.is_empty());
    assert_eq!(graph.nodes[1].incoming.len(), 1);
    assert!(graph.nodes[1].incoming[0].bright);
    assert_eq!(graph.actors.len(), 2);
    assert!(
        graph
            .actors
            .iter()
            .all(|actor| actor.connection.as_ref().unwrap().bright)
    );
    assert!(graph.nodes.iter().all(|node| node.badge.is_none()));
    let commit = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
    apply(&mut sim, &rules, commit);
    append(&mut sim, &rules, owner, 1, (20, 15));
    let graph = planning_draw_graph(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        &sim.planning,
        owner,
        None,
        None,
    );
    assert!(!graph.nodes[0].marker_bright);
    assert!(!graph.nodes[1].incoming[0].bright);
    assert!(graph.nodes[2].incoming[0].bright);
    assert!(
        graph
            .actors
            .iter()
            .all(|actor| !actor.connection.as_ref().unwrap().bright)
    );
}

#[test]
fn closed_move_patrol_dispatches_attack_move_through_the_production_receiver() {
    use crate::sim::mission::{MissionId, MissionType};
    let (mut sim, _, owner) = fixture();
    let rules = RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
        "[VehicleTypes]\n0=TEST\n[TEST]\nStrength=100\nSpeed=4\nPrimary=GUN\n[WeaponTypes]\n0=GUN\n[GUN]\nDamage=10\nRange=5\n",
    )).unwrap();
    append(&mut sim, &rules, owner, 1, (12, 15));
    append(&mut sim, &rules, owner, 1, (20, 15));
    append(&mut sim, &rules, owner, 2, (16, 15));
    append(&mut sim, &rules, owner, 2, (20, 15));
    let connect = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        1,
        (16, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, connect);
    assert_eq!(sim.planning.paths[&1].nodes, vec![0, 1, 2, 1]);
    let connect = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        1,
        (12, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, connect);
    assert_eq!(sim.planning.nodes[&1].orders[&1].len(), 2);
    for node in sim.planning.nodes.values() {
        assert!(
            node.orders
                .values()
                .flatten()
                .all(|order| order.record.payload()[5] == 29)
        );
    }
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .mission
        .set_current_for_test(MissionId::from_known(MissionType::Guard), 0);
    let commit = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
    apply(&mut sim, &rules, commit);
    let dispatch = sim.planning.paths[&1].current.clone().unwrap();
    assert_eq!(dispatch.payload()[5], 29);
    assert_eq!(dispatch.payload()[22], 2);
    apply(&mut sim, &rules, dispatch);
    let mega = mega_mission(&sim.substrate.entities, 1);
    assert!(mega.is_attack_move());
    assert_eq!(
        mega.destination(),
        Some(crate::sim::combat::TargetKind::Cell(12, 15))
    );
    assert_eq!(sim.planning.paths[&1].loop_start, Some(0));
}

#[test]
fn attack_move_loop_keeps_task_badges_on_entry_and_closing_legs() {
    use crate::sim::combat::TargetKind;
    let (mut sim, rules, owner) = fixture();
    for (x, y) in [(12, 15), (16, 15), (16, 19)] {
        let record = encode_planning_order_record(
            &sim.substrate.entities,
            &sim.session,
            &sim.houses,
            owner,
            &Command::AttackMove {
                entity_id: 1,
                target: None,
                destination: Some(TargetKind::Cell(x, y)),
            },
            None,
        )
        .unwrap();
        apply(&mut sim, &rules, record);
    }
    let connect = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        1,
        (12, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, connect);
    for committed in [false, true] {
        if committed {
            let commit = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
            apply(&mut sim, &rules, commit);
        }
        let graph = planning_draw_graph(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &sim.house_alliances,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy,
            &sim.planning,
            owner,
            None,
            None,
        );
        assert_eq!(graph.nodes.len(), 3);
        assert!(
            graph
                .nodes
                .iter()
                .all(|node| { node.badge == Some(super::PlanningBadgeKind::AttackMove) })
        );
        let closing = graph.nodes[0].loop_segment.as_ref().unwrap();
        assert_eq!(closing.source, graph.nodes[2].coord);
        assert_eq!(closing.target, graph.nodes[0].coord);
        assert_eq!(closing.bright, !committed);
        assert_eq!(
            graph
                .nodes
                .iter()
                .map(|node| node.incoming.len())
                .sum::<usize>(),
            2
        );
        assert_eq!(
            graph.actors[0].badge,
            Some(super::PlanningBadgeKind::AttackMove)
        );
        assert_eq!(
            graph.actors[0].connection.as_ref().unwrap().target,
            graph.nodes[0].coord
        );
    }
}

#[test]
fn draw_graph_current_destination_uses_attack_target_and_mega_resume_latch() {
    use crate::sim::{
        combat::TargetKind,
        components::NavTargetRef,
        mission::{MissionId, MissionType, mega_mission::MegaMission},
    };
    let (mut sim, rules, owner) = fixture();
    append(&mut sim, &rules, owner, 1, (20, 15));
    {
        let entity = sim.substrate.entities.get_mut(1).unwrap();
        entity
            .navigation
            .set_nav_com_for_test(Some(NavTargetRef::cell(16, 15)));
        entity
            .navigation
            .set_nav_com_aux_for_test(Some(NavTargetRef::cell(12, 15)));
    }
    let graph = planning_draw_graph(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        &sim.planning,
        owner,
        None,
        None,
    );
    let actor = &graph.actors[0];
    assert_eq!(
        actor.current_leg.as_ref().unwrap().target,
        crate::sim::components::DriveCoord::cell(12, 15, 0)
    );
    assert_eq!(
        actor.connection.as_ref().unwrap().source,
        actor.current_leg.as_ref().unwrap().target
    );
    {
        let entity = sim.substrate.entities.get_mut(1).unwrap();
        entity
            .mission
            .set_current_for_test(MissionId::from_known(MissionType::Attack), 0);
        entity
            .attack_target
            .set_for_test(Some(TargetKind::Entity(2)));
        entity.seldom.mega_mission =
            MegaMission::for_test(true, Some(TargetKind::Cell(16, 15)), None, true);
    }
    let graph = planning_draw_graph(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        &sim.planning,
        owner,
        None,
        None,
    );
    let actor = &graph.actors[0];
    assert_eq!(
        actor.current_leg.as_ref().unwrap().target,
        crate::sim::movement::ground_pose::object_get_coords(
            sim.substrate.entities.get(2).unwrap(),
            None
        )
    );
    assert!(actor.connection.is_none());
    assert_eq!(
        actor.mega_leg.as_ref().unwrap().source,
        actor.current_leg.as_ref().unwrap().target
    );
    assert_eq!(
        actor.mega_leg.as_ref().unwrap().target,
        crate::sim::components::DriveCoord::cell(16, 15, 0)
    );
    assert_eq!(actor.mega_badge, Some(super::PlanningBadgeKind::AttackMove));
    // A MegaTarget off the map is read without leaving the lookup's stamp in
    // the simulation.
    install_resolved_terrain_for_new_map(
        &mut sim.terrain_objects,
        &mut sim.houses,
        &mut sim.movement_pass_cache,
        &mut sim.map.resolved_terrain,
        &mut sim.map.shared_cell_dummy,
        &mut sim.map.real_cell_bridge_flags_0x1180,
        &mut sim.map.dynamic_terrain_cells,
        &mut sim.map.ice_cracks,
        crate::map::resolved_terrain::ResolvedTerrainGrid::from_cells(
            40,
            40,
            (0..40)
                .flat_map(|y| {
                    (0..40).map(move |x| crate::map::resolved_terrain::test_flat_cell(x, y))
                })
                .collect(),
        ),
    );
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .seldom
        .mega_mission = MegaMission::for_test(true, Some(TargetKind::Cell(5, 600)), None, true);
    let dummy = effective_shared_cell_dummy(
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
    )
    .snapshot();
    let graph = planning_draw_graph(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        &sim.planning,
        owner,
        None,
        None,
    );
    assert!(graph.actors[0].mega_leg.is_some());
    assert_eq!(
        effective_shared_cell_dummy(
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy
        )
        .snapshot(),
        dummy
    );
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .mission
        .set_current_for_test(MissionId::from_known(MissionType::Guard), 0);
    let graph = planning_draw_graph(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        &sim.planning,
        owner,
        None,
        None,
    );
    assert!(graph.actors[0].current_leg.is_none());
    assert!(graph.actors[0].connection.is_some());
}

#[test]
fn delete_handoff_uses_first_member_successor_and_invalidates_retained_node() {
    use crate::sim::world::lifecycle::LifecycleOutput;
    let (mut sim, rules, owner) = fixture();
    append(&mut sim, &rules, owner, 2, (12, 15));
    append(&mut sim, &rules, owner, 2, (16, 15));
    // Actor 1's own leg first, so its later join of node 0 shares no tail.
    append(&mut sim, &rules, owner, 1, (20, 15));
    append(&mut sim, &rules, owner, 1, (12, 15));
    sim.lifecycle_outputs.clear_for_test();
    let delete = encode_plan_node_delete_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (12, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, delete);
    assert_eq!(
        sim.lifecycle_outputs.as_slice(),
        vec![LifecycleOutput::PlanningNodeDeleted {
            owner,
            node_id: 0,
            next_node: Some(1),
        }]
    );
    let graph = planning_draw_graph(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        &sim.planning,
        owner,
        None,
        Some(0),
    );
    assert_eq!(graph.highlighted_node, None);
    assert_eq!(graph.hovered_coord, None);
    assert_eq!(
        planning_draw_graph(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &sim.house_alliances,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy,
            &sim.planning,
            owner,
            None,
            Some(1)
        )
        .highlighted_node,
        Some(1)
    );
    sim.lifecycle_outputs.clear_for_test();
    let delete = encode_plan_node_delete_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (16, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, delete);
    assert_eq!(
        sim.lifecycle_outputs.as_slice(),
        vec![LifecycleOutput::PlanningNodeDeleted {
            owner,
            node_id: 1,
            next_node: None,
        }]
    );
}

#[test]
fn retained_highlight_keeps_hidden_node_coordinates_and_full_membership() {
    let (mut sim, rules, owner) = fixture();
    let enemy = sim.interner.intern("Russians");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            enemy, 1, None, false, 0, 10,
        ));
    sim.change_owner(2, enemy);
    let record = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        enemy,
        &Command::Move {
            entity_id: 2,
            target_rx: 12,
            target_ry: 15,
        },
        None,
    )
    .unwrap();
    let envelope = decode_native_command_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &record,
        sim.session.tick(),
    )
    .unwrap();
    assert!(sim.apply_command("Russians", &envelope.payload, Some(&rules)));
    // Connect receiver639800 resolves actors without an owner gate. The node
    // remains hidden by its FIRST member while containing a visible actor.
    let connect = encode_plan_connect_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        enemy,
        1,
        (12, 15),
    )
    .unwrap();
    let envelope = decode_native_command_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &connect,
        sim.session.tick(),
    )
    .unwrap();
    assert!(sim.apply_command("Russians", &envelope.payload, Some(&rules)));
    let coord = planning_node_coords(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        0,
    )
    .unwrap();
    let graph = planning_draw_graph(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        &sim.planning,
        owner,
        None,
        Some(0),
    );
    assert!(graph.nodes.is_empty());
    assert_eq!(graph.actors.len(), 1);
    assert_eq!(graph.actors[0].actor_id, 1);
    assert_eq!(graph.highlighted_node, Some(0));
    assert_eq!(graph.highlighted_coord, Some(coord));
    assert_eq!(graph.highlighted_members, vec![2, 1]);
    assert_eq!(graph.hovered_coord, None);
}

fn spawned_planners() -> (Simulation, RuleSet, InternedId, Vec<u64>) {
    let (mut sim, rules, registry, owner) = planning_spawn_fixture();
    let mut ids = Vec::new();
    for y in 13..21 {
        for x in 13..21 {
            ids.push(
                sim.spawn_object_with_overlay_registry(
                    "PLANNER",
                    "Americans",
                    x,
                    y,
                    0,
                    &rules,
                    &registry,
                )
                .unwrap(),
            );
        }
    }
    assert!(
        ids.iter()
            .all(|id| sim.planning.token_positions.contains_key(id))
    );
    (sim, rules, owner, ids)
}

/// Independent full-roster oracle for these allied, cell-only paths.
fn ordered_draw_ids(sim: &Simulation, owner: InternedId) -> (Vec<u64>, u64) {
    let entities = &sim.substrate.entities;
    let expected: Vec<_> = entities
        .iter_sorted()
        .filter_map(|(actor, entity)| {
            let path = sim.planning.paths.get(&actor)?;
            let first = *path.nodes.first()?;
            sim.planning.nodes.get(&first)?.order(actor)?;
            (entity.owner() == owner).then_some(actor)
        })
        .collect();
    let before = entities.lookups().0;
    let draw = sim.planning_draw_graph(owner, None, None);
    let lookups = entities.lookups().0 - before;
    let actual: Vec<_> = draw.actors.iter().map(|actor| actor.actor_id).collect();
    assert_eq!(actual, expected);
    let paths: Vec<_> = sim
        .planning_paths(owner)
        .iter()
        .map(|path| path.actor_id)
        .collect();
    assert_eq!(paths, expected);
    (actual, lookups)
}

#[test]
fn idle_spawn_tokens_and_empty_paths_do_not_expand_draw_candidates() {
    use crate::sim::mission::{MissionDispatchTimer, MissionId, MissionType};
    let (mut sim, rules, owner, ids) = spawned_planners();
    let waiting = MissionId::from_known(MissionType::Deliberate);
    sim.substrate
        .entities
        .get_mut(ids[31])
        .unwrap()
        .seldom
        .selection
        .set_selected_for_test(true);
    sim.substrate
        .entities
        .get_mut(ids[60])
        .unwrap()
        .mission
        .set_current_for_test(waiting, 0);
    sim.substrate
        .entities
        .get_mut(ids[3])
        .unwrap()
        .mission
        .apply_test_fixture(crate::sim::mission::state::MissionTestFixture {
            current: MissionId::from_known(MissionType::Guard),
            queued: waiting,
            suspended: MissionId::NONE,
            movement_bypass_latch: 0,
            handler_state: 0,
            mission_start_frame: 0,
            ai_counter: 0,
            dispatch_timer: MissionDispatchTimer::at_frame(0),
        });
    // This engine renders links to a remaining node. A selected or
    // Deliberate actor by itself has no such link.
    assert_eq!(ordered_draw_ids(&sim, owner), (Vec::new(), 0));
    let before = sim.substrate.entities.lookups().0;
    for &id in &ids {
        assert!(!sim.planning_enter_idle(id, &rules, true));
    }
    assert_eq!(sim.substrate.entities.lookups().0, before);
    for actor in [ids[45], ids[31], ids[9]] {
        append(&mut sim, &rules, owner, actor, (22, 16));
    }
    let (first, lean) = ordered_draw_ids(&sim, owner);
    assert_eq!(first, [ids[9], ids[31], ids[45]]);
    let graph = sim.planning_draw_graph(owner, None, None);
    assert_eq!(graph.nodes[0].members, [ids[45], ids[31], ids[9]]);
    for &actor in &ids {
        if !sim.planning.paths.contains_key(&actor) {
            super::start_empty_planning_path_for_test(&mut sim.planning, actor);
        }
    }
    let hash = sim.state_hash();
    let (again, with_empty) = ordered_draw_ids(&sim, owner);
    assert_eq!(again, first);
    assert_eq!(
        with_empty, lean,
        "empty paths must not look up their actors"
    );
    assert_eq!(sim.state_hash(), hash);
    eprintln!(
        "P02.2 planning tokens={} draw_ids={first:?} roster_lookups={lean} \
         empty_path_reads_saved={} idle_entity_reads_saved={}",
        ids.len(),
        ids.len() - first.len(),
        ids.len(),
    );
}

fn pruning_visits(planning: &super::PlanningState) -> (Vec<u64>, usize) {
    let expected: Vec<_> = planning
        .token_slots
        .iter()
        .flatten()
        .copied()
        .filter(|actor| {
            planning
                .paths
                .get(actor)
                .is_some_and(|path| !path.nodes.is_empty())
        })
        .collect();
    let slots: Vec<_> = planning.prune_slots().collect();
    let actual: Vec<_> = slots
        .iter()
        .filter_map(|&slot| {
            let actor = planning.token_slots[slot]?;
            let path = planning.paths.get(&actor)?;
            (!path.nodes.is_empty()).then_some(actor)
        })
        .collect();
    assert_eq!(actual, expected);
    (actual, slots.len())
}

#[test]
fn sparse_and_dense_pruning_follow_registration_across_gaps_and_lost_targets() {
    let (mut sim, rules, owner, ids) = spawned_planners();
    // Late re-registration puts this actor behind higher stable ids.
    super::destroy_planning_token(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &mut sim.planning,
        ids[9],
    );
    super::initialize_planning_token(&mut sim.planning, ids[9]);
    for actor in [ids[45], ids[31], ids[9]] {
        append(&mut sim, &rules, owner, actor, (22, 16));
    }
    let attack = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        owner,
        &Command::Attack {
            attacker_id: ids[25],
            target_id: ids[26],
        },
        None,
    )
    .unwrap();
    apply(&mut sim, &rules, attack);
    let mut sparse = sim.planning.clone();
    let mut dense = sparse.clone();
    for &id in &ids {
        if !dense.paths.contains_key(&id) {
            super::start_empty_planning_path_for_test(&mut dense, id);
        }
    }
    let (actual, examined) = pruning_visits(&sparse);
    assert_eq!(actual, [ids[25], ids[31], ids[45], ids[9]]);
    let (linear, all_slots) = pruning_visits(&dense);
    assert_eq!(linear, actual);
    assert_eq!((examined, all_slots), (4, sparse.token_slots.len()));
    let mut surviving = sim.substrate.entities.clone();
    assert!(surviving.remove(ids[26]).is_some());
    for state in [&mut sparse, &mut dense] {
        super::prune_invalid_planning_nodes(
            &surviving,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            state,
        );
        assert!(state.paths[&ids[25]].nodes.is_empty());
        assert_eq!(pruning_visits(state).0, [ids[31], ids[45], ids[9]]);
    }
    assert_eq!(
        save_codec::serialize(&sparse.nodes).unwrap(),
        save_codec::serialize(&dense.nodes).unwrap()
    );
    assert_eq!(sparse.house_charges, dense.house_charges);
    eprintln!("P02.2 prune scanned_slots={examined} old_slots={all_slots} visits={actual:?}");
}

fn commit_without_publication(sim: &mut Simulation, rules: &RuleSet, owner: InternedId) {
    let record = encode_plan_commit_record(&sim.session, &sim.houses, owner).unwrap();
    assert!(apply_planning_record(
        &sim.substrate.occupancy,
        &mut sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &mut sim.lifecycle_outputs,
        &mut sim.sound_events,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &mut sim.planning,
        None,
        "Americans".into(),
        &record,
        rules,
    ));
}

#[test]
fn planning_delete_undo_and_commit_keep_distinct_member_and_dispatch_order() {
    use crate::sim::mission::{MissionId, MissionType};
    use crate::sim::snapshot::GameSnapshot;
    let (mut sim, rules, owner) = fixture();
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    for actor in [3, 1, 2] {
        append(&mut sim, &rules, owner, actor, (12, 15));
        sim.substrate
            .entities
            .get_mut(actor)
            .unwrap()
            .mission
            .set_current_for_test(MissionId::from_known(MissionType::Guard), 0);
    }
    assert_eq!(ordered_draw_ids(&sim, owner).0, [1, 2, 3]);
    assert_eq!(
        sim.planning_draw_graph(owner, None, None).nodes[0].members,
        [3, 1, 2]
    );
    let before = sim.state_hash();
    let saved = GameSnapshot::save(&sim, 0, 0, "planning undo", 0);
    let delete = encode_plan_node_delete_record(
        &sim.substrate.entities,
        &sim.substrate.voxel_anims,
        &sim.terrain_objects,
        &sim.session,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.planning,
        owner,
        (12, 15),
    )
    .unwrap();
    apply(&mut sim, &rules, delete);
    assert!(sim.planning.nodes.is_empty());
    assert_eq!(ordered_draw_ids(&sim, owner), (Vec::new(), 0));
    // A removed loop may still carry an edit bit. Commit clears the bit
    // without starting an order on the now empty path.
    sim.planning.paths.get_mut(&3).unwrap().loop_changed = true;
    commit_without_publication(&mut sim, &rules, owner);
    assert!(!sim.planning.paths[&3].loop_changed);
    assert!(sim.planning.pending_publication.is_empty());

    // Undo through a current-format internal checkpoint. Nothing from a
    // previous engine version participates in this test.
    let mut restored = GameSnapshot::load(&saved).unwrap().sim;
    assert_eq!(restored.state_hash(), before);
    assert_eq!(restored.planning.token_order_for_test(), [3, 1, 2]);
    assert_eq!(ordered_draw_ids(&restored, owner).0, [1, 2, 3]);
    assert_eq!(
        restored.planning_draw_graph(owner, None, None).nodes[0].members,
        [3, 1, 2]
    );
    commit_without_publication(&mut restored, &rules, owner);
    let issued: Vec<_> = restored
        .planning
        .pending_publication
        .iter()
        .map(|record| {
            let (order, flag) = super::MegaMissionRecord::decode_planned(record).unwrap();
            (order.source_id, flag)
        })
        .collect();
    assert_eq!(issued, [(1, 2), (2, 2), (3, 2)]);
    let committed = restored.state_hash();
    let before = restored.substrate.entities.lookups().0;
    commit_without_publication(&mut restored, &rules, owner);
    assert_eq!(restored.substrate.entities.lookups().0, before);
    assert_eq!(restored.state_hash(), committed);
    assert_eq!(restored.planning.pending_publication.len(), 3);
}
