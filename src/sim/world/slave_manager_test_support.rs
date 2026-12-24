//! Shared setup for independent simulation tests.

use super::harvest_field_test_support::{registry, row_scene_with};
use super::refinery_dock_test_support::{Scene, cell};
use crate::rules::ini_parser::IniFile;
use crate::sim::components::{DriveCoord, NavTargetRef};
use crate::sim::miner::{CargoBale, ResourceType};
use crate::sim::mission::authority::LiveReadyInputProvider;
use crate::sim::mission::authority::mission_queue_exact;
use crate::sim::mission::{MissionId, MissionType};
use crate::sim::rng::SimRng;
use crate::sim::slave_manager::{ManagerState, SlaveLink, SlaveNode, SlaveState};
use crate::sim::timer::CdTimer;
use crate::sim::world::{
    PlacementEvidence, RevealOutcome, RevealPosition, RevealRequest, UninitContext,
};

use crate::util::fixed_math::SimFixed;
use serde_json::Value;
use std::collections::BTreeMap;

/// The slave type and refinery the oracle builds: SLAV (Strength 125, the
/// row's Storage and HarvestRate, MovementZone Infantry, Walk) and a 2x2
/// building with no slaves of its own; the row's manager is installed after.
fn slave_rules(input: &Value) -> String {
    format!(
        "[InfantryTypes]\n0=SLAV\n\
         [SLAV]\nStrength=125\nStorage={}\nHarvestRate={}\nSpeed=4\nSlaved=yes\n\
         MovementZone=Infantry\nLocomotor={{4A582744-9839-11D1-B709-00A024DDAFD1}}\n\
         [YAREFN]\nStrength=2000\nEnslaves=SLAV\nSlavesNumber=0\n\
         SlaveRegenRate={}\nSlaveReloadRate={}\nDeployFacing=0\nUndeploysInto=SMIN\n\
         [SMIN]\nStrength=2000\nSpeed=3\nROT=5\nEnslaves=SLAV\nSlavesNumber=0\nDeploysInto=YAREFN\n\
         ResourceGatherer=yes\nResourceDestination=yes\nMovementZone=Crusher\n\
         Locomotor={{4A582741-9839-11D1-B709-00A024DDAFD1}}\n\
         [Area Guard]\nRate=.016\n\
         [Warheads]\n0=KILLWH\n[KILLWH]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
        input["slave_storage"].as_i64().unwrap_or(4),
        input["harvest_rate"].as_i64().unwrap_or(150),
        input["regen"].as_i64().unwrap_or(500),
        input["reload"].as_i64().unwrap_or(25),
    )
}

/// The Do_Action sequences the slave machine requests; any non-zero count.
/// Die1/Die2 are retail `[SlaveSequence]`'s, so a killed slave plays a death
/// (a death without frames revives at Health 1, `0x0051D70F`).
const SLAVE_SEQUENCE: &str = "[SlavSequence]\nReady=0,1,1\nGuard=0,1,1\nWalk=8,6,6\n\
    Shovel=56,4,4\nCarry=228,6,6\nCheer=100,8,0,E\nDie1=86,15,0\nDie2=101,15,0\n";

const YAREFN_NW: (u16, u16) = (12, 12);

fn mission(name: &str) -> MissionType {
    match name {
        "guard" => MissionType::Guard,
        "move" => MissionType::Move,
        "harvest" => MissionType::Harvest,
        "selling" => MissionType::Selling,
        "area_guard" => MissionType::AreaGuard,
        other => panic!("unmapped mission {other}"),
    }
}

/// The row's scene: the harvest_field world and ore, the refinery with the
/// row's mission, its manager and slaves, and the Scenario RNG seeded last.
pub(super) struct SlaveScene {
    pub(super) scene: Scene,
    pub(super) master: u64,
    /// The scene's YAREFN (the master unless a Slave Miner owns the manager).
    pub(super) refinery: u64,
    /// Oracle slave index -> Rust id.
    pub(super) slaves: BTreeMap<u64, u64>,
}

pub(super) fn row_scene(input: &Value) -> SlaveScene {
    row_scene_edited(input, |_, _| {})
}

