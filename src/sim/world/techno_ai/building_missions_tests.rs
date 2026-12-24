//! Native evidence for [`super`]: `tools/spatial_oracle/building_guard_attack.json`
//! replayed through the Rust handlers and, for its cadence rows, through the
//! production frame; the retail inputs that keep the module's dormant arms
//! dormant; and retail Dustbowl runs of a Pillbox and a Sentry Gun through
//! the production frame (ignored: they need the retail install).

use std::collections::BTreeSet;

use super::*;
use crate::map::resolved_terrain::test_flat_ground_grid;
use crate::sim::combat::TargetKind;
use crate::sim::command::{Command, CommandEnvelope};
use crate::sim::game_entity::GameEntity;
use crate::sim::mission::MissionDispatchTimer;
use crate::sim::mission::state::MissionTestFixture;
use crate::sim::world::sim_construction::resolve_type_handles;
use crate::sim::world::sim_state_access::install_resolved_terrain_for_new_map;

#[path = "building_wall_target_tests.rs"]
mod wall_targets;

/// The oracle fixture's frame.
pub(super) const FRAME: u32 = 200;

/// The oracle's MissionControl rates (Guard `.030` and the row's AARate,
/// Sticky and Attack `.016`) and a building for each handler arm. `DEF`
/// cannot passive-acquire, so a cadence row's target comes only from its
/// events, as in the oracle; `SHED` is the unarmed enemy they aim at.
fn rules(guard_aa_rate: &str, rof: u32) -> RuleSet {
    rules_with_turret(guard_aa_rate, rof, false)
}

fn rules_with_turret(guard_aa_rate: &str, rof: u32, has_turret: bool) -> RuleSet {
    RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(&format!(
        "[Guard]\nRate=.030\nAARate={guard_aa_rate}\n\
         [Sticky]\nRate=.016\nAARate=.016\n\
         [Attack]\nRate=.016\nAARate=.016\n\
         [BuildingTypes]\n0=DEF\n1=TDEF\n2=EMPDEF\n3=AADEF\n4=PDEF\n5=HUT\n6=DEPOT\n\
         7=FACTORY\n8=SHED\n\
         [DEF]\nStrength=1000\nArmor=concrete\nFoundation=1x1\nPrimary=Gun\n\
         CanPassiveAquire=no\nTurret={has_turret}\n\
         [TDEF]\nImage=TDEFART\nStrength=1000\nArmor=concrete\nFoundation=1x1\nPrimary=Gun\n\
         Turret=yes\nROT=5\n\
         [EMPDEF]\nStrength=1000\nArmor=concrete\nFoundation=1x1\nPrimary=Gun\nEMPulseCannon=yes\n\
         [AADEF]\nStrength=1000\nArmor=concrete\nFoundation=1x1\nPrimary=Flak\n\
         [PDEF]\nStrength=1000\nArmor=concrete\nFoundation=1x1\nPrimary=Gun\nPowered=yes\n\
         Power=-50\n\
         [HUT]\nStrength=1000\nArmor=wood\nFoundation=2x2\nHasStupidGuardMode=no\n\
         [DEPOT]\nStrength=1000\nArmor=wood\nFoundation=2x2\nUnitRepair=yes\n\
         HasStupidGuardMode=no\n\
         [FACTORY]\nStrength=1000\nArmor=wood\nFoundation=2x2\nWeaponsFactory=yes\n\
         HasStupidGuardMode=no\n\
         [SHED]\nStrength=1000\nArmor=wood\nFoundation=1x1\n\
         [Gun]\nDamage=10\nROF={rof}\nRange=6\nProjectile=Shell\nWarhead=AP\n\
         [Flak]\nDamage=10\nROF={rof}\nRange=6\nProjectile=FlakShell\nWarhead=AP\n\
         [Shell]\nAG=yes\n\
         [FlakShell]\nAA=yes\nAG=no\n\
         [AP]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n"
    )))
    .unwrap()
}

