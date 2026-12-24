//! The class `Can_Enter_Cell` wall arm (Infantry `0x0051C17C..0x0051C223`,
//! Unit `0x0073F3D7..0x0073F51F`) reads the live overlay cell: the overlay
//! index `CellClass+0x44`, data `+0x11E` and wall owner `+0x50` that
//! `OverlayClass::Mark` (`0x005FC570`) and `CellClass::DestroyOverlay`
//! (`0x00480CB0`) write during play.

use super::*;

#[path = "wall_replacement_retail_tests.rs"]
mod replacement_retail_tests;
use crate::rules::ini_parser::IniFile;
use crate::sim::movement::ground_pose::foot_set_location_marked;
use crate::sim::movement::infantry_entry::InfantryEntryArgs;
use crate::sim::movement::locomotor::LocomotorState;
use crate::sim::movement::path_batch::batch_path_searches;
use crate::sim::overlay_grid::damage_wall_overlay_with_terrain;
use crate::sim::rng::SimRng;
use crate::sim::world::entry_test_fixture;
use crate::sim::world::sim_frame_upkeep::hash_state_every;
use crate::sim::world::sim_state_access::overlay_cell_mut_for_test;
use crate::sim::world::techno_ai::batch_target_scans;

/// Wall overlays `O2` (stone, `DamageLevels=3`) and `O3` (wooden), the wall
/// BuildingType `WALLB`, and movers armed with a `Wall=` or a `Wood=` warhead.
const RULES: &str = "[BuildingTypes]\n1=WALLB\n[WALLB]\nWall=yes\nFoundation=1x1\nStrength=300\n\
     [InfantryTypes]\n2=WALLI\n3=WOODI\n\
     [WALLI]\nSpeedType=Foot\nStrength=100\nPrimary=WALLGUN\n\
     Locomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\n\
     [WOODI]\nSpeedType=Foot\nStrength=100\nPrimary=WOODGUN\n\
     Locomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\n\
     [VehicleTypes]\n0=TRUCK\n1=WALLV\n2=WOODV\n\
     [TRUCK]\nSpeedType=Wheel\nStrength=100\n\
     Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\
     [WALLV]\nSpeedType=Wheel\nStrength=100\nPrimary=WALLGUN\n\
     Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\
     [WOODV]\nSpeedType=Wheel\nStrength=100\nPrimary=WOODGUN\n\
     Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\
     [WALLGUN]\nDamage=10\nROF=20\nRange=5\nProjectile=TESTPROJ\nWarhead=WALLWH\n\
     [WOODGUN]\nDamage=10\nROF=20\nRange=5\nProjectile=TESTPROJ\nWarhead=WOODWH\n\
     [TESTPROJ]\nAG=yes\n\
     [Warheads]\n2=WALLWH\n3=WOODWH\n\
     [WALLWH]\nWall=yes\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n\
     [WOODWH]\nWood=yes\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n\
     [O2]\nWall=yes\nStrength=300\n\
     [O3]\nWall=yes\nArmor=wood\nStrength=100\n";

const ENGINEER: u64 = 90;

const TRUCK: u64 = 91;

const WALLI: u64 = 92;

const WOODI: u64 = 93;

const WALLV: u64 = 94;

const WOODV: u64 = 95;

/// The entry fixture with every mover at (15, 15), owned by `Americans`;
/// ENGINEER and TRUCK are unarmed.
fn wall_fixture() -> (
    Simulation,
    RuleSet,
    crate::rules::overlay_types::OverlayTypeRegistry,
) {
    let (mut sim, rules, registry) = entry_test_fixture::fixture_with_rules_and_fixed_art(
        RULES,
        &IniFile::from_str("[WALLB]\nToOverlay=O2\n[O2]\nDamageLevels=3\n"),
    );
    let owner = sim.intern("Americans");
    for (id, name, category, kind) in [
        (
            ENGINEER,
            "ENGINEER",
            EntityCategory::Infantry,
            LocomotorKind::Walk,
        ),
        (TRUCK, "TRUCK", EntityCategory::Unit, LocomotorKind::Drive),
        (
            WALLI,
            "WALLI",
            EntityCategory::Infantry,
            LocomotorKind::Walk,
        ),
        (
            WOODI,
            "WOODI",
            EntityCategory::Infantry,
            LocomotorKind::Walk,
        ),
        (WALLV, "WALLV", EntityCategory::Unit, LocomotorKind::Drive),
        (WOODV, "WOODV", EntityCategory::Unit, LocomotorKind::Drive),
    ] {
        let mut mover = GameEntity::test_default(id, name, "Americans", 15, 15);
        mover.set_owner_for_test(owner);
        mover.set_type_ref_for_test(sim.intern(name));
        mover.set_category_for_test(category);
        mover.set_in_playfield(true);
        mover.locomotor = Some(LocomotorState::for_test_kind(kind));
        sim.substrate.entities.insert(mover);
    }
    (sim, rules, registry)
}

