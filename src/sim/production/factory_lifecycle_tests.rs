//! Production lifecycle scenarios: registry decisions must finish their held
//! object graph, accounting and successor work before returning to the caller.

use super::tests::spawn_structure;
use super::{ProductionCategory, cancel_production_for_owner, enqueue_by_type};
use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
use crate::sim::world::encode_production_record;
use crate::sim::world::intern_rule_type_ids;
use crate::sim::world::retain_process_state_for_load;
use crate::sim::world::rng_state;
use crate::sim::{intern::InternedId, rng::SimRng, world::Simulation};

pub(super) fn manager_rules() -> RuleSet {
    RuleSet::from_ini(&manager_ini()).expect("factory manager fixture")
}

fn manager_ini() -> IniFile {
    IniFile::from_str(
        "[Countries]\n0=Americans\n1=Russians\n[InfantryTypes]\n0=E1\n1=SLAV\n\
         [VehicleTypes]\n0=MTNK\n1=SMIN\n\
         [AircraftTypes]\n0=HORN\n1=ORCA\n\
         [BuildingTypes]\n0=GAPILE\n1=GAWEAP\n2=GACNST\n3=YAREFN\n4=GATECH\n5=GAAIRC\n6=GAPOWR\n\
         [E1]\nName=GI\nCost=200\nStrength=100\nArmor=flak\nSpeed=4\nSight=5\nTechLevel=1\nOwner=Americans\nLocomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\n\
         [SLAV]\nStrength=125\nSpeed=4\nStorage=4\nLocomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\n\
         [MTNK]\nName=Tank\nCost=700\nStrength=300\nArmor=heavy\nSpeed=6\nSight=6\nTechLevel=1\nOwner=Americans\nSpawns=HORN\nSpawnsNumber=3\nSpawnRegenRate=600\nSpawnReloadRate=25\nLocomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\
         [SMIN]\nCost=900\nStrength=2000\nSpeed=3\nTechLevel=1\nOwner=Americans\nPrerequisite=GATECH\nEnslaves=SLAV\nSlavesNumber=2\nSlaveRegenRate=500\nSlaveReloadRate=25\nLocomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\
         [HORN]\nStrength=75\nSpeed=14\nAmmo=1\n\
         [ORCA]\nCost=1000\nStrength=200\nSpeed=8\nTechLevel=1\nOwner=Americans\n\
         [GAPILE]\nOwner=Americans\nFactory=InfantryType\n\
         [GAWEAP]\nOwner=Americans\nFactory=UnitType\n\
         [GACNST]\nOwner=Americans\nFactory=BuildingType\nConstructionYard=yes\n\
         [YAREFN]\nCost=1000\nStrength=2000\nFoundation=1x1\nTechLevel=1\nOwner=Americans\nEnslaves=SLAV\nSlavesNumber=2\nSlaveRegenRate=500\nSlaveReloadRate=25\n\
         [GAPOWR]\nCost=800\nStrength=500\nFoundation=1x1\nTechLevel=1\nOwner=Americans\n\
         [GATECH]\nStrength=500\n\
         [GAAIRC]\nOwner=Americans\nFactory=AircraftType\nHelipad=yes\n",
    )
}

fn world(seed: u64) -> (Simulation, RuleSet, InternedId) {
    world_with(manager_rules(), seed)
}

fn world_with(rules: RuleSet, seed: u64) -> (Simulation, RuleSet, InternedId) {
    let mut sim = Simulation::with_seed(seed);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let owner = sim.interner.intern("Americans");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 50_000, 10,
        ));
    spawn_structure(&mut sim, &rules, 1, "Americans", "GAWEAP", 10, 10);
    spawn_structure(&mut sim, &rules, 2, "Americans", "GAPILE", 14, 10);
    spawn_structure(&mut sim, &rules, 3, "Americans", "GACNST", 18, 10);
    spawn_structure(&mut sim, &rules, 4, "Americans", "GATECH", 22, 10);
    (sim, rules, owner)
}

fn capture_offline_barracks(
    mode: crate::sim::scenario_session::ScenarioGameMode,
    passive: bool,
    derelict: bool,
) -> Option<(crate::sim::runtime::SimRuntime, InternedId, u64, u64)> {
    use crate::map::entities::parse_map_entities;
    use crate::sim::command::Command;
    use crate::sim::house_state::HouseState;
    use crate::sim::world::{FrameEffects, TickLane};

    let (mut runtime, owner, original) = retail_barracks_sale_runtime(false, false, 50_000)?;
    let resources = runtime.resources.clone();
    let rules = &resources.rules;
    let sim = &mut runtime.simulation;
    let neutral = sim.intern("Neutral");
    let mut house = HouseState::new(neutral, 1, Some(neutral), false, 0, 10);
    house.set_multiplay_passive_for_test(passive);
    sim.houses.register(house);
    let mut map_ini = String::from("[Structures]\n0=Neutral,NAHAND,60,24,23,0,None,0,0,0\n");
    if derelict {
        map_ini.push_str("[VeraDerelicts]\n0=yes");
    }
    let structures = parse_map_entities(&IniFile::from_str(&map_ini), 4);
    let captured = sim.next_stable_object_id();
    assert_eq!(sim.spawn_from_map(&structures, Some(rules)), 1);
    assert_eq!(sim.entities().get(captured).unwrap().owner(), neutral);
    assert!(!sim.entities().get(captured).unwrap().building_online());
    sim.session.set_game_mode(mode);
    let engineer = sim
        .spawn_object("SENGINEER", "Russians", 24, 26, 0, rules)
        .unwrap();
    assert!(sim.rebuild_dynamic_navigation(rules));
    assert!(sim.apply_command(
        "Russians",
        &Command::CaptureBuilding {
            engineer_id: engineer,
            target_building_id: captured
        },
        Some(rules)
    ));
    for _ in 0..600 {
        if runtime.simulation.entities().get(captured).unwrap().owner() == owner {
            break;
        }
        runtime
            .advance_frame(&[], 67, TickLane::Ordinary, &mut FrameEffects::default())
            .unwrap();
    }
    let sim = &mut runtime.simulation;
    assert_eq!(
        sim.entities().get(captured).unwrap().owner(),
        owner,
        "engineer capture"
    );
    Some((runtime, owner, original, captured))
}