/// A building of `kind` at (5, 5) and an enemy `SHED` at `target_cell`, on a
/// flat map, at the oracle's frame.
pub(super) fn fixture(
    rules: &RuleSet,
    kind: &str,
    target_cell: (u16, u16),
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
        test_flat_ground_grid(16),
    );
    crate::sim::arena_fixture::supply_native_map(&mut sim);
    let building = sim.spawn_object(kind, "Americans", 5, 5, 0, rules).unwrap();
    let target = sim
        .spawn_object("SHED", "Russians", target_cell.0, target_cell.1, 0, rules)
        .unwrap();
    sim.session.set_binary_frame_for_test(FRAME);
    (sim, building, target)
}

/// The row's mission (+0xAC) and status (+0xBC), with the oracle's start
/// frame, timer and a clear `+0x6DD`.
fn set_mission(sim: &mut Simulation, id: u64, mission: MissionId, status: u32) {
    let entity = sim.substrate.entities.get_mut(id).unwrap();
    entity.mission.apply_test_fixture(MissionTestFixture {
        current: mission,
        suspended: MissionId::NONE,
        queued: MissionId::NONE,
        movement_bypass_latch: 0,
        handler_state: status,
        mission_start_frame: FRAME,
        ai_counter: 0,
        dispatch_timer: MissionDispatchTimer::from_raw(FRAME as i32, 0),
    });
    entity.mission_leaf.set_building_ready_latch(0);
}

pub(super) fn aim_at(sim: &mut Simulation, id: u64, target: u64) {
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .attack_target
        .set_for_test(Some(TargetKind::Entity(target)));
}

/// End of Update: a target out of range of SelectWeapon's weapon is dropped;
/// an aircraft only while it is low.
#[test]
fn the_update_tail_drops_a_target_out_of_range() {
    let rules = rules(".016", 20);
    let (mut sim, building, target) = fixture(&rules, "DEF", (15, 5));
    aim_at(&mut sim, building, target);
    range_drop(
        &sim.substrate.occupancy,
        &sim.substrate.entities,
        &sim.bombs,
        &mut sim.substrate.call_follow_ups,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.fog,
        &sim.house_alliances,
        &sim.active_wave_links,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        sim.map.overlay_grid.as_ref(),
        &sim.power_states,
        building,
        &rules,
    );
    sim.apply_call_follow_ups_for_test(&rules);
    assert!(
        sim.substrate
            .entities
            .get(building)
            .unwrap()
            .attack_target
            .target()
            .is_none()
    );

    let (mut sim, building, target) = fixture(&rules, "DEF", (8, 5));
    aim_at(&mut sim, building, target);
    range_drop(
        &sim.substrate.occupancy,
        &sim.substrate.entities,
        &sim.bombs,
        &mut sim.substrate.call_follow_ups,
        &sim.substrate.voxel_anims,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.fog,
        &sim.house_alliances,
        &sim.active_wave_links,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        sim.map.overlay_grid.as_ref(),
        &sim.power_states,
        building,
        &rules,
    );
    sim.apply_call_follow_ups_for_test(&rules);
    assert!(
        sim.substrate
            .entities
            .get(building)
            .unwrap()
            .attack_target
            .target()
            .is_some()
    );
}

