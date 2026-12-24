//! Shared setup for independent simulation tests.

use super::lifecycle_tests::common_raw_terrain_cell;
use crate::map::resolved_terrain::ResolvedTerrainGrid;
use crate::rules::ini_parser::IniFile;
use crate::rules::locomotor_type::MovementZone;
use crate::rules::ruleset::RuleSet;
use crate::sim::bridge_state::BridgeRuntimeState;
use crate::sim::miner::CargoBale;
use crate::sim::mission::authority::LiveReadyInputProvider;
use crate::sim::mission::authority::mission_queue_exact;
use crate::sim::mission::{MissionId, MissionType};
use crate::sim::movement::FacingClass;
use crate::sim::overlay_grid::OverlayGrid;
use crate::sim::pathfinding::{PathGrid, zone_map::ZoneGrid};
use crate::sim::world::Simulation;
use crate::sim::world::sim_construction::intern_rule_type_ids;
use crate::sim::world::sim_construction::resolve_type_handles;
use crate::sim::world::sim_state_access::install_resolved_terrain_for_new_map;
use serde_json::Value;
use std::sync::Arc;

pub(super) const RULES: &str = "[VehicleTypes]\n0=HARV\n1=MTNK\n\
    [HARV]\nStrength=1000\nSpeed=4\nROT=5\nHarvester=yes\nDock=GAREFN\nStorage=40\n\
    MovementZone=Crusher\nUnloadingClass=HORV\n\
    Locomotor={4A582741-9839-11D1-B709-00A024DDAFD1}\n\
    [HORV]\nStrength=1000\nSpeed=4\nLocomotor={4A582741-9839-11D1-B709-00A024DDAFD1}\n\
    [MTNK]\nStrength=300\nSpeed=6\nLocomotor={4A582741-9839-11D1-B709-00A024DDAFD1}\n\
    [BuildingTypes]\n0=GAREFN\n1=GAREFX\n2=GAOREP\n\
    [GAREFN]\nStrength=900\nRefinery=yes\nDockUnload=yes\nNumberOfDocks=1\n\
    NumberImpassableRows=3\n\
    [GAREFX]\nStrength=900\nRefinery=yes\nNumberOfDocks=1\nNumberImpassableRows=3\n\
    [GAOREP]\nStrength=1000\nOrePurifier=yes\n\
    [Tiberiums]\n0=Riparius\n1=Cruentus\n2=Vinifera\n3=Aboreus\n\
    [Riparius]\nImage=1\nValue=25\n[Cruentus]\nImage=2\nValue=50\n\
    [Vinifera]\nImage=3\nValue=25\n[Aboreus]\nImage=4\nValue=25\n[General]\nHarvesterTooFarDistance=5\nChronoHarvTooFarDistance=50\n\
    PurifierBonus=.25\nAIVirtualPurifiers=4,2,0\n\
    [AudioVisual]\nConditionYellow=50%\n\
    [Guard]\nRate=.030\n[Enter]\nRate=.016\n[Harvest]\nRate=.016\n[Unload]\nRate=.016\n";

const NW: (u16, u16) = (6, 9);

const OTHER_NW: (u16, u16) = (20, 20);

pub(super) struct Scene {
    pub(super) sim: Simulation,
    pub(super) rules: RuleSet,
    pub(super) miner: u64,
    pub(super) refinery: u64,
    pub(super) other: u64,
}

impl Scene {
    pub(super) fn name(&self, id: u64) -> Value {
        match id {
            id if id == self.miner => "miner".into(),
            id if id == self.refinery => "refinery".into(),
            id if id == self.other => "other".into(),
            _ => Value::Null,
        }
    }

    pub(super) fn id(&self, name: &str) -> u64 {
        match name {
            "miner" => self.miner,
            "refinery" => self.refinery,
            "other" => self.other,
            other => panic!("unknown object {other}"),
        }
    }
}