#[test]
fn offline_authored_enemy_and_campaign_barracks_keep_their_power_state() {
    use crate::sim::scenario_session::ScenarioGameMode::{Campaign, Skirmish};
    for (mode, passive, derelict) in [
        (Skirmish, true, false),
        (Skirmish, false, true),
        (Campaign, true, true),
    ] {
        let Some((runtime, _, _, captured)) = capture_offline_barracks(mode, passive, derelict)
        else {
            return;
        };
        assert!(
            !runtime
                .simulation
                .entities()
                .get(captured)
                .unwrap()
                .building_online(),
            "{mode:?}, passive={passive}, derelict={derelict}"
        );
    }
}

/// #5619: a paid Conscript must exit the captured primary, even when the map
/// starts that barracks offline and the player already has a working barracks.
#[test]
fn captured_derelict_primary_barracks_delivers_infantry() {
    use crate::sim::command::Command;
    use crate::sim::scenario_session::ScenarioGameMode::Skirmish;
    use crate::sim::world::{FrameEffects, TickLane};

    let Some((mut runtime, owner, original, captured)) =
        capture_offline_barracks(Skirmish, true, true)
    else {
        return;
    };
    let resources = runtime.resources.clone();
    let rules = &resources.rules;
    let sim = &mut runtime.simulation;
    if !sim.production.is_primary_factory(original) {
        assert!(sim.apply_command(
            "Russians",
            &Command::TogglePrimaryFactory {
                entity_id: original
            },
            Some(rules)
        ));
    }
    assert!(sim.apply_command(
        "Russians",
        &Command::TogglePrimaryFactory {
            entity_id: captured
        },
        Some(rules)
    ));
    assert!(sim.production.is_primary_factory(captured));
    assert!(!sim.production.is_primary_factory(original));
    assert!(sim.apply_command(
        "Russians",
        &Command::QueueProduction {
            type_id: sim.interner.get("E2").unwrap()
        },
        Some(rules)
    ));
    let category = ProductionCategory::Infantry;
    let product = sim
        .production
        .factories()
        .view(owner, category)
        .unwrap()
        .object
        .unwrap()
        .entity_id
        .unwrap();
    for _ in 0..1500 {
        let sim = &mut runtime.simulation;
        if !sim.entities().get(product).unwrap().lifecycle.in_limbo() {
            break;
        }
        let visits = sim.production.factories().strip_visits_for_test(owner);
        runtime
            .advance_frame(
                &[],
                67,
                TickLane::Ordinary,
                &mut FrameEffects::default().with_production_strip(&visits),
            )
            .unwrap();
    }
    let sim = &runtime.simulation;
    let conscript = sim.entities().get(product).unwrap();
    assert!(!conscript.lifecycle.in_limbo());
    assert!(sim.houses[&owner].economy().spent_credits() > 0);
    let exit = (conscript.position.rx(), conscript.position.ry());
    assert!(
        exit == (25, 24),
        "Conscript exited at {exit:?}; captured barracks is at (24,23), original at (14,10)"
    );
}

/// A stock, settled barracks prior for ordinary paid production and SELL.
/// The real theater SHP binder supplies sale control; this fixture never
/// arms a Factory, completion flag or BuildingDown stage.
pub(super) fn retail_barracks_sale_runtime(
    second_barracks: bool,
    radar: bool,
    initial_credits: i32,
) -> Option<(crate::sim::runtime::SimRuntime, InternedId, u64)> {
    use crate::sim::house_state::HouseState;
    use crate::sim::runtime::{SimResources, SimRuntime};

    let mut rules =
        crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")?.rules;
    let (_, mut assets) = crate::rules::retail_ini_fixture::retail_assets()?;
    crate::map::theater::load_theater(&mut assets, "TEMPERATE");
    rules.bind_building_buildup_assets(&assets, "TEMPERATE");
    assert!(rules.has_buildup("NAHAND"));
    let mut sim = Simulation::with_seed(0x5091_4000);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    super::tests::install_infantry_delivery_fixture_map(&mut sim);
    let owner = sim.interner.intern("Russians");
    let mut house = HouseState::new(owner, 0, Some(owner), true, initial_credits, 10);
    house.project_country_mults(&rules, &sim.interner);
    sim.houses.register(house);
    sim.session.set_current_house_for_test(Some(owner));
    let mut buildings = vec![("NACNST", 5, 10), ("NAHAND", 14, 10), ("NAPOWR", 23, 10)];
    if radar {
        buildings.push(("NARADR", 30, 10));
    }
    if second_barracks {
        buildings.push(("NAHAND", 14, 20));
    }
    for (index, (name, x, y)) in buildings.into_iter().enumerate() {
        let id = index as u64 + 1;
        spawn_structure(&mut sim, &rules, id, "Russians", name, x, y);
        sim.substrate
            .entities
            .get_mut(id)
            .unwrap()
            .health
            .set_for_test(rules.object(name).unwrap().strength);
        sim.remove_entity_occupancy(id);
        super::tests::stamp_type_foundation(&mut sim, &rules, id);
        sim.add_entity_occupancy(id);
        assert!(
            sim.register_live_object(id),
            "the supplied live building takes ordinary visits"
        );
    }
    assert!(sim.rebuild_dynamic_navigation(&rules));
    Some((
        SimRuntime {
            simulation: sim,
            resources: std::sync::Arc::new(SimResources::new(rules)),
        },
        owner,
        2,
    ))
}

