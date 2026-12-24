//! Production queue tests — verifies build queue ordering, credit deduction, prerequisite
//! checks, multi-factory speed bonus, and queue pause/resume behavior.

use super::{
    BuildQueueState, ProductionCategory,
    dispatch_production_changes_for_tests, enqueue_by_type, queue_view_for_owner,
    suspend_production,
};
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::intern::InternedId;
use crate::sim::timer::CdTimer;
use crate::sim::world::{SimSoundEvent, Simulation};

// Re-use test helpers from the main production_tests module.
// P5d: build state is now constructed by ARMING the registry (`arm_build_via`), not by
// inserting `BuildQueueItem`s into the retired `queues_by_owner`.
use super::tests::{arm_build_via, spawn_structure};
use crate::sim::world::cost_of;
use crate::sim::world::intern_rule_type_ids;
use crate::sim::world::rng_state;

fn factory_constructor_rules() -> RuleSet {
    RuleSet::from_ini(&IniFile::from_str(
        "[Countries]\n0=Americans\n1=Russians\n[InfantryTypes]\n0=E1\n1=E2\n\
         [VehicleTypes]\n0=MTNK\n\
         [AircraftTypes]\n\
         [BuildingTypes]\n0=GAPILE\n1=GAWEAP\n\
         [E1]\nCost=200\nStrength=100\nSpeed=4\nTechLevel=1\nOwner=Americans\n\
         [E2]\nCost=300\nStrength=125\nSpeed=4\nTechLevel=1\nOwner=Americans\n\
         [MTNK]\nCost=700\nStrength=300\nSpeed=6\nTechLevel=1\nOwner=Americans\n\
         [GAPILE]\nOwner=Americans\nFactory=InfantryType\n\
         [GAWEAP]\nOwner=Americans\nFactory=UnitType\n",
    ))
    .expect("factory constructor rules")
}

/// Instruction-backed redirection inputs, through the production retail reader
/// and the existing flat-map/StartProduction fixtures. Native4444B3..444562
/// selects from House+68 and temporarily moves Building+524; this fixture does
/// not implement either decision. The saved original instructions are in
/// refactor-goal/unit-factory-fresh-critic-native-instructions-20261002.json,
/// exit_object_archive_and_busy_redirect. Whole multi-factory native execution
/// is separate from these control/order and restoration regressions.
fn busy_factory_exit_world() -> Option<(Simulation, RuleSet, InternedId)> {
    let rules = crate::rules::retail_ini_fixture::retail_unlayered_rules_with_art()?;
    let mut sim = Simulation::with_seed(0x4444_B300);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let owner = sim.intern("Americans");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 50_000, 10,
        ));
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    for (id, cell) in [(1, (6, 6)), (2, (10, 20)), (3, (20, 10))] {
        spawn_structure(&mut sim, &rules, id, "Americans", "GAWEAP", cell.0, cell.1);
    }
    sim.houses
        .get_mut(&owner)
        .unwrap()
        .base_projection_mut()
        .replace_buildings_for_test(vec![1, 3, 2]);
    sim.production.set_primary_factory_for_test(1);
    busy_factory_exit_mission(&mut sim, 1, crate::sim::mission::MissionType::Unload);
    for (id, archive) in [(1, (8, 8)), (2, (12, 24)), (3, (24, 14))] {
        sim.substrate
            .entities
            .get_mut(id)
            .unwrap()
            .set_archive_target(Some(crate::sim::combat::TargetKind::Cell(
                archive.0, archive.1,
            )));
    }
    Some((sim, rules, owner))
}

fn busy_factory_exit_mission(
    sim: &mut Simulation,
    building: u64,
    mission: crate::sim::mission::MissionType,
) {
    sim.substrate
        .entities
        .get_mut(building)
        .unwrap()
        .mission
        .apply_test_fixture(crate::sim::mission::state::MissionTestFixture {
            current: crate::sim::mission::MissionId::from_known(mission),
            suspended: crate::sim::mission::MissionId::NONE,
            queued: crate::sim::mission::MissionId::NONE,
            movement_bypass_latch: 0,
            handler_state: 0,
            mission_start_frame: 0,
            ai_counter: 0,
            dispatch_timer: crate::sim::mission::MissionDispatchTimer::at_frame(0),
        });
}