/// A wall as the map loader leaves it: the overlay cell and the bridge facts.
fn map_wall(sim: &mut Simulation, overlay: u8, data: u8) {
    sim.map
        .overlay_grid
        .as_mut()
        .unwrap()
        .place_overlay(16, 15, overlay, data);
    overlay_cell_mut_for_test(
        sim.map.resolved_terrain.as_ref(),
        &mut sim.map.overlay_grid,
        16,
        15,
    )
    .overlay_id = Some(overlay);
}

/// The class `Can_Enter_Cell` code of mover `id` for the wall cell (16, 15).
fn entry(sim: &Simulation, rules: &RuleSet, id: u64) -> Result<u8, String> {
    let cell = sim
        .map
        .resolved_terrain
        .as_ref()
        .unwrap()
        .native_cell_identity((16, 15));
    foot_can_enter(
        sim.playfield_bounds(),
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
        id,
        cell,
        InfantryEntryArgs::REPAIR,
        rules,
    )
}

#[test]
fn a_wall_built_in_play_refuses_a_mover_that_cannot_shoot_it() {
    let (mut sim, rules, registry) = wall_fixture();
    for id in [ENGINEER, TRUCK] {
        assert_eq!(entry(&sim, &rules, id), Ok(0));
    }
    assert!(
        sim.spawn_object_at_height_with_overlay_registry(
            "WALLB",
            "Americans",
            16,
            15,
            0,
            0,
            &rules,
            &registry,
        )
        .is_some()
    );
    // Unarmed: Infantry `0x0051C1EB`, Unit `0x0073F48F`.
    for id in [ENGINEER, TRUCK] {
        assert_eq!(entry(&sim, &rules, id), Ok(7), "{id}");
    }
}

#[test]
fn a_map_wall_destroyed_in_play_admits_movers_again() {
    let (mut sim, rules, registry) = wall_fixture();
    map_wall(&mut sim, 2, 0);
    for id in [ENGINEER, TRUCK] {
        assert_eq!(entry(&sim, &rules, id), Ok(7), "{id}");
    }
    let destroyed = damage_wall_overlay_with_terrain(
        sim.map.overlay_grid.as_mut().unwrap(),
        &registry,
        sim.map.resolved_terrain.as_mut(),
        16,
        15,
        -1,
        &mut SimRng::new(1),
    );
    assert_eq!(destroyed.destroyed_cells, vec![(16, 15)]);
    for id in [ENGINEER, TRUCK] {
        assert_eq!(entry(&sim, &rules, id), Ok(0), "{id}");
    }
}

#[test]
fn a_mover_that_can_shoot_a_wall_prices_it_by_its_owner() {
    let (mut sim, rules, _) = wall_fixture();
    map_wall(&mut sim, 2, 0);
    // Unowned: `Is_Ally_ByIndex` (`0x004F9A10`) rejects index -1.
    for id in [WALLI, WALLV] {
        assert_eq!(entry(&sim, &rules, id), Ok(5), "{id}");
    }
    let owner = sim.intern("Americans");
    sim.map
        .overlay_grid
        .as_mut()
        .unwrap()
        .set_wall_owner(16, 15, owner);
    for id in [WALLI, WALLV] {
        assert_eq!(entry(&sim, &rules, id), Ok(4), "{id}");
    }
    // A house that names the mover's House an ally: only the mover's own
    // Allies bits count.
    let other = sim.intern("Russians");
    sim.map
        .overlay_grid
        .as_mut()
        .unwrap()
        .set_wall_owner(16, 15, other);
    sim.house_alliances_mut_for_test()
        .entry("RUSSIANS".into())
        .or_default()
        .insert("AMERICANS".into());
    for id in [WALLI, WALLV] {
        assert_eq!(entry(&sim, &rules, id), Ok(5), "{id}");
    }
    sim.house_alliances_mut_for_test()
        .entry("AMERICANS".into())
        .or_default()
        .insert("RUSSIANS".into());
    for id in [WALLI, WALLV] {
        assert_eq!(entry(&sim, &rules, id), Ok(4), "{id}");
    }
}