fn paid_infantry_with_backup() -> Option<(crate::sim::runtime::SimRuntime, InternedId, u64, u64)> {
    use crate::sim::world::{FrameEffects, TickLane};
    let (mut runtime, owner, barracks) = retail_barracks_sale_runtime(true, false, 50_000)?;
    for _ in 0..8 {
        runtime
            .advance_frame(&[], 67, TickLane::Ordinary, &mut FrameEffects::default())
            .unwrap();
    }
    for _ in 0..2 {
        assert!(
            enqueue_by_type(
                &mut runtime.simulation,
                &runtime.resources.rules,
                "Russians",
                "E2",
                &mut FrameEffects::default(),
                false,
            )
            .is_ok()
        );
    }
    for _ in 0..100 {
        if runtime.simulation.houses[&owner].economy().spent_credits() > 0 {
            break;
        }
        runtime
            .advance_frame(&[], 67, TickLane::Ordinary, &mut FrameEffects::default())
            .unwrap();
    }
    let sim = &runtime.simulation;
    let backup = sim
        .entities()
        .iter_sorted()
        .find(|(id, entity)| *id != barracks && sim.interner.resolve(entity.type_ref()) == "NAHAND")
        .map(|(id, _)| id)
        .unwrap();
    Some((runtime, owner, barracks, backup))
}

/// A real Temporal owner supplies the online transition, but not a queue
/// callback. Capture449284 supplies later automatic recovery. Save/load must
/// retain +71 so the otherwise identical user hold refuses that recovery.
#[test]
#[ignore = "slow; CI runs it"]
fn offline_backup_recovery_distinguishes_saved_system_and_user_holds() {
    use crate::sim::house_state::HouseState;
    use crate::sim::snapshot::GameSnapshot;
    use crate::sim::world::{FrameEffects, SnapshotProcessState};

    let mut hold_hashes = Vec::new();
    for user_hold in [false, true] {
        let Some((mut runtime, owner, barracks, backup)) = paid_infantry_with_backup() else {
            return;
        };
        let rules = &runtime.resources.rules;
        let sim = &mut runtime.simulation;
        let other = sim.interner.intern("Opponent");
        let mut house = HouseState::new(other, 1, Some(owner), false, 50_000, 10);
        house.project_country_mults(rules, &sim.interner);
        sim.houses.register(house);
        assert!(sim.houses.order().contains(&owner));
        let attacker = sim
            .spawn_object("CLEG", "Opponent", 12, 20, 0, rules)
            .unwrap();
        let captured = sim
            .spawn_object("NAHAND", "Opponent", 28, 20, 0, rules)
            .unwrap();
        if user_hold {
            assert!(super::suspend_production(
                &sim.interner,
                &mut sim.production,
                &sim.session,
                "Russians",
                ProductionCategory::Infantry
            ));
        }
        sim.temporal_initiate_warp(
            attacker,
            Some(backup),
            rules,
            None,
            &mut FrameEffects::default(),
        );
        assert!(!sim.entities().get(backup).unwrap().building_online());
        sim.techno_limbo_with_rules(barracks, rules);
        Simulation::temporal_let_go(
            &mut sim.substrate,
            &mut sim.houses,
            &mut sim.power_states,
            attacker,
            rules.ares_form(),
        );
        assert!(sim.entities().get(backup).unwrap().building_online());
        let held = sim
            .production
            .factories()
            .view(owner, ProductionCategory::Infantry)
            .unwrap();
        assert!(
            !held.is_running(),
            "release alone supplies no native queue callback"
        );
        let product = held.object.unwrap().entity_id;
        let progress = held.progress;
        let order = held.construction_order();
        let credits = sim.houses[&owner].economy().credits();
        let spent = sim.houses[&owner].economy().spent_credits();

        // Match Scenario load's native reseed while retaining process RNG and
        // exercising the production save/restore owner, not raw native SAV.
        sim.scenario_rng = SimRng::new(0);
        hold_hashes.push(sim.state_hash());
        let bytes = GameSnapshot::save(sim, 0, rules.simulation_config_hash(), "offline-backup", 0);
        let mut restored = GameSnapshot::load(&bytes).unwrap().sim;
        retain_process_state_for_load(
            &mut restored.substrate.raw_cell_occupation,
            &mut restored.session,
            &mut restored.main_rng,
            &mut restored.mapgen_rng,
            &mut restored.map.resolved_terrain,
            &mut restored.map.shared_cell_dummy,
            SnapshotProcessState::Live(sim),
        );
        restored.restore_after_snapshot_load().unwrap();
        restored.resolve_type_handles(rules);
        restored.rebuild_caches_after_load(
            sim.map.resolved_terrain.as_ref().unwrap().clone(),
            sim.terrain_speed_config().clone(),
            rules,
        );
        assert!(restored.rebuild_dynamic_navigation(rules));
        assert_eq!(restored.state_hash(), sim.state_hash());

        for branch in [&mut *sim, &mut restored] {
            branch.change_owner_with_rules(
                captured,
                owner,
                rules,
                None,
                &mut FrameEffects::default(),
            );
            let factory = branch
                .production
                .factories()
                .view(owner, ProductionCategory::Infantry)
                .unwrap();
            assert_eq!(
                factory.is_running(),
                !user_hold,
                "only a system hold auto-recovers"
            );
            assert_eq!(factory.progress, progress);
            assert_eq!(factory.object.unwrap().entity_id, product);
            assert_eq!(factory.construction_order(), order);
            assert_eq!(factory.queue.len(), 1);
            assert_eq!(branch.houses[&owner].economy().credits(), credits);
            assert_eq!(branch.houses[&owner].economy().spent_credits(), spent);
            if user_hold {
                assert!(
                    enqueue_by_type(
                        branch,
                        rules,
                        "Russians",
                        "E2",
                        &mut FrameEffects::default(),
                        false
                    )
                    .is_ok()
                );
                let factory = branch
                    .production
                    .factories()
                    .view(owner, ProductionCategory::Infantry)
                    .unwrap();
                assert!(
                    factory.is_running(),
                    "ordinary same-type selection resumes the original head"
                );
                assert_eq!(factory.object.unwrap().entity_id, product);
                assert_eq!(factory.queue.len(), 1);
            }
        }
        assert_eq!(restored.state_hash(), sim.state_hash());
    }
    assert_ne!(
        hold_hashes[0], hold_hashes[1],
        "automatic-recovery eligibility is simulation state"
    );
}