fn busy_factory_exit_product(
    sim: &mut Simulation,
    rules: &RuleSet,
    owner: InternedId,
    attached: bool,
) -> u64 {
    if !attached {
        arm_build_via(
            sim,
            rules,
            "Americans",
            "MTNK",
            ProductionCategory::Vehicle,
            70,
        );
        assert!(
            sim.production
                .factories_mut()
                .test_arm_ready(owner, ProductionCategory::Vehicle)
        );
        return super::factory_lifecycle::active_entity_id(
            &sim.substrate.entities,
            &sim.production,
            owner,
            ProductionCategory::Vehicle,
        )
        .unwrap();
    }
    let type_id = sim.intern("MTNK");
    let cost = cost_of(
        &sim.interner,
        &sim.houses,
        owner,
        rules.object("MTNK").unwrap(),
        rules,
    );
    sim.production
        .factories_mut_for_test()
        .create_building_factory_for_test(1, owner, ProductionCategory::Vehicle, type_id, 70, cost);
    let product = super::factory_lifecycle::start_active_production(
        sim,
        rules,
        super::factory::FactoryHolder::Building(1),
        type_id,
        &mut crate::sim::world::FrameEffects::default(),
        false,
    )
    .unwrap();
    let factory = sim.production.factories_mut().test_first_mut().unwrap();
    factory.set_progress_for_test(super::PRODUCTION_STEPS);
    factory.set_balance_for_test(0);
    factory.set_suspended_for_test(true);
    product
}

/// Invoke the same ExitObject owner used by the House and Building callers.
/// The return boundary deliberately precedes their successful factory release.
fn busy_factory_exit_attempt(
    sim: &mut Simulation,
    rules: &RuleSet,
    _owner: InternedId,
    product: u64,
) -> Option<u64> {
    (super::production_queue::exit_produced_object(
        sim,
        rules,
        1,
        product,
        (0, 0),
        None,
        &mut crate::sim::world::FrameEffects::default(),
    ) == crate::sim::ai_base_building::BuildingExit::Placed)
        .then_some(product)
}

fn assert_busy_factory_exit_receiver(
    sim: &Simulation,
    rules: &RuleSet,
    product: u64,
    receiver: u64,
) {
    let producer = sim.substrate.entities.get(receiver).unwrap();
    let expected = crate::sim::movement::building_exit_coordinate(
        crate::sim::movement::ground_pose::position_world_coord(&producer.position),
        rules.object(sim.resolve(producer.type_ref())).unwrap(),
        || {
            crate::sim::movement::ground_pose::object_get_coords(
                producer,
                sim.map.resolved_terrain.as_ref(),
            )
        },
    );
    let placed = sim.substrate.entities.get(product).unwrap();
    assert_eq!(
        crate::sim::movement::ground_pose::position_world_coord(&placed.position),
        expected,
        "the existing coordinate owner uses the chosen receiver's supplied pose"
    );
    assert_eq!(placed.archive_target(), producer.archive_target());
    assert!(!placed.lifecycle.in_limbo());
    assert_eq!(
        producer.mission.queued().known(),
        Some(crate::sim::mission::MissionType::Unload)
    );
}

/// Ares 3.0 BuildingClass_KickOutUnit_FindAlternateKickout (100415E0, hook
/// 0x4444E2): a guarding NAWEAP, another type with GAWEAP's `Factory=` and
/// `Naval=` that MTNK can be built at, takes the busy factory's product.
#[test]
fn ares_busy_factory_exit_takes_another_type_that_can_build_the_product() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let Some((mut sim, rules, owner)) = busy_factory_exit_world() else {
        return;
    };
    spawn_structure(&mut sim, &rules, 4, "Americans", "NAWEAP", 20, 20);
    busy_factory_exit_mission(&mut sim, 4, crate::sim::mission::MissionType::Guard);
    sim.houses
        .get_mut(&owner)
        .unwrap()
        .base_projection_mut()
        .replace_buildings_for_test(vec![1, 4, 3, 2]);
    let product = busy_factory_exit_product(&mut sim, &rules, owner, false);
    assert!(dispatch_production_changes_for_tests(&mut sim, &rules));
    assert_busy_factory_exit_receiver(&sim, &rules, product, 4);
}