#[test]
fn only_a_unit_takes_the_wood_route_against_a_wooden_wall() {
    let (mut sim, rules, _) = wall_fixture();
    map_wall(&mut sim, 3, 0);
    // Unit `0x0073F4B3..0x0073F4C4`: `Wood=` against `Armor=wood`.
    assert_eq!(entry(&sim, &rules, WOODV), Ok(5));
    // Infantry asks `0x00772AC0`, which tests `Wall=` alone.
    assert_eq!(entry(&sim, &rules, WOODI), Ok(7));
    map_wall(&mut sim, 2, 0);
    assert_eq!(entry(&sim, &rules, WOODV), Ok(7));
}

#[test]
fn infantry_ignores_a_wall_at_its_last_damage_stage() {
    let (mut sim, rules, _) = wall_fixture();
    // Damage stage 3 of `DamageLevels=3` (`0x0051C1C9..0x0051C1DC`).
    map_wall(&mut sim, 2, 0x30);
    for id in [WALLI, ENGINEER] {
        assert_eq!(entry(&sim, &rules, id), Ok(0), "{id}");
    }
    // The Unit arm has no such test.
    assert_eq!(entry(&sim, &rules, WALLV), Ok(5));
    map_wall(&mut sim, 2, 0x20);
    assert_eq!(entry(&sim, &rules, ENGINEER), Ok(7));
}

#[test]
fn the_land_row_refuses_after_the_wall_arm() {
    let (mut sim, rules, _) = wall_fixture();
    map_wall(&mut sim, 2, 0);
    assert_eq!(entry(&sim, &rules, WALLI), Ok(5));
    // The arm accumulates 5, then the ground row read after the object list
    // (Infantry `0x0051C750`) refuses whatever it accumulated.
    sim.map
        .resolved_terrain
        .as_mut()
        .unwrap()
        .cell_mut_for_test(16, 15)
        .unwrap()
        .speed_costs
        .foot = Some(crate::rules::terrain_rules::test_speed_percent(0));
    assert_eq!(entry(&sim, &rules, WALLI), Ok(7));
}