/// Cancelling the active item while the only barracks sells: StartNext4CA5A0
/// pops one queued type and its forced Begin (4CA60A) refuses, so the
/// Factory keeps one queued type and no object. A save made then must load.
#[test]
fn restore_accepts_a_queued_tail_left_by_a_refused_start_next() {
    use crate::sim::world::{FrameEffects, TickLane};

    let Some((mut runtime, owner, barracks)) = retail_barracks_sale_runtime(false, true, 50_000)
    else {
        return;
    };
    for _ in 0..8 {
        runtime
            .advance_frame(&[], 67, TickLane::Ordinary, &mut FrameEffects::default())
            .unwrap();
    }
    for name in ["E2", "FLAKT", "FLAKT"] {
        assert!(
            enqueue_by_type(
                &mut runtime.simulation,
                &runtime.resources.rules,
                "Russians",
                name,
                &mut FrameEffects::default(),
                false
            )
            .is_ok()
        );
    }
    for _ in 0..100 {
        if runtime.simulation.houses[&owner].economy().spent_credits() > 0 {
            break;
        }
        runtime
            .advance_frame(&[], 67, TickLane::Ordinary, &mut FrameEffects::default())
            .unwrap();
    }
    let rules = &runtime.resources.rules;
    let sim = &mut runtime.simulation;
    assert!(super::production_sell::sell_back(
        sim,
        rules,
        barracks,
        super::SellOrder::Player,
        None,
        &mut FrameEffects::default()
    ));
    assert!(cancel_production_for_owner(
        sim,
        rules,
        "Russians",
        super::ProductionCancellation::Type {
            type_id: "E2".into(),
            naval: false
        },
        false,
        &mut FrameEffects::default(),
    ));
    let factory = sim
        .production
        .factories()
        .view(owner, ProductionCategory::Infantry)
        .unwrap();
    assert!(factory.object.is_none());
    assert_eq!(factory.queue.len(), 1);
    super::validate_restored_factory_state(
        &sim.substrate.entities,
        &sim.interner,
        &sim.production,
        rules,
    )
    .unwrap();
}

// The save traces the snapshot layout once per process; unoptimized, that
// trace and this body's four simulations need more than libtest's 2 MiB.
#[test]
fn prerequisite_loss_events_preserve_player_copies_cleanup_and_snapshot_replay() {
    crate::test_fixture::on_game_stack(
        prerequisite_loss_events_preserve_player_copies_cleanup_and_snapshot_replay_body,
    );
}

