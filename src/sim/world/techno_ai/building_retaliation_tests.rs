//! Native evidence for [`super`]: `tools/spatial_oracle/building_retaliation.json`
//! replayed through [`Simulation::building_hit_response`], and sourced hits
//! through the production receiver (`combat::world_receiver::commit_entities`).

use crate::map::resolved_terrain::test_flat_ground_grid;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::world_receiver::{ReceiverRun, commit_entities};
use crate::sim::combat::{EntityDamageEvent, TargetKind};
use crate::sim::house_state::HouseState;
use crate::sim::mission::{MissionId, MissionType};
use crate::sim::rng::SimRng;
use crate::sim::world::sim_state_access::install_resolved_terrain_for_new_map;
use crate::sim::world::techno_ai::building_retaliation::building_c4_alarm;
use crate::sim::world::{SimSoundEvent, Simulation};

/// The oracle fixture's frame.
const FRAME: u32 = 200;
/// The building's cell; the source stands 3 cells east in range of `Gun`,
/// 10 out of it.
const BUILDING: (u16, u16) = (5, 5);

const OUT_OF_RANGE: (u16, u16) = (15, 5);

/// `DEF` as a turreted defence (`Turret=yes`, `ROT=10`), `SHACK` as a
/// turretless `Insignificant=` one, and the enemy `GUN` that hits them (a
/// building, which the bare test map can place).
fn production_rules(extra: &str) -> RuleSet {
    RuleSet::from_ini_with_fixed_art_for_test(&crate::sim::arena_fixture::clear_ground_ini(&format!(
        "[General]\nGuardAreaTargetingDelay=36\n[BuildingTypes]\n0=DEF\n1=SHACK\n2=GUN\n3=MINER\n\
         [DEF]\nStrength=1000\nArmor=concrete\nPrimary=Gun\nTurret=yes\nROT=10\n\
         [SHACK]\nStrength=1000\nArmor=concrete\nPrimary=Gun\nROT=10\n\
         Insignificant=yes\n\
         [GUN]\nStrength=1000\nArmor=concrete\nPrimary=Gun\n\
         [MINER]\nStrength=1000\nArmor=concrete\nUndeploysInto=GUN\n\
         ResourceGatherer=yes\n\
         [Gun]\nDamage=10\nROF=20\nRange=6\nProjectile=Shell\nWarhead=AP\n\
         [Shell]\nAG=yes\n\
         [AP]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n{extra}"
    )), &IniFile::from_str("[DEF]\nFoundation=2x2\n[SHACK]\nFoundation=2x2\n[GUN]\nFoundation=1x1\n[MINER]\nFoundation=2x2\n"))
    .unwrap()
}

/// A building of `kind` owned by `Americans` (human or not) and an enemy
/// `GUN` at `cell`, at the oracle's frame and Scenario seed 1.
fn production_fixture(
    rules: &RuleSet,
    kind: &str,
    human: bool,
    cell: (u16, u16),
) -> (Simulation, u64, u64) {
    let mut sim = Simulation::new();
    install_resolved_terrain_for_new_map(
        &mut sim.terrain_objects,
        &mut sim.houses,
        &mut sim.movement_pass_cache,
        &mut sim.map.resolved_terrain,
        &mut sim.map.shared_cell_dummy,
        &mut sim.map.real_cell_bridge_flags_0x1180,
        &mut sim.map.dynamic_terrain_cells,
        &mut sim.map.ice_cracks,
        test_flat_ground_grid(24),
    );
    crate::sim::arena_fixture::supply_native_map(&mut sim);
    for (house, human) in [("Americans", human), ("Russians", false)] {
        let id = sim.interner.intern(house);
        sim.houses
            .register(HouseState::new(id, 0, Some(id), human, 5000, 10));
    }
    let building = sim
        .spawn_object(kind, "Americans", BUILDING.0, BUILDING.1, 0, rules)
        .unwrap();
    let source = sim
        .spawn_object("GUN", "Russians", cell.0, cell.1, 0, rules)
        .unwrap();
    sim.session.set_binary_frame_for_test(FRAME);
    sim.scenario_rng = SimRng::new(1);
    (sim, building, source)
}