/// [`row_scene`] on rules text that `edit` changes after the slave types are
/// added.
pub(super) fn row_scene_edited(
    input: &Value,
    edit: impl FnOnce(&mut String, &mut IniFile),
) -> SlaveScene {
    let mut input = input.clone();
    if input.get("ore").is_none() {
        input["ore"] = serde_json::json!([]);
    }
    // The oracle parks its War Miner at (2, 2); that cell is outside this
    // scene's playfield, so the miner Unlimbos on a free cell no row uses.
    input["miner_cell"] = serde_json::json!([26, 6]);
    // A Slave Miner row's owner is the oracle's Unit at (15, 15), which the
    // row strips of Harvester=; the Rust scene's War Miner stays a harvester
    // and the Slave Miner is an entity of its own.
    let unit_owner = input["owner"] == "unit";
    if let Some(fields) = input.as_object_mut() {
        fields.remove("harvester");
    }
    let mut scene = row_scene_with(&input, |text, art| {
        *text = text.replacen("2=GAOREP\n", "2=GAOREP\n3=YAREFN\n", 1);
        *text = text.replacen("1=MTNK\n", "1=MTNK\n2=SMIN\n", 1);
        text.push_str(&slave_rules(&input));
        if let Some(mult) = input["income_mult"].as_f64() {
            text.push_str(&format!(
                "[Countries]\n0=Americans\n[Americans]\nIncomeMult={mult}\n"
            ));
        }
        art.merge(&IniFile::from_str("[YAREFN]\nFoundation=2x2\n"));
        art.merge(&IniFile::from_str(&format!(
            "[SLAV]\nSequence=SlavSequence\n{SLAVE_SEQUENCE}"
        )));
        edit(text, art);
    });
    // The oracle's Rules+0x1780.. (ReadRange leptons), KickFrameDelay and
    // ApproachTargetResetMultiplier.
    let ranges = input["slave_ranges"]
        .as_array()
        .map_or(vec![8, 14, 48, 3], |r| {
            r.iter().map(|v| v.as_i64().unwrap() as i32).collect()
        });
    let general = &mut scene.rules.general;
    general.slave_miner_short_scan = ranges[0] * 256;
    general.slave_miner_slave_scan = ranges[1] * 256;
    general.slave_miner_long_scan = ranges[2] * 256;
    general.slave_miner_scan_correction = ranges[3] * 256;
    general.slave_miner_kick_frame_delay = input["kick_delay"].as_i64().unwrap_or(150) as i32;
    general.approach_target_reset_multiplier = input["approach_reset"].as_i64().unwrap_or(1) as i32;
    let rules = &scene.rules;
    let sim = &mut scene.sim;
    let frame = sim.session.binary_frame();
    let refinery = sim
        .spawn_object("YAREFN", "Americans", YAREFN_NW.0, YAREFN_NW.1, 0, rules)
        .expect("slave refinery");
    let master = if unit_owner {
        // The oracle's Slave Miner holds the manager; its fixture refinery
        // holds none (`+0x2D8` = 0), so it takes no manager turns.
        sim.substrate.remove_slave_manager(refinery);
        // Facing north, YAREFN's DeployFacing, so UnitClass::Deploy converts.
        let smin = sim
            .spawn_object_with_overlay_registry("SMIN", "Americans", 15, 15, 0, rules, registry())
            .unwrap_or_else(|| panic!("slave miner for {}", input["name"]));
        let entity = sim.substrate.entities.get_mut(smin).unwrap();
        entity
            .seldom
            .mcv_deploy_pending
            .set_for_test(input["deploy_pending"] == true);
        if let Some((nx, ny)) = input.get("owner_nav").map(cell) {
            entity
                .navigation
                .set_nav_com_for_test(Some(NavTargetRef::cell(nx, ny)));
        }
        smin
    } else {
        refinery
    };
    // A refused UnitClass::Deploy is a structure on the deploy footprint.
    if input["deploys"] == serde_json::json!([0]) {
        sim.spawn_object("GAOREP", "Americans", 16, 16, 0, rules)
            .expect("footprint blocker");
    }
    // Supply the original body state and mission through their owners.
    // Construction and BState0 are distinct inputs to the manager.
    let owner_mission = input["owner_mission"].as_str().unwrap_or("guard");
    if owner_mission == "construction" || input["bstate"].as_i64() == Some(0) {
        sim.substrate.entities.install_building_up_for_test(
            master,
            crate::sim::components::BuildingUp::completing_in_ticks(30, 0),
            0,
        );
    }
    let owner_mission = match owner_mission {
        "construction" => MissionType::Construction,
        other => mission(other),
    };
    // The MissionClass start frame (`+0xC0`) the row supplies.
    let started = (i64::from(frame) + input["mission_start"].as_i64().unwrap_or(0)) as u32;
    sim.substrate
        .mission_assign_exact(master, MissionId::from_known(owner_mission), started)
        .unwrap();
    let mut slaves = BTreeMap::new();
    let mut nodes = Vec::new();
    for (index, node) in input["nodes"].as_array().into_iter().flatten().enumerate() {
        let slave = (node["slave"] != false).then(|| {
            let id = place_slave(sim, rules, node, master);
            slaves.insert(index as u64, id);
            id
        });
        let timer = node["timer"].as_array().map_or((0, 0), |t| {
            (t[0].as_i64().unwrap() as i32, t[1].as_i64().unwrap() as i32)
        });
        nodes.push(SlaveNode::for_test(
            slave,
            slave_state(node["state"].as_u64().unwrap()),
            CdTimer::from_raw(frame as i32 + timer.0, timer.1),
        ));
    }
    let manager_state = manager_state(input["manager_state"].as_u64().unwrap_or(5));
    let manager_frame = match input["manager_frame_ago"].as_i64() {
        Some(ago) => (i64::from(frame) - ago) as i32,
        None => input["manager_frame"].as_i64().unwrap_or(0) as i32,
    };
    sim.substrate
        .update_slave_manager(master, |manager| {
            manager.set_for_test(
                manager_state,
                manager_frame,
                nodes,
                CdTimer::started(frame as i32, 10),
            );
        })
        .expect("Enslaves= builds the manager");
    sim.scenario_rng = SimRng::new(input["seed"].as_u64().unwrap_or(1));
    SlaveScene {
        scene,
        master,
        refinery,
        slaves,
    }
}