#[test]
fn busy_factory_exit_restores_building_attachment_after_success() {
    let Some((mut sim, rules, owner)) = busy_factory_exit_world() else {
        return;
    };
    let product = busy_factory_exit_product(&mut sim, &rules, owner, true);
    let registry = sim.production.factories().clone();
    let credits = sim.houses[&owner].economy().credits();
    let next_id = sim.next_stable_object_id();
    assert_eq!(
        busy_factory_exit_attempt(&mut sim, &rules, owner, product),
        Some(product)
    );
    assert_busy_factory_exit_receiver(&sim, &rules, product, 3);
    assert_eq!(*sim.production.factories(), registry);
    assert!(sim.production.factories().building_factory(3).is_none());
    assert_eq!(sim.houses[&owner].economy().credits(), credits);
    assert_eq!(sim.next_stable_object_id(), next_id);
    assert!(sim.production.is_primary_factory(1));
    assert!(!sim.object_placement_scope_active());
}

#[test]
fn busy_factory_exit_failed_chosen_receiver_returns_once_and_restores_attachment() {
    for attached in [false, true] {
        let Some((mut sim, rules, owner)) = busy_factory_exit_world() else {
            return;
        };
        let product = busy_factory_exit_product(&mut sim, &rules, owner, attached);
        // Explicit existing Reveal early-refusal control. This tests the
        // caller's failure/restoration ordering, not a native production cause
        // for refusal or an invented ScenarioActive flag. Both later receivers
        // would see the same refusal; their distinct archives witness whether
        // the caller incorrectly attempts another eligible candidate.
        sim.substrate
            .entities
            .get_mut(product)
            .unwrap()
            .lifecycle
            .set_cell_marked_for_test(true);
        let registry = sim.production.factories().clone();
        let credits = sim.houses[&owner].economy().credits();
        let next_id = sim.next_stable_object_id();
        let rng = (
            sim.main_rng.logical_state(),
            sim.scenario_rng.logical_state(),
            sim.mapgen_rng.logical_state(),
        );
        assert_eq!(
            busy_factory_exit_attempt(&mut sim, &rules, owner, product),
            None
        );
        let held = sim.substrate.entities.get(product).unwrap();
        assert!(held.lifecycle.in_limbo());
        assert_eq!(
            held.archive_target(),
            sim.substrate.entities.get(3).unwrap().archive_target(),
            "the first eligible receiver copies its archive before failing; no later receiver runs"
        );
        assert_eq!(*sim.production.factories(), registry);
        assert!(sim.production.factories().building_factory(3).is_none());
        assert_eq!(sim.houses[&owner].economy().credits(), credits);
        assert_eq!(sim.next_stable_object_id(), next_id);
        assert_eq!(
            (
                sim.main_rng.logical_state(),
                sim.scenario_rng.logical_state(),
                sim.mapgen_rng.logical_state()
            ),
            rng
        );
        assert!(!sim.object_placement_scope_active());
    }
}

fn ready_infantry_prefix_world(
    rules: &RuleSet,
) -> (Simulation, InternedId, crate::sim::command::CommandEnvelope) {
    let mut sim = Simulation::with_seed(0xFAC7_0003);
    sim.hash_state_every(std::num::NonZeroU64::MIN);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    spawn_structure(&mut sim, &rules, 1, "Americans", "GAPILE", 14, 14);
    let owner = sim.interner.get("Americans").unwrap();
    sim.session.set_current_house_for_test(Some(owner));
    assert!(
        enqueue_by_type(
            &mut sim,
            &rules,
            "Americans",
            "E1",
            &mut crate::sim::world::FrameEffects::default(),
            false,
        )
        .is_ok()
    );
    assert!(
        enqueue_by_type(
            &mut sim,
            &rules,
            "Americans",
            "E1",
            &mut crate::sim::world::FrameEffects::default(),
            false,
        )
        .is_ok()
    );
    assert!(
        sim.production
            .factories_mut()
            .test_arm_ready(owner, ProductionCategory::Infantry)
    );
    // This unrelated future event belongs to the scheduler throughout both
    // frames; admitting the prefix must not drain or retime it.
    let future = crate::sim::command::CommandEnvelope::new(
        owner,
        9,
        crate::sim::command::Command::Stop { entity_id: 999 },
    );
    sim.queue_command(future.clone());
    (sim, owner, future)
}