pub(super) fn mission(name: &str) -> MissionType {
    match name {
        "guard" => MissionType::Guard,
        "enter" => MissionType::Enter,
        "harvest" => MissionType::Harvest,
        "return" => MissionType::Return,
        "unload" => MissionType::Unload,
        "selling" => MissionType::Selling,
        other => panic!("unmapped mission {other}"),
    }
}

pub(super) fn cell(v: &Value) -> (u16, u16) {
    (v[0].as_u64().unwrap() as u16, v[1].as_u64().unwrap() as u16)
}

/// The oracle's map: 33x33 clear cells with native zones, bounds and a
/// passable path grid.
fn world(rules: &RuleSet, ini: &IniFile) -> Simulation {
    world_with(rules, ini, |_| {})
}

/// [`world`] with `edit` applied to the cells before the path grid, zones
/// and bridge state are derived from them.
pub(super) fn world_with(
    rules: &RuleSet,
    ini: &IniFile,
    edit: impl FnOnce(&mut ResolvedTerrainGrid),
) -> Simulation {
    let mut terrain = ResolvedTerrainGrid::from_cells(
        33,
        33,
        (0..33)
            .flat_map(|y| (0..33).map(move |x| common_raw_terrain_cell(x, y, 0, false)))
            .collect(),
    );
    // The scenes' native map is Clear: the Recalc(-1) a Mark runs keeps it.
    crate::map::resolved_terrain::install_clear_test_catalog(&mut terrain, 0);
    let terrain_rules = crate::rules::terrain_rules::TerrainRules::from_ini(ini);
    let costs = terrain_rules
        .semantics_for_land_type(0)
        .unwrap()
        .speed_costs;
    for y in 0..33 {
        for x in 0..33 {
            let c = terrain.cell_mut_for_test(x, y).unwrap();
            c.speed_costs = costs;
            c.base_speed_costs = costs;
        }
    }
    edit(&mut terrain);
    // Map width 12: every cell the rows use (x + y > 12, y - x < 12) is
    // inside the playfield diamond.
    let bounds =
        crate::map::playfield::PlayfieldBounds::from_normalized_local_size(12, 0, 0, 32, 32);
    let bridges =
        BridgeRuntimeState::from_resolved_terrain_with_map_size(&terrain, true, 300, (32, 32));
    let path = PathGrid::from_resolved_terrain(&terrain);
    let zones = ZoneGrid::build_with_native_map_context(
        &path,
        &terrain,
        bridges.endpoint_records(),
        Some((32, 32)),
        Some(bounds),
    );
    assert!(zones.hierarchy_for(MovementZone::Normal).is_some());
    let mut sim = Simulation::with_seed(31);
    intern_rule_type_ids(&mut sim.interner, rules);
    resolve_type_handles(&mut sim.interner, &mut sim.rule_handles, rules);
    sim.playfield_bounds = Some(bounds);
    sim.playfield_size_height = Some(32);
    sim.session.set_map_width_for_test(33);
    sim.session.set_map_height_for_test(33);
    sim.map.overlay_grid = Some(OverlayGrid::new(33, 33));
    sim.map.bridge_state = Some(bridges);
    sim.map.zone_grid = Some(zones.into());
    sim.map.path_grid = Some(Arc::new(path));
    install_resolved_terrain_for_new_map(
        &mut sim.terrain_objects,
        &mut sim.houses,
        &mut sim.movement_pass_cache,
        &mut sim.map.resolved_terrain,
        &mut sim.map.shared_cell_dummy,
        &mut sim.map.real_cell_bridge_flags_0x1180,
        &mut sim.map.dynamic_terrain_cells,
        &mut sim.map.ice_cracks,
        terrain,
    );
    sim
}