/// One `AP` hit of 10 on `building` from `source`, through the production
/// receiver; returns the number of newly submitted inline warnings.
fn hit(sim: &mut Simulation, rules: &RuleSet, building: u64, source: u64) -> usize {
    let sound_prefix = sim.sound_events.len();
    let house = sim.substrate.entities.get(source).unwrap().owner();
    let warhead = sim.interner.intern("AP");
    let event = EntityDamageEvent::area(building, 10, 0, source, Some(house), warhead);
    let mut pings = Vec::new();
    commit_entities(
        sim,
        &mut ReceiverRun::default(),
        &[event],
        None,
        rules,
        None,
        &mut pings,
    );
    assert!(pings.is_empty(), "building warnings are already submitted");
    sim.sound_events
        .iter()
        .skip(sound_prefix)
        .filter(|event| matches!(event, SimSoundEvent::UnderAttack { .. }))
        .count()
}

/// A 2x2 building that undeploys and gathers (the deployed Slave Miner)
/// pings on NotifyUnderAttack's ore-miner line (`0x004F9491..0x004F94A3`).
#[test]
fn a_deployed_slave_miner_pings_the_ore_miner_line() {
    let rules = production_rules("");
    let (mut sim, building, source) = production_fixture(&rules, "MINER", true, OUT_OF_RANGE);
    let house = sim.substrate.entities.get(source).unwrap().owner();
    let warhead = sim.interner.intern("AP");
    let event = EntityDamageEvent::area(building, 10, 0, source, Some(house), warhead);
    let mut pings = Vec::new();
    commit_entities(
        &mut sim,
        &mut ReceiverRun::default(),
        &[event],
        None,
        &rules,
        None,
        &mut pings,
    );
    assert!(pings.is_empty(), "building warning is already submitted");
    assert_eq!(
        sim.sound_events
            .iter()
            .filter_map(|event| match event {
                SimSoundEvent::UnderAttack { miner, .. } => Some(*miner),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [true]
    );
}

/// NPatch (NPExt item 81, #2939): a fatal C4 packet still warns the owner
/// even though the surviving-building hit response never runs.
#[test]
fn npatch_c4_demolition_alarm_reaches_the_owner() {
    let mut rules = production_rules("");
    rules.set_npatch_for_test(true);
    let (mut sim, building, _source) = production_fixture(&rules, "DEF", false, OUT_OF_RANGE);
    let mut effects = crate::sim::world::FrameEffects::default();
    building_c4_alarm(
        &sim.substrate.entities,
        &mut sim.substrate.call_follow_ups,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.fog,
        &sim.house_alliances,
        &mut sim.sound_events,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        &sim.super_weapons,
        building,
        &rules,
        &mut effects,
    );
    sim.apply_call_follow_ups(&rules, &mut effects);
    assert_eq!(
        sim.sound_events
            .iter()
            .filter(|event| matches!(event, SimSoundEvent::UnderAttack { .. }))
            .count(),
        1
    );
}

/// A computer's defence whose target has left its range drops it when that
/// target hits it: BuildingClass::SetTarget hands the base setter NULL
/// (`0x00443BFE`), whose same-target test then compares NULL, both in
/// ReceiveDamage's retaliation Override (`0x00702B41`) and in the block's
/// SetTarget (the `ai_target_out_of_range` row).
#[test]
fn a_computer_defence_drops_its_out_of_range_target_when_hit_by_it() {
    let rules = production_rules("");
    let (mut sim, building, source) = production_fixture(&rules, "DEF", false, OUT_OF_RANGE);
    sim.substrate
        .entities
        .get_mut(building)
        .unwrap()
        .attack_target
        .set_for_test(Some(TargetKind::Entity(source)));
    assert_eq!(hit(&mut sim, &rules, building, source), 1);
    let entity = sim.substrate.entities.get(building).unwrap();
    assert!(entity.attack_target.target().is_none());
    assert_eq!(
        entity.seldom.suspended_attack_target.target(),
        Some(TargetKind::Entity(source)),
        "the Override archived it"
    );
    assert_eq!(
        entity.mission.current(),
        MissionId::from_known(MissionType::Attack)
    );
}