/// The retail inputs the handlers read, through the production reader:
/// HasStupidGuardMode is cleared on these fourteen types; the unarmed ones
/// among them are the depots, the airfields, the Tank Bunker and the missile
/// silo, which take the unarmed status arm and have no turret, and none is a
/// WeaponsFactory (ClearBibArea dormant). No building sets `TickTank=`,
/// `Artillary=` or `SAM=`, and no armed one `SuperWeapon=`, so those arms are
/// dormant.
#[test]
fn retail_building_mission_inputs() {
    let Some((rules_ini, _)) = crate::rules::retail_ini_fixture::retail_rules_and_art() else {
        return;
    };
    let rules = RuleSet::from_ini(&rules_ini).unwrap();
    let buildings: Vec<&crate::rules::object_type::ObjectType> = rules
        .building_ids
        .iter()
        .filter_map(|id| rules.object(id))
        .collect();
    let entities = crate::sim::entity_store::EntityStore::new();
    let interner = crate::sim::intern::test_interner();
    let armed = |obj: &crate::rules::object_type::ObjectType| {
        let entity = GameEntity::test_default_of_category(
            1,
            &obj.id,
            "Americans",
            1,
            1,
            EntityCategory::Structure,
        );
        combat_weapon::is_armed(&entity, obj, &entities, &rules, &interner)
    };
    let cleared: BTreeSet<&str> = buildings
        .iter()
        .filter(|obj| !obj.has_stupid_guard_mode)
        .map(|obj| obj.id.as_str())
        .collect();
    assert_eq!(
        cleared,
        BTreeSet::from([
            "AMRADR", "ATESLA", "GAAIRC", "GADEPT", "GAPILL", "NADEPT", "NAFLAK", "NALASR",
            "NAMISL", "NASAM", "NATBNK", "TESLA", "YADEPT", "YAGGUN",
        ])
    );
    let unarmed: BTreeSet<&str> = buildings
        .iter()
        .filter(|obj| !obj.has_stupid_guard_mode && !armed(obj))
        .map(|obj| obj.id.as_str())
        .collect();
    assert_eq!(
        unarmed,
        BTreeSet::from([
            "AMRADR", "GAAIRC", "GADEPT", "NADEPT", "NAMISL", "NATBNK", "YADEPT"
        ])
    );
    // None has a turret, so UpdateAnimation's turret gate (`0x00451145..
    // 0x0045116F`) never withholds the ready byte from their idle body.
    for id in &unarmed {
        assert!(!rules.object(id).unwrap().has_turret, "{id}");
    }
    // A garrison's Unload (`0x0044D880`) ends in its plain Guard tail: no
    // retail `CanBeOccupied=` type takes the absorber, factory or gap arm.
    let garrisons: Vec<_> = buildings.iter().filter(|obj| obj.can_be_occupied).collect();
    assert!(!garrisons.is_empty());
    for obj in garrisons {
        assert!(
            !(obj.absorbs_passengers() || obj.weapons_factory || obj.gap_generator),
            "{}",
            obj.id
        );
    }
    for obj in &buildings {
        let id = obj.id.as_str();
        assert!(!(obj.weapons_factory && !obj.has_stupid_guard_mode), "{id}");
        assert!(!obj.tick_tank && !obj.artillary, "{id}");
        assert!(!(armed(obj) && obj.super_weapon.is_some()), "{id}");
        let sam = rules_ini.section_or_empty(id).read_bool("SAM", false);
        assert!(!sam, "{id}");
    }
}

/// Retail Dustbowl with a `kind` base defence of `owner` at the returned cell
/// and an `enemy` `mcv` five cells east of it, on open level ground from
/// `west` cells west to twenty cells east and one cell north and south, and a
/// power plant for each house twenty-four or more cells away. The MCV is
/// placed first, so the spot is one a vehicle's Unlimbo admits. Americans and
/// Russians are both human (no AI orders) and allied with the map's own
/// `Player` house, as in `combat::open_topped_fire_tests`.
/// Retail Dustbowl with the `Player`-allied human houses the fight fixtures
/// use (see `combat::open_topped_fire_tests`), each registered the way the
/// native House array holds one: a name FromName50C170 can read plus array
/// membership, so the snapshot401 admission (d11222e2c) accepts this state on
/// restore.
fn retail_dustbowl_scenario() -> crate::headless_scenario::HeadlessScenario {
    let dir = std::env::var("RA2_DIR")
        .ok()
        .filter(|path| !path.trim().is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            crate::test_fixture::game_config()
                .expect("set RA2_DIR or provide config.toml for this ignored test")
                .paths
                .ra2_dir
        });
    let mut scenario =
        crate::headless_scenario::load(&dir, "Dustbowl.mmx", 0x00C0_FFEE).expect("Dustbowl loads");
    let crate::sim::runtime::SimRuntime {
        simulation: sim, ..
    } = &mut scenario.runtime;
    for (name, side) in [("Americans", 0), ("Russians", 1)] {
        let house = sim.interner.intern(name);
        sim.houses.get_or_register_for_test(house, || {
            let mut state =
                crate::sim::house_state::HouseState::new(house, side, None, true, 10_000, 10);
            state.initialize_scenario_name(name);
            state
        });
    }
    scenario
}