pub(super) fn scene(input: &Value) -> Scene {
    let mut text = String::from(RULES);
    // The type flags the Per_Cell release rows vary.
    if input["harvester"] == false {
        text = text.replacen("Harvester=yes", "Harvester=no", 1);
    }
    if input["weeder"] == true {
        text = text.replacen("[HARV]\n", "[HARV]\nWeeder=yes\n", 1);
    }
    if input["refinery_flag"] == false {
        text = text.replacen(
            "Strength=900\nRefinery=yes\nDockUnload",
            "Strength=900\nDockUnload",
            1,
        );
    }
    if input["weeder_dock"] == true {
        text = text.replacen("[GAREFN]\n", "[GAREFN]\nWeeder=yes\n", 1);
    }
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
    if let Some(mult) = input["income_mult"].as_f64() {
        text.push_str(&format!(
            "[Countries]\n0=Americans\n[Americans]\nIncomeMult={mult}\n"
        ));
    }
    let ini = crate::rules::tiberium_type::with_tiberium_image_slots(&IniFile::from_str(&text));
    let art = IniFile::from_str(
        "[GAREFN]\nFoundation=4x3\nQueueingCell=4,1\n[GAREFX]\nFoundation=4x3\nQueueingCell=4,1\n[GAOREP]\nFoundation=2x2\n",
    );
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
    rules.install_art_data(crate::rules::art_data::ArtRegistry::from_ini(&art));
    scene_with(input, rules, &ini)
}

/// The scene on caller-built rules; `ini` supplies the land types.
pub(super) fn scene_with(input: &Value, rules: RuleSet, ini: &IniFile) -> Scene {
    let mut sim = world(&rules, ini);
    let owner = sim.interner.intern("Americans");
    let mut house = crate::sim::house_state::HouseState::new(owner, 0, None, true, 0, 10);
    house.set_is_human_for_test(input["human"].as_bool().unwrap_or(true));
    house.set_player_control_for_test(house.is_human());
    house.set_difficulty_for_test(match input["difficulty"].as_u64().unwrap_or(0) {
        0 => crate::sim::house_state::HouseDifficulty::Hard,
        1 => crate::sim::house_state::HouseDifficulty::Normal,
        _ => crate::sim::house_state::HouseDifficulty::Easy,
    });
    house
        .economy_mut()
        .set_credits_for_test(input["balance"].as_i64().unwrap_or(0) as i32);
    if input["income_mult"].is_number() {
        house.set_country_for_test(Some(owner));
    }
    sim.houses.register(house);
    sim.session.set_game_mode(
        crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(
            input["game_mode"].as_u64().unwrap_or(1) != 0,
        ),
    );
    sim.session
        .set_binary_frame_for_test(input["frame"].as_u64().unwrap_or(200) as u32);
    let dock_type = if input["dock_unload"] == false {
        "GAREFX"
    } else {
        "GAREFN"
    };
    let refinery = sim
        .spawn_object(dock_type, "Americans", NW.0, NW.1, 0, &rules)
        .expect("refinery");
    let other = sim
        .spawn_object("GAREFN", "Americans", OTHER_NW.0, OTHER_NW.1, 0, &rules)
        .expect("other refinery");
    for index in 0..input["purifiers"].as_u64().unwrap_or(0) {
        sim.spawn_object("GAOREP", "Americans", 22 + 3 * index as u16, 3, 0, &rules)
            .expect("purifier");
    }
    // Spawned on a free cell, then moved into the row's cell list: the pad is
    // a refinery foundation cell, which Unlimbo refuses, and a row's supplied
    // Find_Nearby_Passable_Cell answer may be the miner's own cell, which its
    // occupation bits would refuse. Its raw occupation stays on the spawn cell.
    // `unlimbo_at_cell` (production-frame visits) Unlimbos on the cell itself.
    let miner_type = input["miner_type"].as_str().unwrap_or("HARV");
    let (x, y) = input.get("miner_cell").map_or((10, 10), cell);
    let relocate = input["unlimbo_at_cell"] != true;
    let (spawn_x, spawn_y) = if relocate { (16, 16) } else { (x, y) };
    // These native controls begin with an admitted miner. Some supply a
    // subsequent FNPC miss by making every Wheel row impassable; permit only
    // the fixture's bootstrap placement, then restore the measured map.
    let spawn_speed_costs = {
        let cell = sim
            .map
            .resolved_terrain
            .as_mut()
            .unwrap()
            .cell_mut_for_test(spawn_x, spawn_y)
            .unwrap();
        let prior = cell.speed_costs;
        cell.speed_costs.wheel = Some(crate::util::native_x87::NativeF32Bits::ONE);
        prior
    };
    let miner = sim
        .spawn_object(miner_type, "Americans", spawn_x, spawn_y, 0, &rules)
        .expect("miner");
    sim.map
        .resolved_terrain
        .as_mut()
        .unwrap()
        .cell_mut_for_test(spawn_x, spawn_y)
        .unwrap()
        .speed_costs = spawn_speed_costs;
    if relocate {
        let entity = sim.substrate.entities.get_mut(miner).unwrap();
        entity.position.set_rx_for_test(x);
        entity.position.set_ry_for_test(y);
        let layer = sim
            .substrate
            .occupancy
            .listed_layer(spawn_x, spawn_y, miner)
            .unwrap();
        sim.substrate.occupancy.move_entity(
            spawn_x,
            spawn_y,
            x,
            y,
            miner,
            layer,
            None,
            crate::sim::occupancy::CellListInsertion::PrependNonBuilding,
        );
    }
    let scene = Scene {
        sim,
        rules,
        miner,
        refinery,
        other,
    };
    dress(scene, input)
}

