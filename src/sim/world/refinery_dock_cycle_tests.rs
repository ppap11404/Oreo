//! War Miner refinery visits through the production frame (`advance_tick`):
//! Harvest's return states, Mission_Enter's docking handshake and pad drive,
//! the hull turn, Mission_Unload's dumps and the departure, on the oracle
//! replay's scene (a single-dock refinery at NW (6, 9), pad (9, 10)).

use super::refinery_dock_test_support::{Scene, scene, scene_with};
use crate::rules::ruleset::RuleSet;
use crate::sim::miner::{CargoBale, MinerState, ResourceType};
use crate::sim::mission::{MissionId, MissionType};
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::sim_frame_upkeep::install_fixture_path_grid;
use crate::sim::world::sim_navigation_rebuild::path_grid_snapshot;
use crate::sim::world::world_orders::unit_building_click_action;

/// One miner's observable state after a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    cell: (u16, u16),
    mission: MissionId,
    contact: Option<u64>,
    tethered: bool,
    unloading: bool,
    facing: u16,
    ore: usize,
}

fn sample(s: &Scene, id: u64) -> Sample {
    let miner = s.sim.substrate.entities.get(id).unwrap();
    let state = miner.miner().unwrap();
    Sample {
        cell: (miner.position.rx(), miner.position.ry()),
        mission: miner.mission.current(),
        contact: miner.seldom.radio_contacts.slot(0),
        tethered: miner.seldom.tether.partner().is_some(),
        unloading: state.unload_active(),
        facing: miner.body_facing_current(s.sim.session.binary_frame()),
        ore: state
            .cargo()
            .iter()
            .filter(|b| b.resource_type == ResourceType::Ore)
            .count(),
    }
}

/// Run frames until the miner's unload latch is up (the Unload first pass).
fn run_until_unloading(s: &mut Scene) {
    for _ in 0..1500 {
        frame(s);
        if sample(s, s.miner).unloading {
            return;
        }
    }
    panic!("the miner never started unloading");
}

fn credits(s: &Scene) -> i32 {
    let owner = s.sim.interner.get("Americans").unwrap();
    s.sim.houses[&owner].economy().credits()
}

/// Advance one production frame; returns the owner's credits after it.
fn frame(s: &mut Scene) -> i32 {
    frame_with_effects(s, &[], &mut crate::sim::world::FrameEffects::default())
}

/// Same fixture frame as `advance_tick`, with caller-owned frame effects.
fn frame_with_effects(
    s: &mut Scene,
    commands: &[crate::sim::command::CommandEnvelope],
    effects: &mut crate::sim::world::FrameEffects<'_>,
) -> i32 {
    let overlay = crate::sim::tiberium::test_support::overlay_registry();
    let grid = path_grid_snapshot(&s.sim.map.path_grid);
    install_fixture_path_grid(&mut s.sim.map.path_grid, grid.as_deref());
    s.sim
        .advance_master_frame(
            commands,
            &s.rules,
            Some(overlay),
            67,
            crate::sim::world::TickLane::Ordinary,
            false,
            effects,
        )
        .expect("fixture frame must complete")
        .into_tick();
    credits(s)
}

/// A second full War Miner in Mission_Harvest's FINDING_HOME state.
fn spawn_returning_miner(s: &mut Scene, cell: (u16, u16)) -> u64 {
    let id = s
        .sim
        .spawn_object("HARV", "Americans", cell.0, cell.1, 0, &s.rules)
        .expect("second miner");
    let now = s.sim.session.binary_frame();
    s.sim
        .substrate
        .mission_assign_exact(id, MissionId::from_known(MissionType::Harvest), now)
        .unwrap();
    let entity = s.sim.substrate.entities.get_mut(id).unwrap();
    entity
        .mission
        .set_handler_state(MinerState::ReturnToRefinery.cursor());
    s.sim.substrate.update_miner(id, |record| {
        record.set_cargo_for_test(vec![
            CargoBale {
                tiberium_type: crate::rules::tiberium_type::TiberiumTypeId(0),
                resource_type: ResourceType::Ore,
                value: 25,
            };
            40
        ]);
    });
    id
}

fn returning_input() -> serde_json::Value {
    serde_json::json!({
        "name": "cycle",
        "linked": false,
        "mission": "harvest",
        "status": 2,
        "miner_cell": [14, 12],
        "storage": [40.0, 0.0],
    })
}

fn returning_scene() -> Scene {
    scene(&returning_input())
}

