//! Native passive AI -> scanner -> actual FireError/Evaluate -> assignment.
//! World admission and inter-step pose/list changes are supplied, as in the
//! original corpus. The separate retail-map test covers production composition.
use super::*;
use crate::map::resolved_terrain::ResolvedTerrainGrid;
use crate::sim::house_state::HouseState;
use crate::sim::mission::{MissionId, MissionTimer};
use crate::sim::movement::locomotor::MovementLayer;
use crate::sim::timer::CdTimer;
use crate::sim::world::bridge_test_evidence::restored_retail;
use serde_json::json;

// The supplied 0x100 -> 0x400 -> 0x100 history proves live flag reactivity.
// It does not execute an Engineer repair or prove ordinary rebuilding.
fn move_retail_fv(
    scenario: &mut crate::headless_scenario::HeadlessScenario,
    owner: crate::sim::intern::InternedId,
    start: (u16, u16),
    destination: (u16, u16),
    stop_at: (u16, u16),
    deck: bool,
) -> u64 {
    use crate::sim::command::{Command, CommandEnvelope};
    let runtime = &mut scenario.runtime;
    let owner_name = runtime.simulation.interner.resolve(owner).to_owned();
    let id = runtime
        .simulation
        .spawn_object(
            "FV",
            &owner_name,
            start.0,
            start.1,
            0,
            &runtime.resources.rules,
        )
        .expect("ordinary FV placement on bank/road");
    // Keep the isolated movement preparation from acquiring hostiles. The
    // targeting entry state is restored explicitly after both arrivals.
    runtime
        .simulation
        .substrate
        .entities
        .passive_scan_mut_for_test(id)
        .unwrap()
        .set_passive_scan_timer_for_test(MissionTimer::armed(
            runtime.simulation.session.binary_frame(),
            1_000_000,
        ));
    let command = CommandEnvelope::new(
        owner,
        runtime.simulation.session.tick() + 1,
        Command::Move {
            entity_id: id,
            target_rx: destination.0,
            target_ry: destination.1,
        },
    );
    let mut stop_sent = false;
    for frame in 0..1200 {
        // A cell-target Move on the footprint intentionally selects the deck.
        // Ground admission instead crosses between exterior road cells; Stop
        // finishes the paid movement head after entering the desired cell.
        let stop = (!stop_sent
            && destination != stop_at
            && runtime
                .simulation
                .substrate
                .entities
                .get(id)
                .is_some_and(|e| (e.position.rx(), e.position.ry()) == stop_at))
        .then(|| {
            stop_sent = true;
            CommandEnvelope::new(
                owner,
                runtime.simulation.session.tick() + 1,
                Command::Stop { entity_id: id },
            )
        });
        runtime
            .advance_frame(
                if frame == 0 {
                    std::slice::from_ref(&command)
                } else {
                    stop.as_slice()
                },
                crate::headless_scenario::SIM_TICK_MS,
                crate::sim::world::TickLane::Ordinary,
                &mut crate::sim::world::FrameEffects::default(),
            )
            .unwrap();
        let entity = runtime.simulation.substrate.entities.get(id).unwrap();
        if (entity.position.rx(), entity.position.ry()) == stop_at
            && crate::sim::movement::motion_query::is_moving(&entity) != Some(true)
        {
            assert_eq!(
                entity.on_bridge(),
                deck,
                "ordinary Move selected wrong layer at {stop_at:?}"
            );
            assert_eq!(
                entity.position.exact_z_leptons(),
                Some(if deck { 1040 } else { 624 })
            );
            assert!(
                runtime
                    .simulation
                    .substrate
                    .occupancy
                    .get(stop_at.0, stop_at.1)
                    .unwrap()
                    .iter_layer(if deck {
                        MovementLayer::Bridge
                    } else {
                        MovementLayer::Ground
                    })
                    .any(|entry| entry.entity_id == id)
            );
            println!(
                "FV {id} moved {start:?}->{destination:?}, stopped {stop_at:?}, deck={deck}, frames={}",
                frame + 1
            );
            return id;
        }
    }
    panic!(
        "ordinary FV Move failed {start:?}->{destination:?}, stop {stop_at:?}: {:?}",
        runtime.simulation.substrate.entities.get(id)
    );
}