/// Unit739EC0's common tail calls Cell480CB0(-1) at73B056 before
/// object crush/Foot continuation. Supply only an arrival through the existing
/// marked-location owner; the separate normal Move capture reaches this same
/// authored fence without relocating the actor.
#[test]
#[ignore = "slow; CI runs it"]
fn retail_unit_per_cell_removes_authored_fence_before_returning() {
    use crate::sim::world::FrameEffects;

    /// The resolved cell's wall attributes, which Cell480CB0's destroy
    /// recalculates (`recalculate_runtime_cell`).
    type WallCell = (u8, u8, Option<u8>, bool);
    fn wall_cell(terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>) -> WallCell {
        let cell = terrain.and_then(|terrain| terrain.cell(43, 82)).unwrap();
        (
            cell.land_type,
            cell.zone_type,
            cell.overlay_zone_type,
            cell.overlay_blocks,
        )
    }
    struct CueBoundary {
        delivered: std::cell::Cell<usize>,
        crushed: std::cell::Cell<usize>,
        walled: std::cell::Cell<Option<WallCell>>,
    }
    impl crate::sim::world::SoundBoundary for CueBoundary {
        fn consume(
            &mut self,
            sim: crate::sim::world::ClientWorld<'_>,
            rules: &RuleSet,
            events: &[crate::sim::world::SimSoundEvent],
        ) {
            for event in &events[self.delivered.get()..] {
                if let crate::sim::world::SimSoundEvent::WallCrushed {
                    rx, ry, sound_id, ..
                } = event
                {
                    assert_eq!((*rx, *ry), (43, 82));
                    assert_eq!(sound_id.name_in(rules), "WallCrushBlack");
                    assert_eq!(
                        Some(wall_cell(sim.resolved_terrain())),
                        self.walled.get(),
                        "7509E0 playback boundary precedes Cell480CB0"
                    );
                    assert_eq!(
                        sim.entities()
                            .get(1376)
                            .unwrap()
                            .rocking
                            .as_ref()
                            .map_or(0, |r| r.native_bits()[3]),
                        0,
                        "recoil follows sound/damage"
                    );
                    self.crushed.set(self.crushed.get() + 1);
                }
            }
            self.delivered.set(events.len());
        }
        fn delivered(&self) -> usize {
            self.delivered.get()
        }
    }
    let mut cue = CueBoundary {
        delivered: std::cell::Cell::new(0),
        crushed: std::cell::Cell::new(0),
        walled: std::cell::Cell::new(None),
    };
    let Some((root, assets)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let profile = crate::test_fixture::json("tools/map_observation.authored-fence.example.json");
    let mut launch: crate::skirmish_launch::SkirmishLaunchSession =
        serde_json::from_value(profile["launch"].clone()).unwrap();
    let map = launch.selected_map_file.as_deref().unwrap().to_owned();
    let mut bytes = assets.get_ref(&map).unwrap().to_vec();
    bytes.extend_from_slice(b"\n[CAFNCB]\nCrushSound=Unknown\n");
    let directory = crate::map::source::test_support::TestDirectory::new("retained-fence-sound");
    directory.write("fence.map", &bytes);
    let map = directory
        .path()
        .join("fence.map")
        .to_string_lossy()
        .into_owned();
    launch.selected_map_file = Some(map.clone());
    let mut scene = crate::headless_scenario::load_session(
        &root,
        &map,
        profile["seed"].as_u64().unwrap() as u32,
        launch,
    )
    .unwrap();
    let rules = &scene.runtime.resources.rules;
    let registry = scene.runtime.resources.rules.overlay_registry();
    let sim = &mut scene.runtime.simulation;
    let id = 1376;
    let at = (43, 82);
    let wall = registry.id_for_name("CAFNCB").unwrap();
    let flags = registry.flags(wall).unwrap();
    assert!(flags.wall && flags.crushable);
    let object = rules.object("MTNK").unwrap();
    assert!(object.crusher && object.tilts_when_crushes);
    assert_eq!(
        sim.resolve(sim.entities().get(id).unwrap().type_ref()),
        "MTNK"
    );
    let position = {
        let cells = crate::map::resolved_terrain::NativeCellQuery::canonical(
            sim.map.resolved_terrain.as_ref().unwrap(),
        );
        crate::sim::movement::target_cell_coord(at.0, at.1, Some(&cells))
    };
    foot_set_location_marked(
        sim.playfield_bounds(),
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &sim.interner,
        &sim.session,
        &sim.fog,
        &mut sim.lifecycle_test_events,
        &mut sim.houses,
        &mut sim.map.zone_grid,
        &mut sim.map.path_grid,
        &sim.map.structure_navigation_cells,
        &mut sim.map.resolved_terrain,
        &mut sim.map.overlay_grid,
        &mut sim.power_states,
        &sim.trigger_runtime,
        id,
        position,
        rules,
        Some(registry),
    );
    assert_eq!(
        sim.map
            .overlay_grid
            .as_ref()
            .unwrap()
            .cell(at.0, at.1)
            .overlay_id,
        Some(wall)
    );
    let walled = wall_cell(sim.map.resolved_terrain.as_ref());
    cue.walled.set(Some(walled));
    sim.per_cell_process(
        id,
        crate::sim::movement::PerCellReason::Arrival,
        rules,
        Some(registry),
        &mut FrameEffects::for_sound(&mut cue),
    )
    .unwrap();
    assert_ne!(
        wall_cell(sim.map.resolved_terrain.as_ref()),
        walled,
        "the destroy rewrites the cell the cue read"
    );
    assert_eq!(
        cue.crushed.get(),
        1,
        "cue delivered synchronously through the existing owner"
    );
    assert_eq!(
        sim.map
            .overlay_grid
            .as_ref()
            .unwrap()
            .cell(at.0, at.1)
            .overlay_id,
        None,
        "native73B056 removal is visible when Per_Cell_Process returns, before the frame tail"
    );
}

/// Real command/path/paid-point/PerCell production path, using stock actors
/// and authored fences. Crossing a physical cell is distinct from PerCell;
/// no expected native frame number is inferred from this Rust observation.
#[test]
#[ignore = "slow; CI runs it"]
fn retail_mtnk_move_crushes_fences_through_per_cell_with_body_rocking() {
    use crate::sim::command::{Command, CommandEnvelope};
    use crate::sim::world::{FrameEffects, TickLane};
    let Some((root, _)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    if !crate::test_fixture::RECORDED_STOCK_START_IDS {
        return;
    }
    let profile = crate::test_fixture::json("tools/map_observation.fence-driveover.example.json");
    let launch: crate::skirmish_launch::SkirmishLaunchSession =
        serde_json::from_value(profile["launch"].clone()).unwrap();
    let map = launch.selected_map_file.clone().unwrap();
    let mut scene = crate::headless_scenario::load_session(
        &root,
        &map,
        profile["seed"].as_u64().unwrap() as u32,
        launch,
    )
    .unwrap();
    batch_path_searches(&mut scene.runtime.simulation.path_batch);
    batch_target_scans(&mut scene.runtime.simulation.scan_batch);
    // Periodic frame hashes feed replay and sync checks, which nothing here
    // reads; an interval no tick reaches skips them (11-12% of each frame in
    // this unoptimized test build).
    hash_state_every(
        &mut scene.runtime.simulation.state_hash_interval,
        std::num::NonZeroU64::MAX,
    );
    let owner = scene.sim().session.current_house().unwrap();
    let command: Command =
        serde_json::from_value(profile["commands"][0]["payload"].clone()).unwrap();
    let order = CommandEnvelope::new(owner, 0, command);
    let cells = [(43, 82), (44, 82)];
    let mut clears = [None; 2];
    let mut sounds = 0;
    let mut crossed_before_callback = false;
    let mut tilted = false;
    for step in 1..=profile["ticks"].as_u64().unwrap() {
        let output = scene
            .runtime
            .advance_frame(
                if step == 1 {
                    std::slice::from_ref(&order)
                } else {
                    &[]
                },
                22,
                TickLane::Ordinary,
                &mut FrameEffects::default(),
            )
            .unwrap();
        let sim = scene.sim();
        let actor = sim.entities().get(1376).unwrap();
        let grid = sim.map.overlay_grid.as_ref().unwrap();
        if (actor.position.rx(), actor.position.ry()) == cells[0]
            && grid.cell(cells[0].0, cells[0].1).overlay_id.is_some()
        {
            crossed_before_callback = true;
        }
        if let Some(ref rocking) = actor.rocking {
            tilted |= rocking.native_bits()[3] & 0x8000_0000 != 0;
        }
        for (index, &(x, y)) in cells.iter().enumerate() {
            if clears[index].is_none() && grid.cell(x, y).overlay_id.is_none() {
                clears[index] = Some(step);
                assert!(sim.dirty_cells.radar().contains(&(x, y)));
                assert!(sim.dirty_cells.tactical_for_test().contains(&(x, y)));
            }
        }
        sounds += output
            .sound_events
            .iter()
            .filter(|event| {
                matches!(event,
                    crate::sim::world::SimSoundEvent::WallCrushed { sound_id, .. }
                        if sound_id.name_in(&scene.runtime.resources.rules) == "WallCrushBlack"
                )
            })
            .count();
    }
    assert!(
        crossed_before_callback,
        "physical crossing must not trigger the removed global sweep"
    );
    assert!(
        tilted,
        "native Drive pre-entry negative rocking rate is visible in ordinary movement"
    );
    assert!(clears.iter().all(Option::is_some));
    assert_eq!(
        sounds, 2,
        "one sound at each actual admitted overlay callback"
    );
    let actor = scene.sim().entities().get(1376).unwrap();
    assert_eq!((actor.position.rx(), actor.position.ry()), (45, 81));
    assert_eq!(
        actor.mission.current().known(),
        Some(crate::rules::mission_data::MissionType::Guard)
    );
    println!("authored_fence_driveover clears={clears:?} sounds={sounds}");
}