/// Original43C366/4DEF0C call Radio65ADF0 against actual slots, not the
/// type's capacity. The single critic's original supplied-state probe has
/// NumberOfDocks1 and [OTHER,NULL], and returns1. Additional retained slot
/// controls live in tools/spatial_oracle/refinery_dock.json.
#[test]
fn admission_owner_uses_actual_sparse_contact_slots() {
    let mut s = returning_scene();
    let refinery = s.sim.substrate.entities.get_mut(s.refinery).unwrap();
    *refinery.seldom.radio_contacts = crate::sim::radio::Contacts::with_capacity(2);
    refinery.seldom.radio_contacts.insert(99).unwrap();
    let before_rng = s.sim.scenario_rng.logical_state();
    assert_eq!(
        crate::sim::radio::transmit(
            &mut s.sim,
            s.miner,
            s.refinery,
            crate::sim::radio::RadioMessage::CanEnter,
            crate::sim::radio::RadioPayload::default(),
            &s.rules,
            &mut crate::sim::world::FrameEffects::default(),
        ),
        crate::sim::radio::RadioResponse::Roger,
        "CAN_LOAD must share the actual-slot Radio owner"
    );
    assert_eq!(
        crate::sim::miner::miner_system::find_docking_bay(
            s.sim.playfield_bounds(),
            s.sim.playfield_size_height(),
            &mut s.sim.substrate,
            &s.sim.interner,
            &s.sim.production,
            &s.sim.terrain_objects,
            &s.sim.session,
            &s.sim.house_alliances,
            &mut s.sim.lifecycle_test_events,
            &s.sim.houses,
            s.sim.map.zone_grid.as_ref(),
            s.sim.map.resolved_terrain.as_ref(),
            &s.sim.ares_tunnels,
            &s.rules,
            s.miner,
            &s.rules.object("HARV").unwrap().dock,
            false,
            false
        ),
        Some(s.refinery),
        "the narrow scan must share the same actual-slot predicate"
    );
    let refinery = s.sim.substrate.entities.get(s.refinery).unwrap();
    assert_eq!(refinery.seldom.radio_contacts.slot(0), Some(99));
    assert_eq!(refinery.seldom.radio_contacts.slot(1), None);
    assert_eq!(s.sim.scenario_rng.logical_state(), before_rng);
}

/// A refinery's single dock held by one miner refuses a second miner's
/// CAN_LOAD, so the click's What_Action leaves Select (`0x0074017E`) and no
/// order goes out; the docked miner's own slot still admits it.
#[test]
fn a_busy_refinery_leaves_a_second_miners_click_on_select() {
    let mut s = returning_scene();
    run_until_unloading(&mut s);
    let second = spawn_returning_miner(&mut s, (15, 15));
    // What_Action admits only a human player's Unit (House `0x0050B6F0`).
    s.sim
        .session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    s.sim
        .session
        .set_current_house_for_test(Some(s.sim.substrate.entities.get(s.miner).unwrap().owner()));
    assert_eq!(
        unit_building_click_action(
            &s.sim.substrate.occupancy,
            &s.sim.substrate.entities,
            &s.sim.interner,
            &s.sim.session,
            &s.sim.house_alliances,
            &s.sim.houses,
            &s.sim.ares_tunnels,
            second,
            s.refinery,
            &s.rules
        ),
        None
    );
    assert_eq!(
        unit_building_click_action(
            &s.sim.substrate.occupancy,
            &s.sim.substrate.entities,
            &s.sim.interner,
            &s.sim.session,
            &s.sim.house_alliances,
            &s.sim.houses,
            &s.sim.ares_tunnels,
            s.miner,
            s.refinery,
            &s.rules
        ),
        Some(crate::sim::world::EntryClickAction::Enter)
    );
}

/// The Unit setter's Dock arm (`0x00742E47..0x0074312A`) for a guarding miner
/// sent to a free refinery of its `Dock=` list: the refinery takes its HELLO
/// (`0x00742EF7`), so it queues Enter (`0x00742F37`) and the destination
/// becomes NULL.
#[test]
fn a_guarding_miner_sent_to_a_free_refinery_queues_enter_without_a_destination() {
    let mut s = returning_scene();
    let now = s.sim.session.binary_frame();
    s.sim
        .substrate
        .mission_assign_exact(s.miner, MissionId::from_known(MissionType::Guard), now)
        .unwrap();
    s.sim.set_unit_destination(
        s.miner,
        crate::sim::components::NavTargetRef::Object { id: s.refinery },
        &s.rules,
        true,
        &mut crate::sim::world::FrameEffects::default(),
    );
    let miner = s.sim.substrate.entities.get(s.miner).unwrap();
    assert_eq!(miner.seldom.radio_contacts.slot(0), Some(s.refinery));
    assert_eq!(miner.mission.queued().known(), Some(MissionType::Enter));
    assert_eq!(miner.navigation.nav_com(), None);
}