#[test]
fn full_local_outlist_drops_strip_place_and_replay_keeps_it_dropped() {
    use crate::sim::command::{Command, CommandEnvelope};
    use crate::sim::world::{FrameEffects, TickLane};

    let rules = factory_constructor_rules();
    let (mut live, owner, future) = ready_infantry_prefix_world(&rules);
    let held = live
        .production
        .factories()
        .view(owner, ProductionCategory::Infantry)
        .unwrap()
        .object
        .unwrap()
        .entity_id
        .unwrap();
    let free = live.available_local_command_slots();
    let stop = CommandEnvelope::new(owner, 0, Command::Stop { entity_id: 999 });
    assert!(live.issue_local_commands(std::iter::repeat_n(stop, free)));
    // The app's pre-Logic drain must not free any of the local slots.
    let due = live.take_due_commands();
    assert!(due.is_empty());
    assert!(!live.issue_local_command(CommandEnvelope::new(
        owner,
        0,
        Command::LiveGameSpeed { speed: 6 },
    )));

    // Pending local occupancy is part of the save, not a transient counter.
    let saved = crate::util::save_codec::serialize(&live).unwrap();
    let mut loaded: Simulation = crate::util::save_codec::deserialize(&saved).unwrap();
    assert_eq!(
        loaded.pending_command_snapshot(),
        live.pending_command_snapshot()
    );
    assert!(!loaded.issue_local_command(CommandEnvelope::new(
        owner,
        0,
        Command::LiveGameSpeed { speed: 6 },
    )));

    let visits = live.production.factories().strip_visits_for_test(owner);
    let clears = std::cell::Cell::new(0);
    let mut clear = |_| clears.set(clears.get() + 1);
    let mut before_logic = |_: &Simulation| {
        assert_eq!(
            clears.get(),
            1,
            "request clear precedes the save boundary even after rejected append"
        )
    };
    let mut output = live
        .advance_app_frame(
            &due,
            &rules,
            67,
            TickLane::Ordinary,
            &mut FrameEffects::default()
                .with_production_strip(&visits)
                .with_production_request_cleared(&mut clear)
                .with_before_logic(&mut before_logic),
        )
        .unwrap();
    let admitted = output.take_admitted_commands();
    assert_eq!(admitted.len(), free + 1);
    assert_eq!(admitted[0], future);
    assert!(
        admitted[1..]
            .iter()
            .all(|command| matches!(command.payload, Command::Stop { .. }))
    );
    assert!(
        live.substrate
            .entities
            .get(held)
            .unwrap()
            .lifecycle
            .in_limbo()
    );
    assert_eq!(live.pending_command_snapshot(), [future.clone()]);

    // Playback has no saturated local queue. The recorded admitted batch
    // nevertheless excludes PLACE, so regenerating Strip cannot invent it.
    let recorded = serde_json::to_vec(&admitted).unwrap();
    let admitted: Vec<CommandEnvelope> = serde_json::from_slice(&recorded).unwrap();
    let (mut replay, _, _) = ready_infantry_prefix_world(&rules);
    let due = replay.take_due_replay_commands(admitted.clone());
    let mut replay_output = replay
        .advance_app_frame(
            &due,
            &rules,
            67,
            TickLane::Ordinary,
            &mut FrameEffects::default().with_production_strip(&visits),
        )
        .unwrap();
    assert_eq!(replay_output.take_admitted_commands(), admitted);
    assert_eq!(replay_output.tick.state_hash, output.tick.state_hash);
    assert!(
        replay
            .substrate
            .entities
            .get(held)
            .unwrap()
            .lifecycle
            .in_limbo()
    );

    // Strip consumed its completion link even though append failed. It must
    // not retry that PLACE after the next transfer reopens the local queue.
    for (sim, playback) in [(&mut live, false), (&mut replay, true)] {
        let due = if playback {
            sim.take_due_replay_commands([])
        } else {
            sim.take_due_commands()
        };
        let mut next = sim
            .advance_app_frame(
                &due,
                &rules,
                67,
                TickLane::Ordinary,
                &mut FrameEffects::default().with_production_strip(&visits),
            )
            .unwrap();
        assert!(next.take_admitted_commands().is_empty());
        assert!(
            sim.substrate
                .entities
                .get(held)
                .unwrap()
                .lifecycle
                .in_limbo()
        );
        assert_eq!(sim.pending_command_snapshot(), [future.clone()]);
    }
}