fn prerequisite_loss_events_preserve_player_copies_cleanup_and_snapshot_replay_body() {
    use crate::sim::command::{CommandEnvelope, ProductionEvent};
    use crate::sim::replay::{ReplayHeader, ReplayLog, ReplayRunner};
    use crate::sim::runtime::{SimResources, SimRuntime};
    use crate::sim::snapshot::GameSnapshot;
    use crate::sim::world::{FrameEffects, TickLane};

    let (mut sim, rules, owner) = world(0xfac7_1308);
    sim.session.set_current_house_for_test(Some(owner));
    for name in ["SMIN", "SMIN", "MTNK"] {
        assert!(
            enqueue_by_type(
                &mut sim,
                &rules,
                "Americans",
                name,
                &mut FrameEffects::default(),
                false,
            )
            .is_ok()
        );
    }
    let parent = held_id(&sim, owner, ProductionCategory::Vehicle);
    let child_ids = children(&sim, parent);
    for _ in 0..40 {
        sim.advance_tick(&[], Some(&rules), None, None, 67);
    }
    assert!(!sim.houses[&owner].tech_recheck_pending());
    sim.uninit_with_rules(4, &rules);
    assert!(sim.houses[&owner].tech_recheck_pending());
    // Full native Scenario load reseeds its saved stream to zero. Isolate the
    // recheck roundtrip from that intentional transition, and retain the live
    // process cursors through the same in-scenario load seam as the app.
    sim.scenario_rng = SimRng::new(0);
    let bytes = GameSnapshot::save(&sim, 0, rules.simulation_config_hash(), "factory-loss", 0);
    let mut restored = GameSnapshot::load(&bytes).expect("current snapshot").sim;
    retain_process_state_for_load(
        &mut restored.substrate.raw_cell_occupation,
        &mut restored.session,
        &mut restored.main_rng,
        &mut restored.mapgen_rng,
        &mut restored.map.resolved_terrain,
        &mut restored.map.shared_cell_dummy,
        crate::sim::world::SnapshotProcessState::Live(&sim),
    );
    restored
        .restore_after_snapshot_load()
        .expect("restore held-object references");
    restored.resolve_type_handles(&rules);
    assert!(
        restored.houses[&owner].tech_recheck_pending(),
        "a saved loss cannot consume the pending recheck"
    );
    assert_eq!(restored.state_hash(), sim.state_hash(), "saved loss state");

    let header = ReplayHeader {
        version: crate::sim::replay::REPLAY_VERSION,
        tick_hz: 15,
        seed: sim.session.seed(),
        pixel_conversion_bounds: sim.session.pixel_conversion_bounds(),
        map_name: sim.session.map_name().to_owned(),
        rules_hash: rules.simulation_config_hash(),
    };
    let mut resources = SimResources::empty();
    resources.rules = rules;
    let mut live = SimRuntime {
        simulation: sim,
        resources: std::sync::Arc::new(resources),
    };
    let mut replay_resources = SimResources::empty();
    replay_resources.rules = manager_rules();
    let mut replay = SimRuntime {
        simulation: restored,
        resources: std::sync::Arc::new(replay_resources),
    };
    let type_id = live.simulation.interner.get("SMIN").unwrap();
    let cancellation = |event| {
        CommandEnvelope::synchronized(
            encode_production_record(
                &live.simulation.interner,
                &live.simulation.session,
                &live.simulation.houses,
                owner,
                event,
                type_id,
                &live.resources.rules,
            )
            .unwrap(),
            live.simulation.session.tick() + 1,
        )
    };
    let input = cancellation(ProductionEvent::Abandon);
    let abandon_all = cancellation(ProductionEvent::AbandonAll);
    let mut output = live
        .advance_frame(
            &[input.clone()],
            67,
            TickLane::Ordinary,
            &mut FrameEffects::default(),
        )
        .expect("loss and player cancel frame");
    let admitted_commands = output.take_admitted_commands();
    assert_eq!(
        admitted_commands,
        [input.clone(), input, abandon_all],
        "the player's identical ABANDON and the strip's ABANDON both reach the event tail"
    );
    assert_eq!(output.tick.executed_commands, 3);
    assert_gone(&live.simulation, parent, &child_ids);
    // Phobos TechnoClass_Init (hook 0x6F42F7) sets House1FC again as the
    // abandons construct the next queued heads and their slaves.
    assert_eq!(
        live.simulation.houses[&owner].tech_recheck_pending(),
        crate::rules::PHOBOS_ENABLED
    );
    let head = held_id(&live.simulation, owner, ProductionCategory::Vehicle);
    assert_eq!(
        live.simulation.interner.resolve(
            live.simulation
                .substrate
                .entities
                .get(head)
                .unwrap()
                .type_ref()
        ),
        "MTNK"
    );
    assert!(
        live.simulation
            .production
            .factories()
            .view(owner, ProductionCategory::Vehicle)
            .unwrap()
            .queue
            .is_empty()
    );
    let mut log = ReplayLog::new(header);
    log.record_tick(output.tick.tick, admitted_commands, output.tick.state_hash);
    let hashes =
        ReplayRunner::run_runtime(&mut replay, &log, 67).expect("recorded production replay");
    assert_eq!(hashes, [Some(live.simulation.state_hash())]);
    assert_gone(&replay.simulation, parent, &child_ids);
    let mut next = live
        .advance_frame(&[], 67, TickLane::Ordinary, &mut FrameEffects::default())
        .expect("post-loss frame");
    assert!(
        next.take_admitted_commands().is_empty(),
        "the consumed dirty flag emits no repeated cancellation"
    );
}

pub(super) fn held_id(sim: &Simulation, owner: InternedId, category: ProductionCategory) -> u64 {
    sim.production
        .factories()
        .view(owner, category)
        .unwrap()
        .object
        .unwrap()
        .entity_id
        .unwrap()
}

pub(super) fn children(sim: &Simulation, parent: u64) -> Vec<u64> {
    let ids: Vec<_> =
        if let Some(manager) = sim.substrate.entities.get(parent).unwrap().spawn_manager() {
            manager
                .slots()
                .iter()
                .map(|slot| slot.spawn().unwrap())
                .collect()
        } else {
            sim.substrate
                .entities
                .get(parent)
                .unwrap()
                .slave_manager()
                .map(|manager| manager.slaves().collect())
                .unwrap_or_default()
        };
    for &id in &ids {
        let child = sim
            .substrate
            .entities
            .get(id)
            .expect("held manager child remains represented");
        assert!(child.lifecycle.in_limbo() && !child.lifecycle.cell_marked());
        assert!(
            child.seldom.spawn_owner_id.owner() == Some(parent)
                || child.seldom.slave.owner() == Some(parent)
        );
    }
    ids
}

fn assert_gone(sim: &Simulation, parent: u64, child_ids: &[u64]) {
    assert!(!sim.substrate.entities.contains(parent));
    for &child in child_ids {
        assert!(!sim.substrate.entities.contains(child));
    }
}