fn assert_retail_target_state_restored(live: &Simulation, restored: &Simulation, ids: [u64; 2]) {
    // Native Scenario load (683564) reseeds its RNG and Map resize recreates
    // the shared Dummy. An uninterrupted future is therefore not expected to
    // match a restored future. Compare the saved actors directly, then compare
    // the two restored continuations below without normalizing either state.
    assert_eq!(
        restored.scenario_rng.logical_state(),
        crate::sim::rng::SimRng::new(0).logical_state()
    );
    for id in ids {
        let before = live.substrate.entities.get(id);
        let after = restored.substrate.entities.get(id);
        assert_eq!(before.is_some(), after.is_some(), "restored actor {id}");
        if let (Some(before), Some(after)) = (before, after) {
            let before_hot = live.substrate.entities.hot_of(id).unwrap();
            let after_hot = restored.substrate.entities.hot_of(id).unwrap();
            assert_eq!(json!(before.position), json!(after.position));
            assert_eq!(before.on_bridge(), after.on_bridge());
            assert_eq!(
                before_hot.passive_scan().timer(),
                after_hot.passive_scan().timer()
            );
            assert_eq!(
                before.seldom.rearm_timer.timer(),
                after.seldom.rearm_timer.timer()
            );
            assert_eq!(json!(before.attack_target), json!(after.attack_target));
            assert_eq!(
                before_hot.passive_scan().acquired(),
                after_hot.passive_scan().acquired()
            );
            assert_eq!(before_hot.estimated_health(), after_hot.estimated_health());
            assert_eq!(before.health.current(), after.health.current());
            assert_eq!(
                before.lifecycle.object_alive(),
                after.lifecycle.object_alive()
            );
            assert_eq!(before.lifecycle.in_limbo(), after.lifecycle.in_limbo());
            assert_eq!(before.death.is_dying(), after.death.is_dying());
        }
    }
    for xy in [(64, 69), (66, 69)] {
        let before = live
            .map
            .resolved_terrain
            .as_ref()
            .unwrap()
            .cell(xy.0, xy.1)
            .unwrap();
        let after = restored
            .map
            .resolved_terrain
            .as_ref()
            .unwrap()
            .cell(xy.0, xy.1)
            .unwrap();
        assert_eq!(before.level, after.level);
        assert_eq!(before.bridge_facts.raw_flags, after.bridge_facts.raw_flags);
    }
}

#[test]
#[ignore = "requires physical retail Hills and production movement/restore; no native whole-scene claim"]
fn retail_hills_passive_bridge_layers_survive_movement_and_restore() {
    retail_hills_collapsed_scene(|_, _| {});
}

