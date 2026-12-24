use super::*;
use crate::map::resolved_terrain::DynamicTerrainCells;
use crate::map::resolved_terrain::RealCellBridgeFlags0x1180;
use crate::map::resolved_terrain::ResolvedTerrainCell;
use crate::map::resolved_terrain::SharedCellDummy;
use crate::rules::ini_parser::IniFile;
use crate::sim::houses::Houses;
use crate::sim::intern::StringInterner;
use crate::sim::movement::movement_tick::MovementPassCache;
use crate::sim::scenario_session::ScenarioSession;
use crate::sim::terrain_object::TerrainObjectStore;
use crate::sim::world::ice::CrackedIce;
use crate::sim::world::sim_state_access::install_resolved_terrain_for_new_map;
use crate::sim::world::world_spawn::construction::construct_runtime_techno;

const CONSTRUCTOR_RULES: &str = "[InfantryTypes]\n0=E1\n1=SLAV\n\n\
     [VehicleTypes]\n0=MTNK\n1=CARRIER\n2=SMIN\n\n\
     [AircraftTypes]\n0=ORCA\n1=HORN\n\n\
     [BuildingTypes]\n0=BASE\n1=UP1\n2=UP2\n3=YAREFN\n4=ANYWHERE\n\n\
     [E1]\nStrength=100\nSpeed=4\n\n\
     [SLAV]\nStrength=125\nSpeed=4\nStorage=4\n\n\
     [MTNK]\nStrength=300\nSpeed=6\n\n\
     [CARRIER]\nStrength=800\nSpeed=4\nSpawns=HORN\nSpawnsNumber=3\nSpawnRegenRate=600\nSpawnReloadRate=25\n\n\
     [SMIN]\nStrength=2000\nSpeed=3\nEnslaves=SLAV\nSlavesNumber=2\nSlaveRegenRate=500\nSlaveReloadRate=25\n\n\
     [ORCA]\nStrength=200\nSpeed=8\n\n\
     [HORN]\nStrength=75\nSpeed=14\nAmmo=1\n\n\
     [BASE]\nStrength=500\nFoundation=2x2\n\n\
     [UP1]\nStrength=100\nFoundation=1x1\n\n\
     [UP2]\nStrength=100\nFoundation=1x1\n\n\
     [YAREFN]\nStrength=2000\nFoundation=2x2\nEnslaves=SLAV\nSlavesNumber=2\nSlaveRegenRate=500\nSlaveReloadRate=25\n\n\
     [ANYWHERE]\nStrength=1\nFoundation=1x1\nPlaceAnywhere=yes\n";

fn constructor_rules() -> RuleSet {
    RuleSet::from_ini(&IniFile::from_str(CONSTRUCTOR_RULES))
        .expect("constructor fixture rules parse")
}

fn map_entity(type_id: &str, category: EntityCategory, cell: (u16, u16)) -> MapEntity {
    MapEntity {
        owner: "Americans".to_string(),
        type_id: type_id.to_string(),
        health: 256,
        cell_x: cell.0,
        cell_y: cell.1,
        facing: 0,
        category,
        sub_cell: 0,
        veterancy: Some(0),
        high: false,
        mission: None,
        recruitable_a: true,
        recruitable_b: true,
        group: -1,
        follows: None,
        structure_columns: Default::default(),
        structure_ai_sellable: false,
        structure_ai_repairable: false,
        structure_online: true,
        trigger_tag: None,
    }
}

fn install_american_house(interner: &mut StringInterner, houses: &mut Houses) {
    let owner = interner.intern("Americans");
    houses.register(crate::sim::house_state::HouseState::new(
        owner, 0, None, true, 0, 10,
    ));
}