pub(super) fn assert_constructor_words(sim: &Simulation, parent: u64, expected: &mut SimRng) {
    for id in std::iter::once(parent).chain(children(sim, parent)) {
        let word = (expected.next_u32() & 0xffff) as u16;
        assert_eq!(
            sim.substrate
                .entities
                .get(id)
                .unwrap()
                .techno_ctor_random_word(),
            word
        );
    }
    assert_eq!(sim.scenario_rng.logical_state(), expected.logical_state());
}

/// House4F9265 permits only PlayerPtr's Sidebar6A7D20 publication. The same
/// raw ABANDON10/ABANDON_ALL2E stream then executes on every network receiver.
pub(crate) fn prerequisite_loss_cancellation_fixture(
    transfer: impl FnOnce(&mut Simulation, &mut Simulation, &[crate::sim::command::CommandRecord]),
) {
    use crate::sim::command::{ProductionEvent, ProductionRecord};
    use crate::sim::command_queue::FrameChecksumState;
    use crate::sim::house_state::HouseState;
    use crate::sim::scenario_session::ScenarioGameMode;
    use crate::sim::world::FrameEffects;

    let (mut sender, rules, owner) = world(0x6aa6_0021);
    let (mut receiver, _, _) = world(0x6aa6_0021);
    for sim in [&mut sender, &mut receiver] {
        let other = sim.interner.intern("Russians");
        sim.houses
            .register(HouseState::new(other, 1, None, true, 50_000, 10));
        sim.session.set_current_house_for_test(Some(owner));
        sim.session.set_game_mode(ScenarioGameMode::Lan);
        // An admitted build and its valid successor precede the prerequisite
        // loss. All publication/receiver decisions below use ordinary owners.
        for name in ["SMIN", "MTNK"] {
            assert!(
                enqueue_by_type(
                    sim,
                    &rules,
                    "Americans",
                    name,
                    &mut FrameEffects::default(),
                    false
                )
                .is_ok()
            );
        }
        sim.uninit_with_rules(4, &rules);
        assert!(sim.houses[&owner].tech_recheck_pending());
    }
    let other = receiver.interner.get("Russians").unwrap();
    receiver.session.set_current_house_for_test(Some(other));
    let held = held_id(&sender, owner, ProductionCategory::Vehicle);
    let rng = rng_state(&sender.scenario_rng, &sender.main_rng, &sender.mapgen_rng);
    let events = sender.recheck_house_tech_tree(owner, &rules, &mut Default::default());
    assert!(
        receiver
            .recheck_house_tech_tree(owner, &rules, &mut Default::default())
            .is_empty(),
        "a remote human clears its recheck without publishing another strip"
    );
    assert!(!sender.houses[&owner].tech_recheck_pending());
    assert!(!receiver.houses[&owner].tech_recheck_pending());
    assert_eq!(
        rng_state(&sender.scenario_rng, &sender.main_rng, &sender.mapgen_rng),
        rng
    );
    assert_eq!(
        held_id(&sender, owner, ProductionCategory::Vehicle),
        held,
        "publication cannot cancel the product before the shared record executes"
    );
    assert!(sender.issue_local_commands(events));
    let records = sender
        .network_command_queues()
        .local_records()
        .expect("generated cancellation must be publishable by the native codec")
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let typed = records
        .iter()
        .map(|record| ProductionRecord::decode(record).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        typed.iter().map(|event| event.event).collect::<Vec<_>>(),
        [ProductionEvent::Abandon, ProductionEvent::AbandonAll]
    );
    for event in typed {
        // SMIN is VehicleTypes index1 in the existing fixture. The record's
        // actual House/frame/type selector, rather than outer metadata, travels.
        assert_eq!(
            (event.house_id, event.frame, event.type_index, event.naval),
            (0, 0, 1, 0)
        );
    }
    assert!(
        receiver
            .network_command_queues()
            .local_records()
            .unwrap()
            .is_empty()
    );
    transfer(&mut sender, &mut receiver, &records);
    for sim in [&mut sender, &mut receiver] {
        let tick = sim.session.tick() + 1;
        // The received packet's FRAMEINFO uses the ordinary borrowed checksum
        // owner too; it is not removed to isolate the two gameplay records.
        let mut checksums = FrameChecksumState::new();
        assert_eq!(
            sim.apply_due_commands(
                &[],
                &rules,
                tick,
                &mut FrameEffects::default().with_network_commands(&mut checksums),
            )
            .0,
            2
        );
        assert_eq!(sim.synchronized_network_command_count(), 0);
        assert!(
            sim.entities().get(held).is_none(),
            "the rejected held product is disposed"
        );
        let active = held_id(sim, owner, ProductionCategory::Vehicle);
        assert_eq!(
            sim.interner
                .resolve(sim.entities().get(active).unwrap().type_ref()),
            "MTNK",
            "ABANDON_ALL must not remove the valid promoted successor"
        );
    }
    assert_eq!(
        rng_state(&sender.scenario_rng, &sender.main_rng, &sender.mapgen_rng),
        rng_state(
            &receiver.scenario_rng,
            &receiver.main_rng,
            &receiver.mapgen_rng
        )
    );
    assert_eq!(sender.state_hash(), receiver.state_hash());
}