pub(super) fn retail_hills_collapsed_scene(
    mut observe: impl FnMut(&Simulation, &str),
) -> (
    crate::headless_scenario::HeadlessScenario,
    ResolvedTerrainGrid,
) {
    use crate::sim::snapshot::GameSnapshot;
    let retail = std::env::var("RA2_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| crate::test_fixture::game_config().unwrap().paths.ra2_dir);
    let mut scenario = crate::headless_scenario::load(&retail, "Hills.mmx", 0x0B21_D6E5).unwrap();
    let pristine = scenario
        .sim()
        .map
        .resolved_terrain
        .as_ref()
        .unwrap()
        .clone();
    observe(scenario.sim(), "initial_loaded");
    for xy in [(64, 69), (66, 69)] {
        let cell = pristine.cell(xy.0, xy.1).unwrap();
        assert_eq!(
            (cell.level, cell.slope_type, cell.base_land_type),
            (6, 0, 7)
        );
        assert_eq!(
            cell.base_speed_costs.track,
            Some(crate::util::native_x87::NativeF32Bits::ONE)
        );
        assert!(!cell.base_ground_walk_blocked);
        assert_ne!(cell.bridge_facts.raw_flags & 0x100, 0);
    }
    let owner = scenario.sim().session.current_house().unwrap();
    let source = move_retail_fv(&mut scenario, owner, (64, 72), (64, 69), (64, 69), true);
    // Initially same owner so movement preparation cannot cause combat. The
    // hostile House link is a supplied acquisition-entry boundary below.
    let target = move_retail_fv(&mut scenario, owner, (62, 69), (68, 69), (66, 69), false);
    observe(scenario.sim(), "after_ordinary_fv_moves");
    let enemy = scenario.runtime.simulation.intern("Russians");
    // Snapshot401's House admission (d11222e2c) models the native House array:
    // every registered House carries the name FromName50C170 reads and the
    // array holds it once. Register the hostile House exactly that way, as
    // the roster reader would, so the retail save/restore witnesses below
    // keep validating state the native array can hold.
    scenario
        .runtime
        .simulation
        .houses
        .get_or_register_for_test(enemy, || {
            let mut house = HouseState::new(enemy, 0, None, true, 0, 10);
            house.initialize_scenario_name("Russians");
            // The synthetic House is only the acquisition-entry boundary the
            // passive-scan steps below consume; it must sit the match out.
            // Its one FV dies inside this fixture, so without MultiplayPassive
            // the defeat gate (4F8E92..4F8F77) reads the House empty,
            // MPlayer_Defeated (4FC3DE..4FC6B7) completes the match at the
            // local house's win, and the savour expiry (4F85BE) later turns
            // every frame tail terminal — after which the pending-delete
            // drain (Main_Tick 55DE9F -> 725C70) no longer runs and a
            // hut-consumed Engineer could never leave storage in its repair
            // frame. MultiplayPassive is the defeat gate's own skip for
            // houses that do not participate in the match result.
            house.make_multiplay_passive();
            house
        });
    if !scenario.runtime.simulation.houses.order().contains(&enemy) {}
    scenario
        .runtime
        .simulation
        .substrate
        .entities
        .change_owner(target, enemy);
    {
        let runtime = &mut scenario.runtime;
        runtime
            .simulation
            .substrate
            .mission_assign_exact(
                source,
                MissionId::from_known(MissionType::Guard),
                runtime.simulation.session.binary_frame(),
            )
            .unwrap();
        runtime
            .simulation
            .substrate
            .entities
            .passive_scan_mut_for_test(source)
            .unwrap()
            .timer_mut_for_test()
            .clear();
        let entity = runtime
            .simulation
            .substrate
            .entities
            .get_mut(source)
            .unwrap();
        // Native composed deck-to-ground rearm boundary: ready weapons
        // reject earlier in T58; the busy deck source reaches Evaluate's G27.
        // The reverse direction rejects in InRange before G27.
        entity.seldom.rearm_timer.set_for_test(CdTimer::started(
            runtime.simulation.session.binary_frame() as i32,
            10,
        ));
        passive_acquire_step(
            &mut runtime.simulation,
            source,
            &runtime.resources.rules,
            &mut ObjectAiCtx {
                overlay_registry: Some(runtime.resources.rules.overlay_registry()),
                ..Default::default()
            },
        );
        assert!(
            runtime
                .simulation
                .substrate
                .entities
                .get(source)
                .unwrap()
                .attack_target
                .target()
                .is_none()
        );
        assert!(
            !runtime
                .simulation
                .substrate
                .entities
                .passive_scan(source)
                .unwrap()
                .acquired()
        );
    }
    let bytes = GameSnapshot::save_validated(
        scenario.sim(),
        scenario.map.ini.content_hash(),
        scenario.runtime.resources.rules.simulation_config_hash(),
        "Retail bridge layer scan",
        0,
    );
    let mut first = restored_retail(&scenario, &pristine, &bytes);
    let second = restored_retail(&scenario, &pristine, &bytes);
    assert_retail_target_state_restored(scenario.sim(), &first, [source, target]);
    assert_eq!(first.state_hash(), second.state_hash());
    for sim in [&first, &second] {
        for (id, deck, xy) in [(source, true, (64, 69)), (target, false, (66, 69))] {
            let e = sim.substrate.entities.get(id).unwrap();
            assert_eq!(e.on_bridge(), deck);
            assert_eq!(
                e.position.exact_z_leptons(),
                Some(if deck { 1040 } else { 624 })
            );
            assert!(
                sim.substrate
                    .occupancy
                    .get(xy.0, xy.1)
                    .unwrap()
                    .iter_layer(if deck {
                        MovementLayer::Bridge
                    } else {
                        MovementLayer::Ground
                    })
                    .any(|entry| entry.entity_id == id)
            );
        }
    }
    scenario.runtime.simulation = second;
    for frame in 0..40 {
        let runtime = &mut scenario.runtime;
        runtime
            .advance_frame(
                &[],
                crate::headless_scenario::SIM_TICK_MS,
                crate::sim::world::TickLane::Ordinary,
                &mut crate::sim::world::FrameEffects::default(),
            )
            .unwrap();
        std::mem::swap(&mut runtime.simulation, &mut first);
        runtime
            .advance_frame(
                &[],
                crate::headless_scenario::SIM_TICK_MS,
                crate::sim::world::TickLane::Ordinary,
                &mut crate::sim::world::FrameEffects::default(),
            )
            .unwrap();
        assert_eq!(
            runtime.simulation.state_hash(),
            first.state_hash(),
            "restored acquisition continuation frame{frame}"
        );
        assert!(
            runtime
                .simulation
                .substrate
                .entities
                .get(source)
                .unwrap()
                .attack_target
                .target()
                .is_none()
        );
        std::mem::swap(&mut runtime.simulation, &mut first);
    }
    println!(
        "retail Hills: legal opposite layers, busy/ready passive scans and two restored futures matched 40 frames"
    );
    observe(scenario.sim(), "before_collapse_after_restored_40_frames");
    collapse_retail_scene(&mut scenario, &pristine, [source, target], &mut observe);
    (scenario, pristine)
}

/// Continue the physical scene through existing world publication; damage is
/// supplied at the bridge receiver boundary, not claimed as an FV launch.
fn collapse_retail_scene(
    scenario: &mut crate::headless_scenario::HeadlessScenario,
    pristine: &ResolvedTerrainGrid,
    actors: [u64; 2],
    observe: &mut impl FnMut(&Simulation, &str),
) {
    use crate::sim::bridge_state::BridgeDamageEvent;
    use crate::sim::snapshot::GameSnapshot;
    let runtime = &mut scenario.runtime;
    let warhead_ref = runtime.simulation.intern("HE");
    let event = BridgeDamageEvent {
        rx: 64,
        ry: 69,
        damage: runtime.resources.rules.bridge_rules.strength + 1,
        warhead_ref,
        is_ion_cannon: false,
        impact_z_leptons: 1040,
    };
    let mut collapsed = false;
    for _ in 0..8 {
        collapsed |= crate::sim::world::bridge_orchestrator::apply_bridge_damage_events(
            &mut runtime.simulation,
            &runtime.resources.rules,
            &[event],
        );
        if !runtime
            .simulation
            .map
            .resolved_terrain
            .as_ref()
            .unwrap()
            .cell(64, 69)
            .unwrap()
            .bridge_facts
            .has_structural_bridge()
        {
            break;
        }
    }
    assert!(collapsed, "real bridge dispatcher must publish collapse");
    assert!(
        !runtime
            .simulation
            .map
            .resolved_terrain
            .as_ref()
            .unwrap()
            .cell(64, 69)
            .unwrap()
            .bridge_facts
            .has_structural_bridge()
    );
    observe(&runtime.simulation, "after_receiver_collapse_before_load");
    let bytes = GameSnapshot::save_validated(
        &runtime.simulation,
        scenario.map.ini.content_hash(),
        runtime.resources.rules.simulation_config_hash(),
        "Collapsed passive scan scene",
        0,
    );
    let mut first = restored_retail(scenario, pristine, &bytes);
    let second = restored_retail(scenario, pristine, &bytes);
    assert_retail_target_state_restored(scenario.sim(), &first, actors);
    assert_eq!(first.state_hash(), second.state_hash());
    for restored in [&first, &second] {
        assert!(
            !restored
                .map
                .resolved_terrain
                .as_ref()
                .unwrap()
                .cell(64, 69)
                .unwrap()
                .bridge_facts
                .has_structural_bridge()
        );
    }
    scenario.runtime.simulation = second;
    for frame in 0..4 {
        let runtime = &mut scenario.runtime;
        runtime
            .advance_frame(
                &[],
                crate::headless_scenario::SIM_TICK_MS,
                crate::sim::world::TickLane::Ordinary,
                &mut crate::sim::world::FrameEffects::default(),
            )
            .unwrap();
        std::mem::swap(&mut runtime.simulation, &mut first);
        runtime
            .advance_frame(
                &[],
                crate::headless_scenario::SIM_TICK_MS,
                crate::sim::world::TickLane::Ordinary,
                &mut crate::sim::world::FrameEffects::default(),
            )
            .unwrap();
        assert_eq!(
            runtime.simulation.state_hash(),
            first.state_hash(),
            "collapsed target/lifecycle restore frame{frame}"
        );
        std::mem::swap(&mut runtime.simulation, &mut first);
    }
    println!("retail Hills bridge receiver collapse and four restored continuation frames matched");
    observe(scenario.sim(), "after_collapsed_restore_and_4_frames");
}