/// Selling the refinery under an unloading miner: the sale's stage-0 visit,
/// the frame after the order's, broadcasts RUN_AWAY (`0x0044AB5A`), which
/// drops the latch and hands the miner to Harvest (`0x00737A98`) with its
/// cargo and its contact; the next visit's OVER_OUT (stage 1) releases it
/// from the pad.
#[test]
fn selling_the_refinery_mid_unload_hands_the_miner_to_harvest() {
    let mut s = returning_scene();
    run_until_unloading(&mut s);
    let refinery = s.refinery;
    let type_id = s
        .sim
        .interner
        .resolve(s.sim.substrate.entities.get(refinery).unwrap().type_ref())
        .to_string();
    s.rules.set_buildup_control_for_test(&type_id, [0, 25, 2]);
    let sale_order = crate::sim::command::CommandEnvelope::new(
        s.sim.substrate.entities.get(refinery).unwrap().owner(),
        s.sim.session.tick() + 1,
        crate::sim::command::Command::SellBuilding {
            entity_id: refinery,
        },
    );
    // The order stands for this frame's event (`EventClass::Execute`); the
    // frame's own Selling mission does not visit yet.
    let overlay = crate::sim::tiberium::test_support::overlay_registry();
    let grid = path_grid_snapshot(&s.sim.map.path_grid);
    let tick = s.sim.advance_tick(
        &[sale_order],
        Some(&s.rules),
        grid.as_deref(),
        Some(overlay),
        67,
    );
    assert_eq!(tick.executed_commands, 1);
    assert!(
        sample(&s, s.miner).unloading,
        "the order's frame changes nothing"
    );
    frame(&mut s);
    let after = sample(&s, s.miner);
    assert!(!after.unloading, "RUN_AWAY dropped the latch");
    assert!(after.tethered);
    assert_eq!(after.contact, Some(refinery), "RUN_AWAY keeps the contact");
    assert_eq!(after.ore, 40, "nothing was dumped");
    assert_eq!(
        after.mission,
        MissionId::from_known(MissionType::Harvest),
        "Harvest queued and commenced"
    );
    assert_eq!(
        s.sim
            .substrate
            .entities
            .get(s.miner)
            .unwrap()
            .seldom
            .display_type_override
            .image(),
        None
    );
    frame(&mut s);
    let after = sample(&s, s.miner);
    assert!(!after.tethered, "OVER_OUT released the miner");
    assert_eq!(after.contact, None);
    assert_eq!(after.ore, 40);
}

/// A refinery captured under an unloading miner: `BuildingClass::ChangeOwner`
/// takes along only contacts at their dock coordinate
/// (`0x00448559..0x004486C8`), and a refinery's is the cell beside the pad
/// the miner stands on. So the miner keeps its owner, RUN_AWAY drops its
/// unload latch and OVER_OUT releases it.
#[test]
fn capturing_the_refinery_mid_unload_sends_the_miner_off() {
    let mut s = returning_scene();
    run_until_unloading(&mut s);
    let owner = s.sim.substrate.entities.get(s.miner).unwrap().owner();
    let russians = s.sim.interner.intern("Russians");
    s.sim
        .houses
        .register(crate::sim::house_state::HouseState::new(
            russians, 1, None, false, 0, 10,
        ));
    s.sim.change_owner_with_rules(
        s.refinery,
        russians,
        &s.rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    );
    let refinery = s.sim.substrate.entities.get(s.refinery).unwrap();
    assert_eq!(refinery.owner(), russians);
    assert!(refinery.seldom.radio_contacts.is_empty());
    assert_eq!(refinery.seldom.tether.partner(), None);
    let after = sample(&s, s.miner);
    assert_eq!(
        s.sim.substrate.entities.get(s.miner).unwrap().owner(),
        owner
    );
    assert!(!after.unloading, "RUN_AWAY dropped the latch");
    assert!(!after.tethered, "OVER_OUT released the miner");
    assert_eq!(after.contact, None);
    assert_eq!(after.ore, 40, "nothing was dumped");
}