/// A 900-credit tank buildable from a war factory, and an Industrial Plant type
/// (`UnitsCostBonus=.75`) that is not yet on the map, for a house with no money.
fn plant_world() -> (Simulation, RuleSet, InternedId) {
    let rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(
        "[Countries]\n0=Americans\n1=Russians\n[VehicleTypes]\n0=HTNK\n\
         [BuildingTypes]\n0=NAWEAP\n1=NAINDP\n\
         [HTNK]\nOwner=Russians\nCost=900\nStrength=400\nSpeed=5\nTechLevel=1\n\
         [NAWEAP]\nOwner=Russians\nFactory=UnitType\n\
         [NAINDP]\nStrength=1000\nFoundation=1x1\nFactoryPlant=yes\nUnitsCostBonus=.75\n",
    ))
    .expect("FactoryPlant fixture");
    let mut sim = Simulation::with_seed(0xc057_0f01);
    sim.install_resolved_terrain_for_new_map(crate::map::resolved_terrain::test_flat_ground_grid(
        32,
    ));
    crate::sim::arena_fixture::supply_native_map(&mut sim);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let owner = sim.interner.intern("Russians");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 0, 10,
        ));
    spawn_structure(&mut sim, &rules, 1, "Russians", "NAWEAP", 10, 10);
    (sim, rules, owner)
}

fn spawn_plant(sim: &mut Simulation, rules: &RuleSet) {
    sim.spawn_object("NAINDP", "Russians", 20, 20, 0, rules)
        .expect("the Industrial Plant unlimbos");
}

/// With no money the tank still starts (`HouseClass::CanBuild @ 0x004F7870` has no
/// money check) owing its house's Cost_Of (`0x004C9DE1`), which a live Industrial
/// Plant discounts, and the sidebar offers it at that price, not greyed.
#[test]
fn a_build_starts_without_money_owing_its_cost_of() {
    let (mut sim, rules, owner) = plant_world();
    spawn_plant(&mut sim, &rules);
    let options = super::build_options_for_owner(&sim, &rules, "Russians");
    let tank = options
        .iter()
        .find(|option| sim.interner.resolve(option.type_id) == "HTNK")
        .expect("the tank is offered");
    assert!(tank.enabled);
    assert_eq!(tank.cost, 675);
    assert!(
        enqueue_by_type(
            &mut sim,
            &rules,
            "Russians",
            "HTNK",
            &mut crate::sim::world::FrameEffects::default(),
            false,
        )
        .is_ok()
    );
    for _ in 0..30 {
        sim.advance_tick(&[], Some(&rules), None, None, 67);
    }
    let factory = sim
        .production
        .factories_mut()
        .test_factory_mut(owner, ProductionCategory::Vehicle)
        .unwrap();
    assert_eq!(factory.balance(), 675);
    assert!(factory.on_hold() && factory.progress() == 0);
}

/// The cancel refund is the Cost_Of at cancel time less the Balance still owed
/// (`0x004CA029..0x004CA046`). An Industrial Plant built after the first step
/// lowers the Cost_Of below that Balance, so the cancel takes money.
#[test]
fn a_cancel_refunds_the_cost_of_at_cancel_time() {
    let (mut sim, rules, owner) = plant_world();
    assert!(
        enqueue_by_type(
            &mut sim,
            &rules,
            "Russians",
            "HTNK",
            &mut crate::sim::world::FrameEffects::default(),
            false,
        )
        .is_ok()
    );
    crate::sim::credit_income::add_credits(&mut sim.houses, owner, 1000);
    let progress = |sim: &mut Simulation| {
        let factory = sim
            .production
            .factories_mut()
            .test_factory_mut(owner, ProductionCategory::Vehicle)
            .unwrap();
        (factory.progress(), factory.balance())
    };
    for _ in 0..2000 {
        if progress(&mut sim).0 > 0 {
            break;
        }
        sim.advance_tick(&[], Some(&rules), None, None, 67);
    }
    // The first step pays 900 / 53.
    assert_eq!(progress(&mut sim), (1, 884));
    spawn_plant(&mut sim, &rules);
    let before = sim.houses[&owner].economy().credits();
    assert!(cancel_production_for_owner(
        &mut sim,
        &rules,
        "Russians",
        crate::sim::production::ProductionCancellation::Type {
            type_id: "HTNK".into(),
            naval: false
        },
        false,
        &mut crate::sim::world::FrameEffects::default(),
    ));
    assert_eq!(sim.houses[&owner].economy().credits(), before + 675 - 884);
}