#[test]
fn exact_sight_zero_survives_save_and_rules_less_reentry() {
    use crate::sim::snapshot::GameSnapshot;
    for sight in [0, -1, 65536] {
        let rules = RuleSet::from_ini(&IniFile::from_str(&format!(
            "[InfantryTypes]\n0=E1\n[E1]\nStrength=100\nSpeed=4\nSight={sight}\n"
        )))
        .unwrap();
        let mut sim = Simulation::with_seed(19);
        install_constructor_test_playfield(&mut sim.playfield_bounds, &mut sim.session);
        install_constructor_flat_terrain(
            &mut sim.terrain_objects,
            &mut sim.houses,
            &mut sim.movement_pass_cache,
            &mut sim.map.resolved_terrain,
            &mut sim.map.shared_cell_dummy,
            &mut sim.map.real_cell_bridge_flags_0x1180,
            &mut sim.map.dynamic_terrain_cells,
            &mut sim.map.ice_cracks,
        );
        install_american_house(&mut sim.interner, &mut sim.houses);
        let owner = sim.interner.get("Americans").unwrap();
        sim.houses.reorder_for_test(&[owner]);
        sim.session.set_current_house_for_test(Some(owner));
        sim.session.set_game_mode(
            crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true),
        );
        let entity = construct_runtime_techno(
            &mut sim.substrate,
            &mut sim.interner,
            &sim.session,
            sim.object_placement_scope.depth(),
            &mut sim.scenario_rng,
            &mut sim.native_unique_ids,
            &sim.houses,
            "E1",
            "Americans",
            6,
            5,
            0,
            0,
            &rules,
            TechnoConstructorInit::FreshScenario,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            entity.seldom.sight.range(),
            sight,
            "the native signed Type Sight survives construction"
        );
        assert_eq!(entity.seldom.sight.is_zero(), sight == 0);
        let (id, outcome) = sim.unlimbo_after_constructor_managers(
            entity,
            &rules,
            None,
            &mut crate::sim::world::FrameEffects::default(),
        );
        assert!(matches!(outcome, RevealOutcome::Revealed { .. }));
        sim.object_conceal(id);
        let saved = GameSnapshot::save(&sim, 0, 0, "exact Sight predicate", 0);
        let mut restored = GameSnapshot::load(&saved).unwrap().sim;
        restored.restore_after_snapshot_load().unwrap();
        assert_eq!(
            restored
                .substrate
                .entities
                .get(id)
                .unwrap()
                .seldom
                .sight
                .is_zero(),
            sight == 0
        );
        let hash = restored.state_hash();
        let mut changed_type_predicate = GameSnapshot::load(&saved).unwrap().sim;
        changed_type_predicate
            .restore_after_snapshot_load()
            .unwrap();
        changed_type_predicate
            .substrate
            .entities
            .get_mut(id)
            .unwrap()
            .seldom
            .sight
            .stamp_type_sight(if sight == 0 { 1 } else { 0 });
        assert_ne!(
            changed_type_predicate.state_hash(),
            hash,
            "type predicate is shared input"
        );
        // The same rules-less transaction used by admitted passenger/re-entry
        // callers must run +198(owner) and then the exact raw-Type zero gate.
        assert!(matches!(
            restored.reveal(id),
            RevealOutcome::Revealed { .. }
        ));
        assert_eq!(
            restored
                .substrate
                .entities
                .get(id)
                .unwrap()
                .seldom
                .discovery
                .discovered_by_current_house(),
            sight != 0,
            "raw Sight={sight}"
        );
    }
}

fn install_constructor_test_playfield(
    playfield_bounds: &mut Option<crate::sim::cell_rect::PlayfieldBounds>,
    session: &mut ScenarioSession,
) {
    session.set_map_width_for_test(10);
    session.set_map_height_for_test(10);
    *playfield_bounds = Some(crate::map::playfield::PlayfieldBounds {
        base: 10,
        off_fc: 0,
        off_100: 0,
        off_104: 10,
        off_108: 10,
    });
}

fn install_constructor_flat_terrain(
    terrain_objects: &mut TerrainObjectStore,
    houses: &mut Houses,
    movement_pass_cache: &mut MovementPassCache,
    resolved_terrain: &mut Option<crate::map::resolved_terrain::ResolvedTerrainGrid>,
    shared_cell_dummy: &mut SharedCellDummy,
    real_cell_bridge_flags_0x1180: &mut RealCellBridgeFlags0x1180,
    dynamic_terrain_cells: &mut DynamicTerrainCells,
    ice_cracks: &mut Vec<CrackedIce>,
) {
    install_resolved_terrain_for_new_map(
        terrain_objects,
        houses,
        movement_pass_cache,
        resolved_terrain,
        shared_cell_dummy,
        real_cell_bridge_flags_0x1180,
        dynamic_terrain_cells,
        ice_cracks,
        crate::map::resolved_terrain::test_grid(10, 10, |rx, ry| ResolvedTerrainCell {
            speed_costs: crate::map::resolved_terrain::TEST_OPEN_SPEED_COSTS,
            base_speed_costs: crate::map::resolved_terrain::TEST_OPEN_SPEED_COSTS,
            ..crate::map::resolved_terrain::test_clear_cell(rx, ry)
        }),
    );
}