fn hold_rules() -> RuleSet {
    RuleSet::from_ini(&IniFile::from_str(
        "[Countries]\n0=Americans\n1=Alliance\n2=Russians\n3=Soviet\n[General]\nMaximumQueuedObjects=2\n\
         [InfantryTypes]\n\
         [VehicleTypes]\n0=MTNK\n1=AMCV\n\
         [AircraftTypes]\n\
         [BuildingTypes]\n0=GAWEAP\n\
         [MTNK]\nCost=700\nStrength=300\nSpeed=6\nTechLevel=1\nOwner=Americans\n\
         [AMCV]\nCost=3000\nStrength=1000\nSpeed=4\nTechLevel=1\nOwner=Americans\nBuildLimit=1\n\
         [GAWEAP]\nOwner=Americans\nFactory=UnitType\n",
    ))
    .expect("hold rules")
}

/// A funded American house with a war factory, for the hold and queue-cap tests.
fn hold_world() -> (Simulation, RuleSet, InternedId) {
    let rules = hold_rules();
    let mut sim = Simulation::new();
    spawn_structure(&mut sim, &rules, 1, "Americans", "GAWEAP", 10, 10);
    super::house_for_test(&mut sim.interner, &mut sim.houses, "Americans")
        .economy_mut()
        .set_credits_for_test(50_000);
    let owner = sim.interner.intern("Americans");
    (sim, rules, owner)
}

/// A PRODUCE resumes a held build even at its type's build limit: the held build
/// counts toward the limit, and `CanBuild(type, 1, 1)` passes a type one of the
/// house's factories holds (`0x004F8348`). The build start (`0x004C9EA0`)
/// restarts the rate from the resume frame and queues nothing.
#[test]
fn a_held_build_at_its_build_limit_resumes_on_produce() {
    let (mut sim, rules, owner) = hold_world();
    assert!(
        enqueue_by_type(
            &mut sim,
            &rules,
            "Americans",
            "AMCV",
            &mut crate::sim::world::FrameEffects::default(),
            false,
        )
        .is_ok()
    );
    assert!(suspend_production(
        &sim.interner,
        &mut sim.production,
        &sim.session,
        "Americans",
        ProductionCategory::Vehicle
    ));
    // The factory is already stopped, so a second hold is refused (0x004C9E60).
    assert!(!suspend_production(
        &sim.interner,
        &mut sim.production,
        &sim.session,
        "Americans",
        ProductionCategory::Vehicle
    ));
    assert_eq!(
        queue_view_for_owner(&sim, &rules, "Americans")[0].state,
        BuildQueueState::Paused
    );
    let option = super::production_tech::build_option_for_owner(
        &sim.substrate.entities,
        &sim.interner,
        &sim.type_tech_levels,
        &sim.production,
        &sim.session,
        &sim.debug_tools,
        &sim.houses,
        &sim.trigger_runtime,
        &sim.ext_modules,
        &rules,
        sim.interner.get("Americans"),
        "AMCV",
    )
    .expect("the type stays listed");
    assert_eq!(
        option.reason,
        Some(super::BuildDisabledReason::AtBuildLimit)
    );

    sim.session.set_binary_frame_for_test(300);
    assert!(
        enqueue_by_type(
            &mut sim,
            &rules,
            "Americans",
            "AMCV",
            &mut crate::sim::world::FrameEffects::default(),
            false,
        )
        .is_ok()
    );
    let factory = sim
        .production
        .factories_mut()
        .test_factory_mut(owner, ProductionCategory::Vehicle)
        .unwrap();
    assert!(!factory.suspended());
    assert!(factory.step_rate_frames() > 0);
    assert_eq!(
        *factory.step_timer(),
        CdTimer::started(300, i32::from(factory.step_rate_frames()))
    );
    assert!(factory.queue().is_empty(), "a resume queues nothing");
    assert_eq!(
        queue_view_for_owner(&sim, &rules, "Americans")[0].state,
        BuildQueueState::Building
    );
    // Running, the build no longer passes the limit: StartProduction refuses
    // the append (CheckBuildLimit, 0x004C9CEA) and scolds the house's player.
    assert!(
        !enqueue_by_type(
            &mut sim,
            &rules,
            "Americans",
            "AMCV",
            &mut crate::sim::world::FrameEffects::default(),
            false,
        )
        .is_ok()
    );
    assert!(sim.sound_events.iter().any(|event| {
        matches!(event, SimSoundEvent::ProductionRefused { owner: refused } if *refused == owner)
    }));
}