/// One oracle slave: constructed, then revealed at its cell's centre unless
/// it waits in limbo, with the row's missions, NavCom, Doing, Strength and
/// Storage, and the refinery as its SlaveOwner.
fn place_slave(
    sim: &mut crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    node: &Value,
    master: u64,
) -> u64 {
    let frame = sim.session.binary_frame();
    let (x, y) = node.get("cell").map_or((15, 15), cell);
    let id = sim
        .construct_object_limbo_at_height(
            "SLAV",
            "Americans",
            x,
            y,
            0,
            0,
            rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .expect("slave");
    // make_slave supplies Object+9C's full XYZ after construction, including
    // held slaves. The constructor's zero Location is a separate input.
    {
        let entity = sim.substrate.entities.get_mut(id).unwrap();
        entity.position.put_location(DriveCoord {
            x: i32::from(x) * 256 + 128,
            y: i32::from(y) * 256 + 128,
            z: 0,
        });
    }
    if node["limbo"] != true {
        let outcome = sim.try_reveal_entity_with_context(
            id,
            RevealRequest {
                position: RevealPosition::new(
                    x,
                    y,
                    0,
                    None,
                    SimFixed::from_num(128),
                    SimFixed::from_num(128),
                ),
                placement: PlacementEvidence::MarkSucceeded,
                logic_eligible: true,
            },
            UninitContext::new(rules),
        );
        assert!(
            matches!(outcome, RevealOutcome::Revealed { .. }),
            "slave reveal at ({x}, {y})"
        );
    }
    let current = mission(node["mission"].as_str().unwrap_or("guard"));
    sim.substrate
        .mission_assign_exact(id, MissionId::from_known(current), frame)
        .unwrap();
    if let Some(queued) = node["queued"].as_str() {
        mission_queue_exact(
            &sim.substrate.occupancy,
            &mut sim.substrate.entities,
            &sim.interner,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            sim.session.binary_frame(),
            id,
            MissionId::from_known(mission(queued)),
            0,
            frame,
            &LiveReadyInputProvider { rules },
        )
        .unwrap();
    }
    let entity = sim.substrate.entities.get_mut(id).unwrap();
    // The oracle writes the row's health to both Strength and EstimatedHealth.
    let health = node["health"].as_i64().unwrap_or(125) as i32;
    entity.health.set_for_test(health);
    if let Some(doing) = node["doing"].as_i64() {
        entity
            .mission_leaf
            .set_infantry_doing_verified(doing as i32)
            .unwrap();
    }
    if let Some((nx, ny)) = node.get("nav").map(cell) {
        entity
            .navigation
            .set_nav_com_for_test(Some(NavTargetRef::cell(nx, ny)));
    }
    let storage = node["storage"].as_array();
    let mut cargo = Vec::new();
    for (slot, kind, value) in [(0, ResourceType::Ore, 25), (1, ResourceType::Gem, 50)] {
        let count = storage.map_or(0, |s| s[slot].as_f64().unwrap() as usize);
        for _ in 0..count {
            cargo.push(CargoBale {
                tiberium_type: crate::rules::tiberium_type::TiberiumTypeId(slot as u8),
                resource_type: kind,
                value,
            });
        }
    }
    *entity.seldom.slave = SlaveLink::for_test(Some(master), cargo);
    sim.substrate
        .entities
        .estimated_health_mut_for_test(id)
        .unwrap()
        .reset(health);
    id
}

fn slave_state(raw: u64) -> SlaveState {
    [
        SlaveState::Ready,
        SlaveState::Scanning,
        SlaveState::Moving,
        SlaveState::Harvesting,
        SlaveState::Returning,
        SlaveState::Reloading,
        SlaveState::Dead,
    ][raw as usize]
}

fn manager_state(raw: u64) -> ManagerState {
    [
        ManagerState::Ready,
        ManagerState::Scanning,
        ManagerState::Travelling,
        ManagerState::Deploying,
        ManagerState::Deployed,
        ManagerState::Working,
        ManagerState::PackingUp,
    ][raw as usize]
}
