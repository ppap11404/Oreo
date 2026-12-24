//! Shared setup for independent simulation tests.

use super::refinery_dock_test_support::{RULES, Scene, cell};
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::components::{DriveCoord, NavTargetRef};
use crate::sim::movement::teleport_movement::{TeleportPhase, TeleportState};
use serde_json::Value;

pub(super) const CMIN: &str = "[CMIN]\nStrength=400\nSpeed=4\nROT=5\nHarvester=yes\nTeleporter=yes\n\
    Dock=GAREFN\nStorage=20\nMovementZone=Crusher\nUnloadingClass=CMON\n\
    ChronoInSound=CminIn\nChronoOutSound=CminOut\n\
    Locomotor={4A582747-9839-11D1-B709-00A024DDAFD1}\n\
    [CMON]\nStrength=400\nSpeed=4\nLocomotor={4A582747-9839-11D1-B709-00A024DDAFD1}\n\
    [CTNK]\nStrength=400\nSpeed=4\nROT=5\nTeleporter=yes\n\
    ChronoInSound=CminIn\nChronoOutSound=CminOut\n\
    Locomotor={4A582747-9839-11D1-B709-00A024DDAFD1}\n";

/// The War scene's rules with the fixture's Chrono Miner, its non-harvester
/// twin and the retail chrono `[General]` values.
pub(super) fn cmin_rules(input: &Value) -> (RuleSet, IniFile) {
    let general = format!(
        "[General]\nChronoDelay=60\nChronoDistanceFactor=48\nChronoTrigger=yes\n\
         ChronoMinimumDelay=16\nChronoRangeMinimum={}\nWarpOut=WARPOUT\n",
        input["range_minimum"].as_i64().unwrap_or(0)
    );
    let mut text = RULES
        .replacen("1=MTNK\n", "1=MTNK\n2=CMIN\n3=CTNK\n", 1)
        .replace("ChronoHarvTooFarDistance=50", "ChronoHarvTooFarDistance=10")
        .replacen("[General]\n", &general, 1);
    text.push_str(CMIN);
    // A supplied Find_Nearby_Passable_Cell miss is ground no wheel can cross.
    let wheel = if input["passable"] == serde_json::json!([null]) {
        0
    } else {
        100
    };
    for land in crate::rules::terrain_rules::LandType::ALL.iter().take(9) {
        text.push_str(&format!(
            "[{}]\nFoot=100%\nTrack=100%\nWheel={wheel}%\nBuildable=yes\n",
            land.section_name()
        ));
    }
    let ini = crate::rules::tiberium_type::with_tiberium_image_slots(&IniFile::from_str(&text));
    let art_ini = IniFile::from_str(
        "[GAREFN]\nFoundation=4x3\nQueueingCell=4,1\n[GAREFX]\nFoundation=4x3\nQueueingCell=4,1\n\
         [GAOREP]\nFoundation=2x2\n\
         [WARPOUT]\nFlat=yes\nTranslucent=yes\nRate=120\n",
    );
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art_ini).unwrap();
    let mut art = crate::rules::art_data::ArtRegistry::from_ini(&art_ini);
    art.bind_anim_frame_count_for_test("WARPOUT", 13);
    rules.install_art_data(art);
    (rules, ini)
}

/// Move `id` into `to`'s cell list at the cell centre (Unlimbo refuses the
/// refinery's foundation cells).
fn place(s: &mut Scene, id: u64, to: (u16, u16)) {
    let entity = s.sim.substrate.entities.get_mut(id).unwrap();
    let from = (entity.position.rx(), entity.position.ry());
    entity.position.set_rx_for_test(to.0);
    entity.position.set_ry_for_test(to.1);
    let layer = s
        .sim
        .substrate
        .occupancy
        .listed_layer(from.0, from.1, id)
        .unwrap();
    s.sim.substrate.occupancy.move_entity(
        from.0,
        from.1,
        to.0,
        to.1,
        id,
        layer,
        None,
        crate::sim::occupancy::CellListInsertion::PrependNonBuilding,
    );
}

fn coord(v: &Value) -> DriveCoord {
    DriveCoord {
        x: v[0].as_i64().unwrap() as i32,
        y: v[1].as_i64().unwrap() as i32,
        z: v[2].as_i64().unwrap() as i32,
    }
}