/// ExitObject's generic arm (`0x00444638..0x00444984`), here for retail
/// GAWEAP without its `WeaponsFactory=` key. The object leaves inside the
/// producer at its dock Cell, queues Move and takes that Cell as its
/// destination. The arm never reads the producer's rally (`+0x218`) and
/// makes no radio contact. A computer owner also queues Area_Guard, and its
/// House500200 post draws Scenario RNG and becomes the archive.
#[test]
#[ignore = "slow; CI runs it"]
fn a_producer_without_weapons_factory_takes_the_generic_exit_arm() {
    use super::production_spawn::{ExitArm, exit_arm};
    use crate::sim::combat::TargetKind;
    use crate::sim::components::NavTargetRef;
    use crate::sim::mission::MissionType;

    let Some((ini, art)) = crate::rules::retail_ini_fixture::retail_rules_and_art() else {
        return;
    };
    let ini = ini.without_entry_for_test("GAWEAP", "WeaponsFactory");
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
    rules.install_art_data(crate::rules::retail_ini_fixture::art_registry(&art));
    let gaweap = rules.object("GAWEAP").unwrap();
    assert_eq!(exit_arm(gaweap), ExitArm::Generic);
    let (width, height) = gaweap.foundation.dimensions();
    for human in [true, false] {
        let mut sim = Simulation::with_seed(0x4446_3800);
        intern_rule_type_ids(&mut sim.interner, &rules);
        sim.resolve_type_handles(&rules);
        let owner = sim.intern("Americans");
        let mut house = crate::sim::house_state::HouseState::new(owner, 0, None, human, 50_000, 10);
        house.set_base_center_for_test(Some((20, 20)));
        sim.houses.register(house);
        crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
        spawn_structure(&mut sim, &rules, 1, "Americans", "GAWEAP", 12, 12);
        sim.substrate
            .entities
            .get_mut(1)
            .unwrap()
            .set_archive_target(Some(TargetKind::Cell(24, 24)));
        arm_build_via(
            &mut sim,
            &rules,
            "Americans",
            "MTNK",
            ProductionCategory::Vehicle,
            70,
        );
        assert!(
            sim.production
                .factories_mut()
                .test_arm_ready(owner, ProductionCategory::Vehicle)
        );
        let product = super::factory_lifecycle::active_entity_id(
            &sim.substrate.entities,
            &sim.production,
            owner,
            ProductionCategory::Vehicle,
        )
        .unwrap();
        let dock = crate::sim::docking::building_dock::building_dock_cell(
            sim.playfield_bounds(),
            sim.playfield_size_height(),
            sim.object_placement_scope_depth(),
            &sim.substrate.occupancy,
            &sim.substrate.raw_cell_occupation,
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &sim.debug_tools,
            &sim.fog,
            &sim.house_alliances,
            &sim.team_script_vm,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            sim.map.overlay_grid.as_ref(),
            &sim.ares_firestorm,
            1,
            product,
            (0, 0),
            &rules,
        )
        .expect("a free dock Cell");
        let rng = rng_state(&sim.scenario_rng, &sim.main_rng, &sim.mapgen_rng);
        assert_eq!(
            super::production_queue::exit_produced_object(
                &mut sim,
                &rules,
                1,
                product,
                (0, 0),
                None,
                &mut crate::sim::world::FrameEffects::default(),
            ),
            crate::sim::ai_base_building::BuildingExit::Placed,
            "human {human}"
        );
        let unit = sim.substrate.entities.get(product).unwrap();
        assert!(!unit.lifecycle.in_limbo());
        let at = (unit.position.rx(), unit.position.ry());
        assert!(
            (12..12 + width).contains(&at.0) && (12..12 + height).contains(&at.1),
            "{at:?} lies inside the producer"
        );
        assert_eq!(
            unit.navigation.nav_com(),
            Some(NavTargetRef::cell(dock.0, dock.1))
        );
        assert!(!unit.has_live_contact_with(1));
        assert_eq!(unit.seldom.tether.partner(), None);
        if human {
            assert_eq!(unit.mission.queued().known(), Some(MissionType::Move));
            assert_eq!(unit.archive_target(), None);
            assert_eq!(
                rng_state(&sim.scenario_rng, &sim.main_rng, &sim.mapgen_rng),
                rng
            );
        } else {
            assert_eq!(unit.mission.queued().known(), Some(MissionType::AreaGuard));
            assert!(
                matches!(unit.archive_target(), Some(TargetKind::Cell(..))),
                "{:?}",
                unit.archive_target()
            );
            assert_ne!(
                unit.archive_target(),
                Some(TargetKind::Cell(24, 24)),
                "the post, not the producer's rally"
            );
            assert_ne!(
                rng_state(&sim.scenario_rng, &sim.main_rng, &sim.mapgen_rng),
                rng,
                "House500200 draws its post"
            );
        }
    }
}