/// Bounded production loop: the declared lab's startup pool has one infantry,
/// so its fallback grants an otherwise unbuildable type without an override.
/// Existing owners perform capture, payment, save restoration and loss ABANDON.
#[test]
fn secret_lab_fallback_capture_paid_queue_snapshot_and_loss_share_the_existing_owners() {
    use crate::sim::house_state::HouseState;
    use crate::sim::snapshot::GameSnapshot;
    use crate::sim::world::{FrameEffects, SnapshotProcessState};

    let mut ini = manager_ini();
    ini.merge(&IniFile::from_str(
        "[BuildingTypes]\n7=LAB\n\
        [LAB]\nStrength=100\nCapturable=yes\nNeedsEngineer=yes\nSecretLab=yes\n\
        [General]\nSecretInfantry=E1\n[E1]\nTechLevel=-1\n[Clear]\nBuildable=yes\n",
    ));
    let (mut sim, rules, owner) = world_with(RuleSet::from_ini(&ini).unwrap(), 0x68c0_5001);
    sim.session.set_current_house_for_test(Some(owner));
    let other = sim.interner.intern("Russians");
    sim.houses
        .register(HouseState::new(other, 1, Some(other), false, 0, 10));
    // Ordinary building Unlimbo needs buildable Clear and a cell inside
    // the supplied Size diamond. This also publishes its native threat cache.
    super::tests::install_infantry_delivery_fixture_map(&mut sim);
    let lab = sim
        .spawn_object("LAB", "Russians", 30, 20, 0, &rules)
        .unwrap();
    Simulation::assign_secret_lab_production(
        &mut sim.interner,
        &mut sim.scenario_rng,
        &mut sim.substrate,
        &rules,
    );
    let fallback = sim
        .substrate
        .entities
        .get(lab)
        .unwrap()
        .secret_lab_fallback()
        .unwrap();
    assert_eq!(sim.interner.resolve(fallback.1), "E1");
    // Native Begin_Production takes already-admitted events and checks the
    // build limit, so the pre-capture gate belongs to the sidebar/Select owner.
    assert!(
        !super::production_tech::build_option_for_owner(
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
            "E1"
        )
        .unwrap()
        .enabled
    );
    sim.change_owner_with_rules(lab, owner, &rules, None, &mut FrameEffects::default());
    assert!(
        super::production_tech::build_option_for_owner(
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
            "E1"
        )
        .unwrap()
        .enabled
    );
    assert_eq!(sim.houses[&owner].base_projection().secret_labs(), [lab]);
    assert!(
        sim.houses[&other]
            .base_projection()
            .secret_labs()
            .is_empty()
    );
    assert!(
        enqueue_by_type(
            &mut sim,
            &rules,
            "Americans",
            "E1",
            &mut FrameEffects::default(),
            false
        )
        .is_ok()
    );
    assert!(
        enqueue_by_type(
            &mut sim,
            &rules,
            "Americans",
            "E1",
            &mut FrameEffects::default(),
            false
        )
        .is_ok()
    );
    let product = held_id(&sim, owner, ProductionCategory::Infantry);
    for _ in 0..20 {
        sim.advance_tick(&[], Some(&rules), None, None, 67);
    }
    assert_eq!(held_id(&sim, owner, ProductionCategory::Infantry), product);
    let progress = sim
        .production
        .factories()
        .view(owner, ProductionCategory::Infantry)
        .unwrap()
        .progress;
    assert!(
        progress > 0 && progress < 54,
        "actual paid work: {progress}"
    );
    assert!(sim.houses[&owner].economy().spent_credits() > 0);
    let bytes = GameSnapshot::save(&sim, 0, rules.simulation_config_hash(), "secret-lab", 0);
    let mut restored = GameSnapshot::load(&bytes).unwrap().sim;
    retain_process_state_for_load(
        &mut restored.substrate.raw_cell_occupation,
        &mut restored.session,
        &mut restored.main_rng,
        &mut restored.mapgen_rng,
        &mut restored.map.resolved_terrain,
        &mut restored.map.shared_cell_dummy,
        SnapshotProcessState::Live(&sim),
    );
    restored.restore_after_snapshot_load().unwrap();
    restored.resolve_type_handles(&rules);
    assert_eq!(
        restored
            .substrate
            .entities
            .get(lab)
            .unwrap()
            .secret_lab_fallback(),
        Some(fallback)
    );
    assert_eq!(
        restored.houses[&owner].base_projection().secret_labs(),
        [lab]
    );
    assert_eq!(
        held_id(&restored, owner, ProductionCategory::Infantry),
        product
    );
    assert!(
        super::production_tech::build_option_for_owner(
            &restored.substrate.entities,
            &restored.interner,
            &restored.type_tech_levels,
            &restored.production,
            &restored.session,
            &restored.debug_tools,
            &restored.houses,
            &restored.trigger_runtime,
            &restored.ext_modules,
            &rules,
            restored.interner.get("Americans"),
            "E1"
        )
        .unwrap()
        .enabled
    );
    let credits = restored.houses[&owner].economy().credits();
    let spent = restored.houses[&owner].economy().spent_credits();
    restored.change_owner_with_rules(lab, other, &rules, None, &mut FrameEffects::default());
    assert!(
        restored.houses[&owner]
            .base_projection()
            .secret_labs()
            .is_empty()
    );
    assert_eq!(
        restored.houses[&other].base_projection().secret_labs(),
        [lab]
    );
    assert_eq!(
        restored
            .substrate
            .entities
            .get(lab)
            .unwrap()
            .secret_lab_fallback(),
        Some(fallback)
    );
    assert!(
        !super::production_tech::build_option_for_owner(
            &restored.substrate.entities,
            &restored.interner,
            &restored.type_tech_levels,
            &restored.production,
            &restored.session,
            &restored.debug_tools,
            &restored.houses,
            &restored.trigger_runtime,
            &restored.ext_modules,
            &rules,
            restored.interner.get("Americans"),
            "E1"
        )
        .unwrap()
        .enabled
    );
    // The loss recheck reaches ordinary strip cancellation. Both duplicate
    // requests are removed and the held identity is destroyed, not delivered.
    for _ in 0..2 {
        restored.advance_tick(&[], Some(&rules), None, None, 67);
    }
    assert!(!restored.substrate.entities.contains(product));
    assert!(
        restored
            .production
            .factories()
            .view(owner, ProductionCategory::Infantry)
            .is_none()
    );
    assert!(restored.houses[&owner].economy().credits() >= credits);
    assert!(restored.houses[&owner].economy().spent_credits() >= spent);
    assert_eq!(restored.houses[&owner].economy().credits(), 50_000);
    restored.uninit_with_rules(lab, &rules);
    assert!(
        restored.houses[&other]
            .base_projection()
            .secret_labs()
            .is_empty()
    );
}