/// The War scene's input for a CMIN row: the Chrono Miner (or its
/// non-harvester twin) as the miner, and no NavCom yet (`dress_cmin` writes
/// it raw, as the oracle writes +0x5A4).
pub(super) fn cmin_base_input(input: &Value) -> Value {
    let mut base = input.clone();
    let fields = base.as_object_mut().unwrap();
    fields.remove("nav");
    let miner_type = if input["harvester"] == false {
        "CTNK"
    } else {
        "CMIN"
    };
    fields.insert("miner_type".into(), miner_type.into());
    base
}

pub(super) fn dress_cmin(s: &mut Scene, input: &Value) {
    let frame = s.sim.session.binary_frame();
    // The occupy bit 0x20 the oracle writes on its reserved cells (+0x124).
    for reserved in input["reserved"].as_array().into_iter().flatten() {
        let (x, y) = cell(reserved);
        s.sim.substrate.raw_cell_occupation.mark_ground(x, y, 0x20);
    }
    if input["pad_unit"] == true {
        // A second Unit listed first in the pad cell (Get_Unit finds it).
        let tank = s
            .sim
            .spawn_object("MTNK", "Americans", 20, 4, 0, &s.rules)
            .expect("pad unit");
        place(s, tank, (9, 10));
    }
    if let Some(exact) = input.get("miner_coord") {
        let exact = coord(exact);
        let miner = s.miner;
        place(s, miner, ((exact.x >> 8) as u16, (exact.y >> 8) as u16));
        let position = &mut s.sim.substrate.entities.get_mut(miner).unwrap().position;
        position.set_sub_x_for_test(crate::util::fixed_math::SimFixed::from_num(exact.x & 0xFF));
        position.set_sub_y_for_test(crate::util::fixed_math::SimFixed::from_num(exact.y & 0xFF));
    }
    let nav = input.get("nav").filter(|n| !n.is_null()).map(cell);
    let terrain = s.sim.map.resolved_terrain.clone();
    let entity = s.sim.substrate.entities.get_mut(s.miner).unwrap();
    if input["loco"] == "drive_piggy" {
        assert!(crate::sim::movement::locomotor_owner::begin_drive_for_teleporter(entity, frame));
        if input["moving"] == true {
            let current = crate::sim::movement::ground_pose::position_world_coord(&entity.position);
            let drive = entity.locomotor.as_mut().unwrap();
            assert!(drive.ensure_installed_track_state());
            assert!(drive.store_track_head(
                crate::sim::movement::track_process::TrackFamily::Drive,
                Some(current)
            ));
            assert!(drive.store_track_destination(
                crate::sim::movement::track_process::TrackFamily::Drive,
                nav.map(|(x, y)| {
                    crate::sim::movement::target_cell_coord(
                        x,
                        y,
                        terrain
                            .as_ref()
                            .map(crate::map::resolved_terrain::NativeCellQuery::canonical)
                            .as_ref(),
                    )
                })
            ));
        }
    }
    entity
        .navigation
        .set_nav_com_for_test(nav.map(|(x, y)| NavTargetRef::cell(x, y)));
    entity
        .seldom
        .setter_force_reassign
        .set_for_test(input["force_reassign"] == true);
    entity
        .lift
        .set_swap_active_for_test(input["swap_6ad"] == true);
    if input["locked"] == true {
        entity
            .parasite
            .set_paralysis_for_test(crate::sim::timer::CdTimer::started(frame as i32, 30));
    }
    if input["warp_out"] == true {
        entity.set_temporal_for_test(crate::sim::temporal::TemporalState::warped_by_for_test(
            s.other,
        ));
    }
    if input["latch_27c"] == true {
        // Techno+0x27C, which only the Chronosphere's warp writes in VERA:
        // its payload on the active Teleport.
        let owner = entity.owner();
        entity
            .seldom
            .drop_credit
            .set_warped_by_house_for_test(Some(owner));
        entity
            .locomotor
            .as_mut()
            .and_then(|locomotor| locomotor.teleport_runtime_mut())
            .expect("latched miner on its Teleport")
            .arm_chrono(crate::sim::movement::teleport_movement::ChronoWarp::new(
                DriveCoord { x: 0, y: 0, z: 0 },
                frame,
            ));
    }
    if input["warp_in"] == true {
        entity.install_teleport_state_for_test(Some(TeleportState::for_test(
            TeleportPhase::ChronoDelay,
            10,
            10,
            30,
        )));
    }
    let id = entity.stable_id();
    if let Some(counter) = input["deploy_6d8"].as_i64() {
        s.sim
            .substrate
            .entities
            .unit_death_counter_mut_for_test(id)
            .unwrap()
            .set_for_test(counter as i32);
    }
}