/// Local Strip6A8DC6 consumes only its validated Factory references. Actual
/// completed-object facts, not a stale cameo's type, select EventCtor4C6AE0.
#[test]
fn local_strip_raw_place_preserves_remote_change_and_shared_hash() {
    use crate::sim::command::PlaceRecord;
    use crate::sim::world::FrameEffects;
    let rules = factory_constructor_rules();
    let (mut sim, owner, _) = ready_infantry_prefix_world(&rules);
    spawn_structure(&mut sim, &rules, 9, "Russians", "GAPILE", 28, 28);
    let remote = sim.interner.get("Russians").unwrap();
    arm_build_via(
        &mut sim,
        &rules,
        "Russians",
        "E1",
        ProductionCategory::Infantry,
        99,
    );
    assert!(
        sim.production
            .factories_mut()
            .test_arm_ready(remote, ProductionCategory::Infantry)
    );
    let hash = sim.state_hash();
    super::publish_production_changes(&mut sim, &rules, &mut FrameEffects::default());
    assert!(
        sim.network_command_queues()
            .local_records()
            .unwrap()
            .is_empty(),
        "no inferred local strip"
    );
    let mut local = sim.production.factories().strip_visits_for_test(owner)[0];
    local.type_id = sim.interner.get("E2").unwrap(); // A retained older cameo may share this Factory.
    let mut stale = local;
    stale.construction_order = stale.construction_order.wrapping_add(1);
    let visits = [stale, local, local];
    let cleared = std::cell::RefCell::new(Vec::new());
    let mut clear = |id| cleared.borrow_mut().push(id);
    super::publish_production_changes(
        &mut sim,
        &rules,
        &mut FrameEffects::default()
            .with_production_strip(&visits)
            .with_production_request_cleared(&mut clear),
    );
    assert_eq!(*cleared.borrow(), [local.type_id]);
    let raw = sim.network_command_queues().local_records().unwrap()[0].clone();
    let place = PlaceRecord::decode(&raw).unwrap();
    assert_eq!(
        (
            place.house_id,
            place.frame,
            place.rtti,
            place.type_index,
            place.naval,
            (place.x, place.y)
        ),
        (0, 0, 15, -1, 0, (0, 0))
    );
    assert_eq!(sim.network_command_queues().local_len(), 1);
    assert_eq!(
        sim.state_hash(),
        hash,
        "local notification latches are not shared gameplay state"
    );
    sim.session.set_current_house_for_test(Some(remote));
    let remote_visits = sim.production.factories().strip_visits_for_test(remote);
    super::publish_production_changes(
        &mut sim,
        &rules,
        &mut FrameEffects::default().with_production_strip(&remote_visits),
    );
    let records = sim
        .network_command_queues()
        .local_records()
        .unwrap()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        records.len(),
        2,
        "the remote change was untouched by local publication"
    );
    assert_eq!(PlaceRecord::decode(&records[1]).unwrap().house_id, 1);
    assert_eq!(sim.state_hash(), hash);
}