/// A refinery destroyed under an unloading miner: the NowDead contact loop
/// (`0x00442511`) sends it RUN_AWAY, so it leaves Unload for Harvest with its
/// cargo instead of waiting on the rubble. The original Building wrapper
/// (`442230`) retains its pre-hit contacts across Destroy/Techno death effects;
/// its RUN_AWAY precedes DestructionEffects/UnInit and clears even an unrelated
/// pending entry (`4425AA`) after the receiver returns.
#[test]
fn a_refinery_destroyed_mid_unload_hands_the_miner_to_harvest() {
    use crate::rules::ini_parser::IniFile;
    use crate::sim::combat::{
        EntityDamageEvent, RAD_NO_ATTACKER, ReceiverCallFlags, world_receiver,
    };
    use crate::sim::docking::building_dock;
    use crate::sim::world::lifecycle::LifecycleTestEvent;

    let ini = IniFile::from_str(&format!(
        "{}\n[Clear]\nFoot=100%\nTrack=100%\nWheel=100%\nBuildable=yes\n\
         [Warheads]\n0=C4\n[C4]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
        super::refinery_dock_test_support::RULES,
    ));
    let ini = crate::rules::tiberium_type::with_tiberium_image_slots(&ini);
    let art = IniFile::from_str(
        "[GAREFN]\nFoundation=4x3\nQueueingCell=4,1\n\
         [GAREFX]\nFoundation=4x3\nQueueingCell=4,1\n[GAOREP]\nFoundation=2x2\n",
    );
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
    rules.install_art_data(crate::rules::art_data::ArtRegistry::from_ini(&art));
    let mut s = scene_with(&returning_input(), rules, &ini);
    run_until_unloading(&mut s);
    let refinery = s.refinery;
    building_dock::set_pending_entry(&mut s.sim.substrate.entities, s.miner, Some(s.other));
    assert_eq!(
        s.sim
            .substrate
            .entities
            .get(s.miner)
            .unwrap()
            .pending_entry(),
        Some(s.other),
    );
    let trace_start = s.sim.lifecycle_test_events_for_test().len();
    let warhead = s.sim.interner.intern("C4");
    let event = EntityDamageEvent::direct_receiver(
        refinery,
        2000,
        0,
        RAD_NO_ATTACKER,
        None,
        warhead,
        ReceiverCallFlags {
            ignore_defenses: true,
            arg6: true,
        },
    );
    world_receiver::commit_entities(
        &mut s.sim,
        &mut world_receiver::ReceiverRun::default(),
        &[event],
        None,
        &s.rules,
        Some(crate::sim::tiberium::test_support::overlay_registry()),
        &mut Vec::new(),
    );
    let after = sample(&s, s.miner);
    assert!(!after.unloading);
    assert!(!after.tethered);
    assert_eq!(after.contact, None);
    assert_eq!(after.ore, 40);
    assert_eq!(after.mission, MissionId::from_known(MissionType::Harvest));
    assert_eq!(
        s.sim
            .substrate
            .entities
            .get(s.miner)
            .unwrap()
            .pending_entry(),
        None,
        "NowDead clears pending500 even though it names another building",
    );
    let building = s.sim.substrate.entities.get(refinery).unwrap();
    assert!(!building.lifecycle.object_alive() && !building.lifecycle.cell_marked());
    let trace = &s.sim.lifecycle_test_events_for_test()[trace_start..];
    let expiry = trace
        .iter()
        .position(|event| {
            matches!(
                event,
                LifecycleTestEvent::UninitRemovalListenerVisited { expired_id, listener_id, .. }
                    if *expired_id == refinery && *listener_id == s.miner
            )
        })
        .expect("Destroy visits the miner before the Building wrapper resumes");
    let run_away = trace
        .iter()
        .position(|event| {
            matches!(
                event,
                LifecycleTestEvent::BuildingNowDeadRunAway { building_id, contact_id }
                    if *building_id == refinery && *contact_id == s.miner
            )
        })
        .expect("the saved pre-hit contact still receives RUN_AWAY");
    let uninit = trace
        .iter()
        .position(|event| {
            matches!(
                event,
                LifecycleTestEvent::UninitRemovalNotifyBoundary { stable_id, .. }
                    if *stable_id == refinery
            )
        })
        .expect("the concrete Building postlude reaches UnInit");
    assert!(expiry < run_away && run_away < uninit);
}