/// No layer of an Aircraft's Unlimbo refuses on the playfield: Aircraft
/// (`0x00414310`) asks IsCellInPlayfield (`0x005785F0` -> `0x00578460`, at
/// `0x00414352`) only for its Z, Techno (`0x006F6CA0`) only to write
/// `+0x3D5` and clear `+0x41B`, and Foot (`0x004D7170`) and Object
/// (`0x005F4EC0`) do not ask. An Aircraft its class query admits is placed
/// on a map cell outside the playfield.
#[test]
fn an_admitted_aircraft_takes_no_playfield_gate() {
    let rules = constructor_rules();
    let mut sim = Simulation::with_seed(0x1a45);
    install_constructor_test_playfield(&mut sim.playfield_bounds, &mut sim.session);
    install_constructor_flat_terrain(
        &mut sim.terrain_objects,
        &mut sim.houses,
        &mut sim.movement_pass_cache,
        &mut sim.map.resolved_terrain,
        &mut sim.map.shared_cell_dummy,
        &mut sim.map.real_cell_bridge_flags_0x1180,
        &mut sim.map.dynamic_terrain_cells,
        &mut sim.map.ice_cracks,
    );
    install_american_house(&mut sim.interner, &mut sim.houses);
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    let (rx, ry) = (0..10u16)
        .flat_map(|ry| (0..10u16).map(move |rx| (rx, ry)))
        .find(|&(rx, ry)| {
            !crate::sim::cell_rect::cell_is_in_playfield_height_aware(
                (i32::from(rx), i32::from(ry)),
                sim.playfield_bounds,
                sim.map.resolved_terrain.as_ref(),
            )
        })
        .expect("a map cell outside the playfield");
    let held = sim
        .construct_object_limbo_at_height(
            "ORCA",
            "Americans",
            0,
            0,
            0,
            0,
            &rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .expect("construct held aircraft");
    assert!(
        sim.reveal_constructed_object_at_height(
            held,
            rx,
            ry,
            0,
            0,
            PlacementEvidence::EvaluateMark,
            &rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .is_some()
    );
    // Off the playfield, the same query raises it to FlightLevel above the
    // floor (`0x0041436C..0x0041438B`).
    let aircraft = sim.substrate.entities.get(held).expect("placed aircraft");
    let flight_level = sim
        .object_type(aircraft.type_ref(), &rules)
        .expect("ORCA")
        .flight_level(rules.general.flight_level);
    assert_eq!(
        crate::sim::movement::ground_pose::position_world_coord(&aircraft.position).z,
        flight_level
    );
}

/// No Unlimbo layer refuses a building on the playfield: Building
/// (`0x00440580..0x004415E6`), Techno (`0x006F6CA0`) and Object
/// (`0x005F4EC0`). Its own Can_Enter_Cell (`0x00449440`) does, through each
/// foundation cell's Is_Clear_To_Build (`0x0047C620`), unless CanPlaceAt
/// (`0x00464AC0`) admits a `PlaceAnywhere=` type first. Cell (5,5) lies just
/// outside this playfield.
#[test]
fn a_place_anywhere_building_is_placed_just_outside_the_playfield() {
    let rules = constructor_rules();
    let mut sim = Simulation::with_seed(0x2393);
    install_constructor_test_playfield(&mut sim.playfield_bounds, &mut sim.session);
    install_constructor_flat_terrain(
        &mut sim.terrain_objects,
        &mut sim.houses,
        &mut sim.movement_pass_cache,
        &mut sim.map.resolved_terrain,
        &mut sim.map.shared_cell_dummy,
        &mut sim.map.real_cell_bridge_flags_0x1180,
        &mut sim.map.dynamic_terrain_cells,
        &mut sim.map.ice_cracks,
    );
    install_american_house(&mut sim.interner, &mut sim.houses);
    let held = sim
        .construct_object_limbo_at_height(
            "ANYWHERE",
            "Americans",
            0,
            0,
            0,
            0,
            &rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .expect("construct held building");
    assert_eq!(
        sim.reveal_constructed_object_at_height(
            held,
            5,
            5,
            0,
            0,
            PlacementEvidence::EvaluateMark,
            &rules,
            &mut crate::sim::world::FrameEffects::default(),
        ),
        Some(held)
    );
}

#[test]
#[ignore = "slow; CI runs it"]
fn techno_constructor_raw_entity_constructor_is_world_spawn_only() {
    fn collect_rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read source directory") {
            let path = entry.expect("read source entry").path();
            if path.is_dir() {
                collect_rust_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    let root = crate::test_fixture::checkout_root();
    let mut files = Vec::new();
    collect_rust_files(&root.join("src"), &mut files);
    let needle = ["GameEntity::", "new_at_frame_from_constructor_word("].concat();
    let mut owners = Vec::new();
    for path in files {
        let source = std::fs::read_to_string(&path).expect("read Rust source");
        let count = source.matches(&needle).count();
        if count != 0 {
            let relative = path
                .strip_prefix(root)
                .expect("source under manifest root")
                .to_string_lossy()
                .replace('\\', "/");
            owners.push(relative);
        }
    }
    owners.sort();
    assert_eq!(
        owners,
        vec![
            "src/sim/world/world_spawn.rs".to_string(),
            "src/sim/world/world_spawn/construction.rs".to_string(),
        ]
    );

    let production_zero_helper = ["new_at_frame_", "zero_for_diagnostics"].concat();
    let game_entity_source = std::fs::read_to_string(root.join("src/sim/game_entity.rs"))
        .expect("read GameEntity source");
    assert!(
        !game_entity_source.contains(&production_zero_helper),
        "production diagnostics must not synthesize a Techno constructor word"
    );
}

/// The real map reader's Unit line reaches the shared component installer,
/// which attaches the type's `AttachEffect.AttachTypes` list: each catalog
/// name once, paired with its index's `DurationOverrides`/`Delays` and the
/// documented defaults for an absent list.
#[cfg(feature = "phobos")]
#[test]
fn map_spawn_attaches_the_type_attach_effect_list() {
    use crate::map::entities::parse_map_entities;

    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[AttachEffectTypes]\n0=ARMOR\n1=SPEEDUP\n\n\
         [ARMOR]\nDuration=40\n\n\
         [SPEEDUP]\nDuration=60\n\n\
         [VehicleTypes]\n0=MTNK\n\n\
         [MTNK]\nName=Apocalypse\nStrength=300\nSpeed=6\n\
         AttachEffect.AttachTypes=ARMOR,SPEEDUP,MISSING\n\
         AttachEffect.DurationOverrides=12,0\n\
         AttachEffect.Delays=5,7\n\
         AttachEffect.InitialDelays=3\n",
    ))
    .expect("attach effect rules");
    let placements = parse_map_entities(
        &IniFile::from_str("[Units]\n0=Americans,MTNK,256,30,40,0,Guard,None\n"),
        4,
    );
    assert_eq!(placements.len(), 1, "the map reader keeps the Unit line");

    let mut sim = Simulation::with_seed(0xAE6);
    install_american_house(&mut sim.interner, &mut sim.houses);
    assert_eq!(sim.spawn_from_map(&placements, Some(&rules)), 1);
    let entity = sim
        .substrate
        .entities
        .values()
        .next()
        .expect("spawned unit");
    let instances = entity.phobos_attach_effects().instances();
    assert_eq!(instances.len(), 2, "only catalog names attach");
    assert_eq!(instances[0].type_index, 0, "ARMOR keeps its list index");
    assert_eq!(
        instances[0].remaining(),
        12,
        "index 0 takes its DurationOverrides entry"
    );
    assert_eq!(instances[1].type_index, 1, "SPEEDUP keeps its list index");
    assert_eq!(
        instances[1].remaining(),
        60,
        "a zero override keeps the type's Duration"
    );
    assert!(
        !instances[0].is_active(true),
        "InitialDelays=3 holds the effect inactive until its first AI frames"
    );
}

#[path = "country_veterancy_tests.rs"]
mod country_veterancy_tests;