pub(super) fn retail_dustbowl_defence(
    kind: &str,
    owner: &str,
    enemy: &str,
    mcv: &str,
    west: u16,
) -> (
    crate::headless_scenario::HeadlessScenario,
    u64,
    u64,
    (u16, u16),
) {
    let mut scenario = retail_dustbowl_scenario();
    let crate::sim::runtime::SimRuntime {
        simulation: sim,
        resources,
    } = &mut scenario.runtime;
    let rules = &resources.rules;
    let (defence, truck, x, y) = (40..100_u16)
        .flat_map(|y| (40..100_u16).map(move |x| (x, y)))
        .find_map(|(x, y)| {
            let grid = sim.path_grid()?;
            let terrain = sim.map.resolved_terrain.as_ref()?;
            let level = terrain.cell(x, y)?.level;
            let open = (x - west..=x + 20).all(|cx| {
                (y - 1..=y + 1).all(|cy| {
                    // Dustbowl's ore fields sit on this open ground. A
                    // building's Unlimbo admission (Is_Clear_To_Build
                    // `0x0047C620`, through overlay_admits) refuses every
                    // overlay cell a wall tower or laser fence does not own,
                    // and a Foot receiver's +1AC needs the live overlay table
                    // for any overlay cell at all. The arena keeps to ground
                    // no overlay occupies so the defence, its supporters and
                    // the enemy MCV all stand on their requested cells.
                    terrain.cell(cx, cy).is_some_and(|cell| cell.level == level)
                        && grid.cell(cx, cy).is_some_and(|cell| cell.ground_walkable)
                        && sim
                            .map
                            .overlay_grid
                            .as_ref()
                            .is_some_and(|grid| grid.cell(cx, cy).overlay_id.is_none())
                })
            });
            if !open {
                return None;
            }
            let truck = sim.spawn_object_with_overlay_registry(
                mcv,
                enemy,
                x + 5,
                y,
                0,
                rules,
                resources.rules.overlay_registry(),
            )?;
            let defence = sim
                .spawn_object_with_overlay_registry(
                    kind,
                    owner,
                    x,
                    y,
                    0,
                    rules,
                    resources.rules.overlay_registry(),
                )
                .expect("the defence stands where the MCV does");
            Some((defence, truck, x, y))
        })
        .expect("open level ground for the fight");
    for (plant, house) in [("GAPOWR", "Americans"), ("NAPOWR", "Russians")] {
        (20..120_u16)
            .flat_map(|py| (20..120_u16).map(move |px| (px, py)))
            .filter(|&(px, py)| px.abs_diff(x).max(py.abs_diff(y)) >= 24)
            .find_map(|(px, py)| {
                sim.spawn_object_with_overlay_registry(
                    plant,
                    house,
                    px,
                    py,
                    0,
                    rules,
                    resources.rules.overlay_registry(),
                )
            })
            .unwrap_or_else(|| panic!("room for {plant}"));
    }
    for (house, ally) in [
        ("AMERICANS", "PLAYER"),
        ("PLAYER", "AMERICANS"),
        ("RUSSIANS", "PLAYER"),
        ("PLAYER", "RUSSIANS"),
    ] {
        sim.house_alliances_mut_for_test()
            .entry(house.to_string())
            .or_default()
            .insert(ally.to_string());
    }
    resolve_type_handles(&mut sim.interner, &mut sim.rule_handles, rules);
    (scenario, defence, truck, (x, y))
}