/// Apply the row's prestate to the spawned objects.
fn dress(mut s: Scene, input: &Value) -> Scene {
    let frame = s.sim.session.binary_frame();
    let (miner, refinery, other) = (s.miner, s.refinery, s.other);
    // Missions, as the oracle writes +AC/+B4.
    let current = mission(input["mission"].as_str().unwrap_or("enter"));
    s.sim
        .substrate
        .mission_assign_exact(miner, MissionId::from_known(current), frame)
        .unwrap();
    if let Some(queued) = input["queued"].as_str() {
        mission_queue_exact(
            &s.sim.substrate.occupancy,
            &mut s.sim.substrate.entities,
            &s.sim.interner,
            &s.sim.houses,
            s.sim.map.resolved_terrain.as_ref(),
            s.sim.session.binary_frame(),
            miner,
            MissionId::from_known(mission(queued)),
            0,
            frame,
            &LiveReadyInputProvider {
                rules: crate::rules::ruleset::RuleSet::empty_for_test(),
            },
        )
        .unwrap();
    }
    let status = input["status"].as_u64().unwrap_or(0) as u32;
    let building_mission = mission(input["refinery_mission"].as_str().unwrap_or("guard"));
    s.sim
        .substrate
        .mission_assign_exact(refinery, MissionId::from_known(building_mission), frame)
        .unwrap();
    // Contacts: linked both ways unless the row names the holders.
    let linked = input["linked"].as_bool().unwrap_or(true);
    let (miner_contact, refinery_contact) = if linked {
        (Some(refinery), Some(miner))
    } else {
        (
            input["miner_contact"].as_str().map(|n| s.id(n)),
            input["refinery_contact"].as_str().map(|n| s.id(n)),
        )
    };
    let other_contact = input["other_contact"].as_str().map(|n| s.id(n));
    for (id, contact) in [
        (miner, miner_contact),
        (refinery, refinery_contact),
        (other, other_contact),
    ] {
        let entity = s.sim.substrate.entities.get_mut(id).unwrap();
        entity.seldom.radio_contacts.clear_all();
        if let Some(contact) = contact {
            entity.seldom.radio_contacts.set_slot(0, contact);
        }
    }
    // Refinery state.
    {
        let building = s.sim.substrate.entities.get_mut(refinery).unwrap();
        building
            .health
            .set_for_test(input["refinery_health"].as_i64().unwrap_or(900) as i32);
        if input["online"] == false {
            building.set_temporal_for_test(
                crate::sim::temporal::TemporalState::warped_by_for_test(other),
            );
        }
        if input["refinery_tether"] == true {
            building.seldom.tether.set_for_test(Some(miner));
        }
        // A live animation in the slot (the oracle's nonzero pointer); no
        // stock refinery art defines these, so the handles are placeholders.
        if input["production_anim"].as_u64().is_some_and(|a| a != 0) {
            building.building_art.anim_slots_mut_for_test()[8] = Some(u64::MAX - 8);
        }
        if input["special_anim"].as_u64().is_some_and(|a| a != 0) {
            building.building_art.anim_slots_mut_for_test()[10] = Some(u64::MAX - 10);
        }
    }
    if input["west_building"] == false {
        for y in NW.1..NW.1 + 3 {
            for x in NW.0..NW.0 + 4 {
                s.sim.substrate.occupancy.remove(x, y, refinery);
            }
        }
    }
    // Miner state.
    {
        let (entity, stage) = s.sim.substrate.entities.get_mut_with_stage(miner).unwrap();
        entity.mission.set_handler_state(status);
        if input["ready"]
            .as_array()
            .is_some_and(|r| r.first() == Some(&0.into()))
        {
            // The oracle answers Ready_To_Commence 0: a raised tracker byte
            // is a Unit readiness refusal with no other effect here.
            entity.mission_leaf.set_unit_tracker_byte_18(1);
        }
        if input["miner_tether"] == true {
            entity.seldom.tether.set_for_test(Some(refinery));
        }
        let raw = input["facing"].as_u64().unwrap_or(0xC000) as u16;
        let mut body = FacingClass::new(raw, 5);
        body.set(raw, frame);
        entity.body_facing = body;
        // refinery_dock.py supplies this paused state when `stage` is absent;
        // it is declared corpus input, separate from the native constructor.
        let raw_stage = input["stage"].as_array().map_or([0, -1, 0, 0], |stage| {
            [
                stage[0].as_i64().unwrap() as i32,
                stage[2].as_i64().unwrap() as i32,
                stage[3].as_i64().unwrap() as i32,
                stage[4].as_i64().unwrap() as i32,
            ]
        });
        *stage = crate::sim::stage::StageClass::from_native_fixture(
            raw_stage[0],
            0,
            crate::sim::timer::CdTimer::from_raw(raw_stage[1], raw_stage[2]),
            raw_stage[3],
            1,
        );
    }
    s.sim
        .substrate
        .entities
        .turret_rotation_latch_mut_for_test(miner)
        .unwrap()
        .set_for_test(input["turret_latch"] == true);
    s.sim.substrate.update_miner(miner, |miner_state| {
        miner_state.set_unload_active_for_test(input["unloading"] == true);
        if let Some(storage) = input["storage"].as_array() {
            miner_state.set_cargo_for_test(
                storage
                    .iter()
                    .enumerate()
                    .flat_map(|(slot, amount)| {
                        let tiberium_type = crate::rules::tiberium_type::TiberiumTypeId(slot as u8);
                        let ty = s.rules.tiberium_types.get(tiberium_type).unwrap();
                        std::iter::repeat_n(
                            CargoBale {
                                tiberium_type,
                                resource_type:
                                    crate::sim::tiberium::resource_type_for_tiberium_slot(ty.id),
                                value: ty.value as u16,
                            },
                            amount.as_f64().unwrap() as usize,
                        )
                    })
                    .collect(),
            );
        }
    });
    if let Some(nav) = input.get("nav").filter(|n| !n.is_null()) {
        let nav = cell(nav);
        assert!(s.sim.set_unit_destination(
            miner,
            crate::sim::components::NavTargetRef::cell(nav.0, nav.1),
            &s.rules,
            true,
            &mut crate::sim::world::FrameEffects::default()
        ));
        if input["moving"] != true {
            let entity = s.sim.substrate.entities.get_mut(miner).unwrap();
            crate::sim::movement::track_stop_moving(entity);
        }
    }
    s
}