pub(super) fn retail_frame(
    scenario: &mut crate::headless_scenario::HeadlessScenario,
    orders: Vec<CommandEnvelope>,
) -> crate::sim::world::SimFrameOutput {
    scenario
        .runtime
        .advance_frame(
            &orders,
            crate::headless_scenario::SIM_TICK_MS,
            crate::sim::world::TickLane::Ordinary,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .expect("retail frame")
}

/// The 3-D lepton distance between two objects' coordinates.
pub(super) fn retail_distance(
    scenario: &crate::headless_scenario::HeadlessScenario,
    a: u64,
    b: u64,
) -> i32 {
    let entities = &scenario.sim().substrate.entities;
    let [a, b] = [a, b].map(|id| {
        let coord = crate::sim::movement::ground_pose::position_world_coord(
            &entities.get(id).expect("object lives").position,
        );
        [coord.x, coord.y, coord.z]
    });
    crate::util::native_x87::distance_3d_leptons(a, b)
}

/// A retail Tesla Coil (`[TESLA]`, art `[NATSLA]`: `IsAnimDelayedFire=yes`,
/// `DelayedFireDelay=28`)
/// through the production frame. Each OK of its Mission_Attack arms the
/// delayed shot and swaps the anims (`0x0044B630..0x0044B6C2`): the Active
/// anim's slot 3 empties and `SpecialAnim=NATSLA_B` plays in slot 10.
/// ProcessDelayedFire (`0x004503F0`) counts the 28 down from that same Update
/// and fires 27 frames after the arming.
#[test]
#[ignore = "requires a retail RA2/YR install (RA2_DIR or config.toml)"]
fn retail_dustbowl_tesla_coil_charges_before_each_shot() {
    let (mut scenario, coil, truck, _) =
        retail_dustbowl_defence("TESLA", "Russians", "Americans", "AMCV", 2);
    let slots = |scenario: &crate::headless_scenario::HeadlessScenario| {
        let sim = scenario.sim();
        let entity = sim.substrate.entities.get(coil).unwrap();
        let name = |slot: usize| {
            entity.building_art.anim_slots()[slot].map(|anim| {
                sim.interner
                    .resolve(sim.anim(anim).unwrap().type_id())
                    .to_string()
            })
        };
        (name(3), name(10))
    };
    let armed = |scenario: &crate::headless_scenario::HeadlessScenario| {
        let entity = scenario.sim().substrate.entities.get(coil).unwrap();
        entity.building.pending_building_fire.pending().is_some()
    };
    // The coil's drain reaches its House at Added_To_Game (`0x00502B48` ->
    // `0x0044E880` -> `0x005018C0`), the plant's output only at the House's
    // assessment (`0x004F844B`), which follows the frame's objects. The
    // coil's first Update is unpowered; the second one's operational edge
    // (`0x0043FB20`) restores the Active anim that Grand_Opening paused.
    retail_frame(&mut scenario, Vec::new());
    assert_eq!(
        slots(&scenario),
        (None, None),
        "unpowered on its first Update"
    );
    retail_frame(&mut scenario, Vec::new());
    assert_eq!(
        slots(&scenario),
        (Some("NATSLA_A".to_string()), None),
        "the idle anim plays before the first shot"
    );

    let (mut arms, mut shots) = (Vec::new(), Vec::new());
    for frame in 0..400_u32 {
        let was_armed = armed(&scenario);
        let output = retail_frame(&mut scenario, Vec::new());
        if !was_armed && armed(&scenario) {
            assert_eq!(
                slots(&scenario),
                (None, Some("NATSLA_B".to_string())),
                "the charge replaces the idle anim"
            );
            arms.push(frame);
        }
        for event in output
            .fire_events
            .iter()
            .filter(|event| event.attacker_id == coil)
        {
            assert_eq!(event.target, TargetKind::Entity(truck));
            shots.push(frame);
        }
        if shots.len() == 3 {
            break;
        }
    }
    println!("TESLA: armed at {arms:?}, shots at {shots:?}");
    assert_eq!(shots.len(), 3, "the coil acquires the MCV and fires");
    assert_eq!(arms.len(), 3);
    assert!(
        arms.iter().zip(&shots).all(|(arm, shot)| shot - arm == 27),
        "each shot 27 frames after its arming"
    );
}

/// The ore-field spawn admission gates the Dustbowl fixtures stand on, at the
/// exact cells issue #1114's trace pinned: (69,40) and (69,41) are
/// Tiberium-land tiles (`Foot=90%`, `Track=70%` retail) carrying an ore
/// overlay, while the open Rough ground east of the field at (76,40) carries
/// none.
///
/// - A building's Unlimbo refuses the ore cell even with the live overlay
///   table: `Is_Clear_To_Build @ 0x0047C620` (through `overlay_admits`)
///   admits an overlay cell only to a wall tower on its own wall or a laser
///   fence on ore. A defence standing on ore is refused natively too, which
///   is why the fight arena keeps to overlay-free ground.
/// - A Foot receiver's `+1AC` needs the live overlay table to resolve any
///   overlay cell at all, so the registry-less convenience boundary refuses
///   the ore cell (the documented boundary the bridge lifecycle evidence
///   spawns its Engineer around); through the live table the ore is no wall
///   or crate and the Tiberium land row admits infantry and vehicles.
#[test]
#[ignore = "requires a retail RA2/YR install (RA2_DIR or config.toml)"]
fn retail_dustbowl_ore_cell_spawn_admission_matches_native_gates() {
    let mut scenario = retail_dustbowl_scenario();
    let crate::sim::runtime::SimRuntime {
        simulation: sim,
        resources,
    } = &mut scenario.runtime;
    let rules = &resources.rules;
    let ore = sim
        .map
        .overlay_grid
        .as_ref()
        .expect("retail load resolves overlays");
    for (x, y) in [(69u16, 40u16), (69, 41)] {
        assert!(
            ore.cell(x, y).overlay_id.is_some(),
            "({x},{y}) carries the ore overlay the trace pinned"
        );
    }
    assert!(
        ore.cell(76, 40).overlay_id.is_none(),
        "the open ground east of the field carries no overlay"
    );

    // A defence refuses the ore cell through the live overlay table.
    assert!(
        sim.spawn_object_with_map_overlays("GAPILL", "Americans", 69, 40, 0, rules)
            .is_none(),
        "Is_Clear_To_Build refuses a building on an ore overlay"
    );

    // Through the live table the ore cell admits infantry and vehicles, and
    // the infantryman stands on his requested cell.
    let engineer = sim
        .spawn_object_with_map_overlays("E2", "Americans", 69, 40, 0, rules)
        .expect("ore admits infantry through the live overlay table");
    let placed = sim.substrate.entities.get(engineer).unwrap();
    assert_eq!((placed.position.rx(), placed.position.ry()), (69, 40));
    assert!(
        sim.spawn_object_with_map_overlays("SMCV", "Russians", 69, 41, 0, rules)
            .is_some(),
        "ore admits vehicles through the live overlay table"
    );

    // On the overlay-free ground both classes stand.
    assert!(
        sim.spawn_object_with_map_overlays("GAPILL", "Americans", 76, 40, 0, rules)
            .is_some(),
        "overlay-free Rough ground admits a building"
    );
}

/// Grand_Opening `0x00446662..0x004466CB` builds the rules `TurretAnim` in
/// slot 9 and aims it; UpdateAnimation's tail (`0x00451234..0x0045128C`) aims
/// it again every frame. The aim writes the `0x007F4890` frame of the heading
/// and a zero frame step.
#[test]
fn turret_building_opens_slot_9_and_holds_the_frame_of_its_heading() {
    let (mut sim, rules, id) =
        crate::sim::building_art::slot_test_fixture_with("Turret=yes\nTurretAnim=N\n");
    sim.grand_opening(id, false, true, &rules, None, &mut Default::default());
    let turret = sim.entities().get(id).unwrap().building_art.anim_slots()[9].unwrap();
    let held = |sim: &Simulation| {
        let runtime = sim.anim(turret).unwrap().runtime();
        (runtime.current_frame, runtime.frame_step)
    };
    // North is bucket 0, east bucket 8: table entries 28 and 20.
    assert_eq!(held(&sim), (28, 0));
    let frame = sim.session.binary_frame();
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .body_facing
        .snap(0x4000, frame);
    update_animation(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &sim.building_upgrade_art_names,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.fog,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &sim.houses,
        &mut sim.expiry_listeners,
        &mut sim.map,
        &mut sim.dirty_cells,
        &sim.power_states,
        &sim.super_weapons,
        &mut sim.alpha_shapes,
        id,
        &rules,
    );
    assert_eq!(held(&sim), (20, 0));
}
