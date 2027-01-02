use crate::sim::terrain_object::{TerrainObjectLifecycle, TerrainObjectState};

use super::*;
use crate::map::bridge_facts::{BRIDGE_FLAG_STRUCTURAL, BridgeCellFacts};
use crate::map::houses::HouseAllianceMap;
use crate::map::resolved_terrain::{ResolvedTerrainCell, ResolvedTerrainGrid};
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::TargetKind;
use crate::sim::entity_store::EntityStore;
use crate::sim::game_entity::GameEntity;
use crate::sim::intern::{StringInterner, test_intern, test_interner};
use crate::sim::mission::state::MissionTestFixture;
use crate::sim::mission::{MissionDispatchTimer, MissionId, MissionType};
use crate::sim::movement::locomotor::MovementLayer;
use crate::sim::occupancy::{CellListInsertion, OccupancyGrid};
use crate::sim::world::Simulation;

const CELL_INSET_FIXTURE_RULES: &str = "[VehicleTypes]\n0=FIRER\n1=SPRAY\n2=NOAREA\n3=EMPTY\n4=TARGET\n\
         [WeaponTypes]\n0=AREA\n1=DIRECT\n[Projectiles]\n0=INVIS\n\
         [Warheads]\n0=WH\n[FIRER]\nSecondary=AREA\n\
         [SPRAY]\nSprayAttack=yes\nPrimary=AREA\nSecondary=DIRECT\n\
         [NOAREA]\nSecondary=DIRECT\n\
         [AREA]\nProjectile=INVIS\nWarhead=WH\nAreaFire=yes\n\
         [DIRECT]\nProjectile=INVIS\nWarhead=WH\nAreaFire=no\n\
         [INVIS]\n[WH]\nCellSpread=3\nCellInset=2\n";

fn cell_inset_fixture() -> (RuleSet, Simulation) {
    let ini = IniFile::from_str(CELL_INSET_FIXTURE_RULES);
    let rules = RuleSet::from_ini(&ini).expect("CellInset fixture rules parse");
    cell_inset_world(rules)
}

fn cell_inset_world(rules: RuleSet) -> (RuleSet, Simulation) {
    let mut world = Simulation::new();
    let entities = [
        (1, "FIRER", 10, 10),
        (2, "TARGET", 11, 10),
        (3, "TARGET", 12, 10),
        (4, "SPRAY", 10, 10),
        (5, "NOAREA", 10, 10),
        (6, "EMPTY", 10, 10),
    ];
    for (stable_id, type_id, rx, ry) in entities {
        let type_ref = world.interner.intern(type_id);
        let mut entity = GameEntity::test_default(stable_id, type_id, "House", rx, ry);
        entity.set_type_ref_for_test(type_ref);
        world.substrate.entities.insert(entity);
    }
    world.interner.bind_types(&rules);
    (rules, world)
}

fn hit_ids(hits: &[EntityDamageEvent]) -> Vec<u64> {
    hits.iter().map(|event| event.target_id).collect()
}

#[test]
fn techno_triggers_cell_inset_includes_threshold_and_uses_native_deploy_slot() {
    let (rules, world) = cell_inset_fixture();

    assert!(techno_triggers_cell_inset(
        &world.substrate.entities,
        &world.substrate.voxel_anims,
        &world.interner,
        &world.terrain_objects,
        world.map.resolved_terrain.as_ref(),
        1,
        TargetKind::Entity(2),
        &rules,
    ));
    assert!(!techno_triggers_cell_inset(
        &world.substrate.entities,
        &world.substrate.voxel_anims,
        &world.interner,
        &world.terrain_objects,
        world.map.resolved_terrain.as_ref(),
        1,
        TargetKind::Entity(3),
        &rules,
    ));
    assert!(techno_triggers_cell_inset(
        &world.substrate.entities,
        &world.substrate.voxel_anims,
        &world.interner,
        &world.terrain_objects,
        world.map.resolved_terrain.as_ref(),
        4,
        TargetKind::Entity(2),
        &rules,
    ));

    let mut layers = crate::rules::native_processing::RulesLayerStack::new(IniFile::from_str(
        CELL_INSET_FIXTURE_RULES,
    ));
    layers.push(
        crate::rules::native_processing::RulesLayerKind::Scenario,
        IniFile::from_str("[WH]\nCellSpread=1e999\nCellInset=1e999\n"),
    );
    let nan_rules = RuleSet::from_rules_layers(&layers).expect("NaN threshold rules");
    let (nan_rules, nan_world) = cell_inset_world(nan_rules);
    assert!(techno_triggers_cell_inset(
        &nan_world.substrate.entities,
        &nan_world.substrate.voxel_anims,
        &nan_world.interner,
        &nan_world.terrain_objects,
        nan_world.map.resolved_terrain.as_ref(),
        1,
        TargetKind::Entity(2),
        &nan_rules,
    ));
}

#[test]
fn techno_triggers_cell_inset_requires_area_fire_and_a_deploy_weapon() {
    let (rules, world) = cell_inset_fixture();

    assert!(!techno_triggers_cell_inset(
        &world.substrate.entities,
        &world.substrate.voxel_anims,
        &world.interner,
        &world.terrain_objects,
        world.map.resolved_terrain.as_ref(),
        5,
        TargetKind::Entity(2),
        &rules,
    ));
    assert!(!techno_triggers_cell_inset(
        &world.substrate.entities,
        &world.substrate.voxel_anims,
        &world.interner,
        &world.terrain_objects,
        world.map.resolved_terrain.as_ref(),
        6,
        TargetKind::Entity(2),
        &rules,
    ));
}

fn wall_aoe_fixture(
    cell_spread: &str,
    warhead_flags: &str,
) -> (RuleSet, WarheadType, OverlayTypeRegistry) {
    let ini = IniFile::from_str(&format!(
        "[InfantryTypes]\n\
         [VehicleTypes]\n0=MTNK\n\
         [AircraftTypes]\n\
         [BuildingTypes]\n\
         [Warheads]\n0=WH\n\
         [OverlayTypes]\n0=GASAND\n1=CYCL\n2=GAWALL\n\
         [WH]\nCellSpread={cell_spread}\n{warhead_flags}\n\
         [MTNK]\nStrength=300\n\
         [GASAND]\nWall=yes\nArmor=wood\nStrength=400\n\
         [CYCL]\nWall=yes\nArmor=wood\nStrength=400\n\
         [GAWALL]\nWall=yes\nArmor=concrete\nStrength=400\n"
    ));
    let art = IniFile::from_str(
        "[GASAND]\nDamageLevels=2\n\
         [CYCL]\nDamageLevels=2\n\
         [GAWALL]\nDamageLevels=3\n",
    );
    let rules = RuleSet::from_ini(&ini).expect("wall AoE rules parse");
    let warhead = WarheadType::from_ini_section("WH", ini.section("WH").expect("WH section"));
    let registry = OverlayTypeRegistry::from_ini(&ini, Some(&art));
    (rules, warhead, registry)
}

/// Exact detonation coordinate at the impact cell's centre.
fn center_impact(z_leptons: i32) -> AoEAirImpact {
    AoEAirImpact {
        sub_x: CELL_CENTER_LEPTON,
        sub_y: CELL_CENTER_LEPTON,
        z_leptons,
    }
}

/// Native cell-list collection. `air_z` is the exact centre impact Z;
/// `None` takes the whole-Level adapter at level 0.
fn native_lists<'a>(
    occupancy: &'a OccupancyGrid,
    terrain: &'a mut ResolvedTerrainGrid,
    air_z: Option<i32>,
) -> AoELayerContext<'a> {
    AoELayerContext {
        occupancy: Some(occupancy),
        terrain: Some(terrain),
        air_impact: air_z.map(center_impact),
        ..AoELayerContext::default()
    }
}

/// Native AddContent on the ground list: a nonbuilding at the head.
fn prepend_ground(occupancy: &mut OccupancyGrid, rx: u16, ry: u16, id: u64) {
    occupancy.add(
        rx,
        ry,
        id,
        MovementLayer::Ground,
        None,
        CellListInsertion::PrependNonBuilding,
    );
}

/// State the production ordered receiver commit (`commit_damage_events`)
/// keeps across calls; no house order, overlays or traces.
struct ReceiverCommit {
    houses: crate::sim::houses::Houses,
    alliances: HouseAllianceMap,
    main_rng: SimRng,
    scenario_rng: SimRng,
    handled_deaths: Vec<u64>,
    sounds: Option<Vec<crate::sim::world::SimSoundEvent>>,
}

impl ReceiverCommit {
    fn new() -> Self {
        Self {
            houses: crate::sim::houses::Houses::default(),
            alliances: HouseAllianceMap::new(),
            main_rng: SimRng::new(1),
            scenario_rng: SimRng::new(2),
            handled_deaths: Vec::new(),
            sounds: None,
        }
    }

    fn run(
        &mut self,
        hits: &[EntityDamageEvent],
        entities: &mut EntityStore,
        occupancy: &mut OccupancyGrid,
        rules: &RuleSet,
        interner: &mut StringInterner,
        terrain: &mut ResolvedTerrainGrid,
    ) -> (
        crate::sim::combat::DeathEffects,
        Vec<crate::sim::combat::UnderAttackEvent>,
    ) {
        crate::sim::combat::commit_damage_events(
            hits,
            entities,
            occupancy,
            rules,
            interner,
            &mut self.houses,
            &self.alliances,
            &mut self.main_rng,
            &mut self.scenario_rng,
            &mut self.handled_deaths,
            None,
            None,
            Some(terrain),
            0,
            &mut None,
            &mut self.sounds.as_mut(),
        )
    }
}

/// Ares 3.0 DamageArea_CellSpread1/2/3 (`100531F0`/`10053250`/`10053270`,
/// hooks `0x4895B8`/`0x4895C7`/`0x4899BE`): the CellSpreadEnumerator's
/// first ring visits `(-1,-1)` before `(1,-1)`; the stock table visits
/// `(1,-1)` first.
#[test]
fn ares_area_damage_walks_the_cell_spread_enumerator_ring_order() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let ini = IniFile::from_str(
        "[InfantryTypes]\n\
         [VehicleTypes]\n0=TESTUNIT\n\
         [AircraftTypes]\n\
         [BuildingTypes]\n\
         [Warheads]\n0=RINGWH\n\
         [TESTUNIT]\nStrength=100\nArmor=heavy\n\
         [RINGWH]\nCellSpread=1\nPercentAtMax=1\n\
         Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
    );
    let rules = RuleSet::from_ini(&ini).expect("ring rules");
    let warhead = rules.warhead("RINGWH").unwrap().clone();
    let make_ground = |stable_id, rx, ry, sub_x, sub_y| {
        let mut entity = GameEntity::test_default(stable_id, "TESTUNIT", "Soviet", rx, ry);
        entity
            .position
            .set_sub_x_for_test(SimFixed::from_num(sub_x));
        entity
            .position
            .set_sub_y_for_test(SimFixed::from_num(sub_y));
        entity
    };
    let mut entities = EntityStore::new();
    entities.insert(make_ground(100, 20, 20, 128, 128));
    // (1,-1) and (-1,-1), each about 182 leptons from the impact.
    entities.insert(make_ground(200, 21, 19, 0, 255));
    entities.insert(make_ground(300, 19, 19, 255, 255));
    let mut occupancy = OccupancyGrid::new();
    for &(id, rx, ry) in &[(100, 20, 20), (200, 21, 19), (300, 19, 19)] {
        prepend_ground(&mut occupancy, rx, ry, id);
    }
    let mut terrain = crate::map::resolved_terrain::test_grid(48, 48, test_terrain_cell);
    let mut interner = test_interner();
    let _handles =
        crate::sim::type_handle_table::ResolvedRuleHandles::resolve(&rules, &mut interner);
    let warhead_ref = interner.intern("RINGWH");
    let result = apply_aoe_damage(
        &mut entities,
        20,
        20,
        30,
        &warhead,
        &rules,
        &mut interner,
        (crate::sim::combat::RAD_NO_ATTACKER, warhead_ref),
        native_lists(&occupancy, &mut terrain, None),
    );
    assert_eq!(hit_ids(&result.hits), vec![100, 300, 200]);
}

/// AreaDamage restores before conditionally clearing the Cell target.
/// Excluding Terrain receivers must not remove live Terrain from target admission.
#[test]
fn cell_expiry_restores_terrain_target_independently_of_damage_collection() {
    use crate::sim::combat::receiver_fixture::{FixturePolicy, FixtureTrace};
    use crate::sim::world::Simulation;

    for (label, health, lifecycle, present, collect_terrain, admitted) in [
        (
            "live excluded",
            100,
            TerrainObjectLifecycle::Live,
            true,
            false,
            true,
        ),
        (
            "live included",
            100,
            TerrainObjectLifecycle::Live,
            true,
            true,
            true,
        ),
        (
            "zero health",
            0,
            TerrainObjectLifecycle::Live,
            true,
            false,
            false,
        ),
        (
            "limbo",
            100,
            TerrainObjectLifecycle::Limbo,
            true,
            false,
            true,
        ),
        (
            "uninitialized",
            100,
            TerrainObjectLifecycle::Destroyed,
            true,
            false,
            false,
        ),
        (
            "missing",
            100,
            TerrainObjectLifecycle::Live,
            false,
            false,
            false,
        ),
    ] {
        let (rules, warhead, registry) =
            wall_aoe_fixture("1", "WallAbsoluteDestroyer=yes\nWall=yes");
        let mut world = Simulation::with_seed(5);
        world.interner = test_interner();
        world.map.resolved_terrain = Some(crate::sim::tiberium::test_support::flat_terrain(16, 16));
        let mut overlays = OverlayGrid::new(16, 16);
        overlays.place_overlay(8, 8, 2, 0);
        world.map.overlay_grid = Some(overlays);
        world.receiver_fixture = Some(FixturePolicy {
            current_tick: 0,
            require_playfield_membership: false,
            fog_enabled: false,
            radiation_enabled: false,
            sound_enabled: false,
            terrain_collection: collect_terrain,
            trace: FixtureTrace::default(),
            deferred_tiberium: Vec::new(),
            tail_effects: Vec::new(),
            admitted_spawns: Vec::new(),
        });

        let saved = Some(TargetKind::Entity(100));
        let mut listener = GameEntity::test_default(20, "MTNK", "Americans", 2, 2);
        listener
            .attack_target
            .set_for_test(Some(TargetKind::Cell(8, 8)));
        listener.seldom.suspended_attack_target.set_for_test(saved);
        listener.mission.apply_test_fixture(MissionTestFixture {
            current: MissionId::from_known(MissionType::Attack),
            suspended: MissionId::from_known(MissionType::Guard),
            queued: MissionId::NONE,
            movement_bypass_latch: 0,
            handler_state: 0,
            mission_start_frame: 0,
            ai_counter: 0,
            dispatch_timer: MissionDispatchTimer::at_frame(0),
        });
        world.substrate.entities.insert(listener);
        if present {
            // Explicit admission controls, not a simulated death/limbo
            // transition. Terrain remains in its real owning store.
            let type_ref = world.interner.intern("TREE01");
            let mut tree = TerrainObjectState::for_test(100, type_ref, 9, 8);
            tree.set_health_for_test(health);
            tree.set_lifecycle_for_test(lifecycle);
            world
                .terrain_objects
                .objects_mut_for_test()
                .insert(100, tree);
            world
                .terrain_objects
                .cell_index_mut_for_test()
                .insert((9, 8), 100);
        }
        let warhead_ref = world.interner.intern("WH");
        let result = super::super::world_receiver::collect_area(
            &mut world,
            &rules,
            Some(&registry),
            (8, 8),
            1,
            &warhead,
            true,
            (super::super::RAD_NO_ATTACKER, None, warhead_ref),
            Some(center_impact(0)),
            0,
            &mut crate::sim::world::FrameEffects::default(),
        );

        assert_eq!(
            world
                .map
                .overlay_grid
                .as_ref()
                .unwrap()
                .cell(8, 8)
                .overlay_id,
            None,
            "{label}"
        );
        let listener = world.substrate.entities.get(20).unwrap();
        assert_eq!(
            listener.attack_target.target(),
            admitted.then_some(saved.unwrap()),
            "{label}"
        );
        assert_eq!(
            listener.mission.current(),
            MissionId::from_known(MissionType::Guard),
            "{label}"
        );
        assert_eq!(listener.mission.suspended(), MissionId::NONE, "{label}");
        assert_eq!(
            result.cell_target_detaches,
            vec![CellTargetDetach {
                listener_id: 20,
                restored: true,
                cleared: false,
            }],
            "{label}: Restore replaces the Cell target before the conditional clear"
        );
        assert_eq!(
            result.receivers.iter().any(|receiver| matches!(
                receiver, AreaDamageReceiver::Terrain(event) if event.stable_id == 100
            )),
            collect_terrain,
            "{label}: receiver inclusion is independent of target admission"
        );
    }
}

#[test]
fn bridge_object_layer_keeps_fixed_stride_alias_and_live_dummy_floor() {
    let (_, _, terrain, _, _, _) = bridge_layer_test_fixture();
    // (517,4) aliases the allocated native512-stride slot(5,5).
    assert_eq!(
        select_object_damage_layer(&terrain, 517, 4, center_impact(209)),
        ListLayer::Bridge
    );
    let dummy = terrain.shared_cell_dummy();
    dummy.test_set_retained_bridge_flags(BRIDGE_FLAG_STRUCTURAL);
    terrain.test_set_dummy_cell_level_slope(-1, 1);
    terrain.stamp_dummy_cell_requested_coord(77, 88);
    for (z_leptons, expected) in [(106, ListLayer::Ground), (107, ListLayer::Bridge)] {
        // Native signed levelFF ramp1 at local(1,0) is-102; Map578080
        // stamps this same retained Dummy and adds no deck to its floor.
        let impact = AoEAirImpact {
            sub_x: SimFixed::from_num(1),
            sub_y: SimFixed::ZERO,
            z_leptons,
        };
        assert_eq!(
            select_object_damage_layer(&terrain, 20, 20, impact),
            expected
        );
        assert_eq!(dummy.snapshot().coord, (20, 20));
    }
    assert_eq!(terrain.dummy_cell_level_slope(), (-1, 1));
    // Whole-Level compatibility uses the same canonical lookup/floor arm.
    let legacy = air_impact_from_layer_z(
        Some(&terrain),
        20,
        20,
        SimFixed::from_num(1),
        SimFixed::ZERO,
        1,
    )
    .unwrap();
    assert_eq!(legacy.z_leptons, 106);
    assert_eq!(
        select_object_damage_layer(&terrain, 20, 20, legacy),
        ListLayer::Ground
    );
}

// Stock house admission only. Ares replaces the ally gate with
// WarheadExt 10051B70 on the live attacker's owner (receiver_call.rs, with
// its own tests), where a same-owner target follows AffectsAllies.
#[test]
fn gsi_04_07_damage_receiver_pipeline_source_admission_and_house_snapshot() {
    fn run(
        damage_self: bool,
        warhead_name: &str,
    ) -> (
        Vec<u64>,
        Vec<Option<crate::sim::intern::InternedId>>,
        [i32; 3],
    ) {
        let ini = IniFile::from_str(&format!(
            "[InfantryTypes]\n\
             [VehicleTypes]\n0=SOURCE\n1=TARGET\n\
             [AircraftTypes]\n\
             [BuildingTypes]\n\
             [Warheads]\n0=OrdinaryWH\n1=CrushWH\n2=SelfWH\n\
             [CombatDamage]\nCrushWarhead=CrushWH\nMaxDamage=10000\n\
             [SOURCE]\nStrength=100\nArmor=heavy\nDamageSelf={}\n\
             [TARGET]\nStrength=100\nArmor=heavy\n\
             [OrdinaryWH]\nCellSpread=0\nAffectsAllies=no\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n\
             [CrushWH]\nCellSpread=0\nAffectsAllies=no\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n\
             [SelfWH]\nCellSpread=0\nAffectsAllies=no\nAllowDamageOnSelf=yes\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
            if damage_self { "yes" } else { "no" }
        ));
        let rules = RuleSet::from_ini(&ini).expect("receiver admission fixture");
        let warhead = rules.warhead(warhead_name).unwrap().clone();
        let mut interner = test_interner();
        let _handles =
            crate::sim::type_handle_table::ResolvedRuleHandles::resolve(&rules, &mut interner);
        let warhead_ref = interner.intern(warhead_name);
        let source_house = interner.intern("SourceHouse");
        let ally_house = interner.intern("AllyHouse");
        let enemy_house = interner.intern("EnemyHouse");
        let source_type = interner.intern("SOURCE");
        let target_type = interner.intern("TARGET");

        let mut entities = EntityStore::new();
        let mut source = GameEntity::test_default(1, "SOURCE", "SourceHouse", 1, 1);
        source.set_type_ref_for_test(source_type);
        source.set_owner_for_test(source_house);
        entities.insert(source);
        let mut ally = GameEntity::test_default(2, "TARGET", "AllyHouse", 1, 1);
        ally.set_type_ref_for_test(target_type);
        ally.set_owner_for_test(ally_house);
        entities.insert(ally);
        let mut enemy = GameEntity::test_default(3, "TARGET", "EnemyHouse", 1, 1);
        enemy.set_type_ref_for_test(target_type);
        enemy.set_owner_for_test(enemy_house);
        entities.insert(enemy);
        let mut occupancy = OccupancyGrid::new();
        for stable_id in [3, 2, 1] {
            prepend_ground(&mut occupancy, 1, 1, stable_id);
        }
        let mut terrain = crate::map::resolved_terrain::test_grid(3, 3, test_terrain_cell);
        let aoe = apply_aoe_damage(
            &mut entities,
            1,
            1,
            40,
            &warhead,
            &rules,
            &mut interner,
            (1, Some(source_house), warhead_ref),
            native_lists(&occupancy, &mut terrain, None),
        );
        let ids = hit_ids(&aoe.hits);
        let captured_houses = aoe.hits.iter().map(|event| event.source_house).collect();

        // The event keeps the detonation's House, but stock AffectsAllies
        // (TechnoClass::ReceiveDamage 0x701CAC) asks the live attacker's
        // current House: after the source changes owner, EnemyHouse
        // answers, so the ally is hit and EnemyHouse's own units are not.
        entities.change_owner(1, enemy_house);
        let mut commit = ReceiverCommit::new();
        commit
            .alliances
            .entry("SOURCEHOUSE".to_string())
            .or_default()
            .insert("ALLYHOUSE".to_string());
        let (death, pings) = commit.run(
            &aoe.hits,
            &mut entities,
            &mut occupancy,
            &rules,
            &mut interner,
            &mut terrain,
        );
        assert!(death.despawned_ids.is_empty());
        assert!(pings.is_empty());
        (
            ids,
            captured_houses,
            [
                entities.get(1).unwrap().health.current(),
                entities.get(2).unwrap().health.current(),
                entities.get(3).unwrap().health.current(),
            ],
        )
    }

    let source_house = test_intern("SourceHouse");
    let (ordinary_ids, ordinary_houses, ordinary_hp) = run(false, "OrdinaryWH");
    assert_eq!(ordinary_ids, vec![2, 3]);
    assert_eq!(ordinary_houses, vec![Some(source_house); 2]);
    assert_eq!(ordinary_hp, [100, 60, 100]);

    // The collected source is its own attacker, so its now-EnemyHouse
    // owner counts it an ally too.
    let (damage_self_ids, _, damage_self_hp) = run(true, "OrdinaryWH");
    assert_eq!(damage_self_ids, vec![1, 2, 3]);
    assert_eq!(damage_self_hp, [100, 60, 100]);

    let (crush_ids, _, crush_hp) = run(false, "CrushWH");
    assert_eq!(crush_ids, vec![1, 2, 3]);
    assert_eq!(crush_hp, [100, 60, 100]);

    // Phobos `Explosion_Damage_DamageSelf @ 0x004896EC` skips the source
    // exclusion, so a DamageSelf=no source still collects its own hit.
    #[cfg(feature = "phobos")]
    {
        let (allow_ids, _, allow_hp) = run(false, "SelfWH");
        assert_eq!(allow_ids, vec![1, 2, 3]);
        assert_eq!(allow_hp, [100, 60, 100]);
    }
}

fn bridge_layer_test_fixture() -> (
    EntityStore,
    OccupancyGrid,
    ResolvedTerrainGrid,
    RuleSet,
    WarheadType,
    StringInterner,
) {
    let ini = IniFile::from_str(
        "\
[VehicleTypes]\n0=MTNK\n\n\
[InfantryTypes]\n\n\
[AircraftTypes]\n\n\
[BuildingTypes]\n\n\
[Warheads]\n0=BridgeSplash\n\n\
[MTNK]\nStrength=300\nArmor=heavy\nSpeed=6\n\n\
[BridgeSplash]\nCellSpread=1\nPercentAtMax=1\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,0%,0%\n",
    );
    let rules = RuleSet::from_ini(&ini).expect("rules parse");
    let warhead =
        WarheadType::from_ini_section("BridgeSplash", ini.section("BridgeSplash").unwrap());

    let ground = GameEntity::test_default(1, "MTNK", "Soviet", 5, 5);
    let mut bridge = GameEntity::test_default(2, "MTNK", "Soviet", 5, 5);
    bridge.set_on_bridge(true);
    bridge.position.set_z_for_test(4);

    let mut entities = EntityStore::new();
    entities.insert(ground);
    entities.insert(bridge);

    let mut occupancy = OccupancyGrid::new();
    prepend_ground(&mut occupancy, 5, 5, 1);
    occupancy.add(
        5,
        5,
        2,
        MovementLayer::Bridge,
        None,
        CellListInsertion::PrependNonBuilding,
    );

    let mut cells = Vec::new();
    for ry in 0..10 {
        for rx in 0..10 {
            cells.push(test_terrain_cell(rx, ry));
        }
    }
    let idx = 5 * 10 + 5;
    cells[idx].bridge_facts = BridgeCellFacts {
        raw_flags: BRIDGE_FLAG_STRUCTURAL,
        ..BridgeCellFacts::default()
    };
    cells[idx].has_bridge_deck = true;
    cells[idx].bridge_walkable = true;
    cells[idx].bridge_deck_level = 4;
    let terrain = ResolvedTerrainGrid::from_cells(10, 10, cells);

    test_intern("Americans");
    let interner = test_interner();

    (entities, occupancy, terrain, rules, warhead, interner)
}

fn test_terrain_cell(rx: u16, ry: u16) -> ResolvedTerrainCell {
    ResolvedTerrainCell {
        ..crate::map::resolved_terrain::test_flat_cell(rx, ry)
    }
}

/// One building in three foundation cells produces three receiver records.
/// Exercise the real collector rather than just checking the policy bit.
#[test]
fn independent_max_affect_limits_foundation_hits_without_changing_spread_order() {
    use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};

    fn hits(rules: &RuleSet) -> Vec<i32> {
        let mut entities = EntityStore::new();
        entities.insert(GameEntity::test_default_of_category(
            100,
            "PLANT",
            "Soviet",
            20,
            20,
            crate::map::entities::EntityCategory::Structure,
        ));
        let mut occupancy = OccupancyGrid::new();
        for x in 19..=21 {
            occupancy.add(
                x,
                20,
                100,
                MovementLayer::Ground,
                None,
                CellListInsertion::AppendBuilding,
            );
        }
        let mut terrain = crate::map::resolved_terrain::test_grid(48, 48, test_terrain_cell);
        let mut interner = test_interner();
        let _handles =
            crate::sim::type_handle_table::ResolvedRuleHandles::resolve(rules, &mut interner);
        let warhead_ref = interner.intern("AREA");
        let result = apply_aoe_damage(
            &mut entities,
            20,
            20,
            30,
            rules.warhead("AREA").unwrap(),
            rules,
            &mut interner,
            (crate::sim::combat::RAD_NO_ATTACKER, warhead_ref),
            native_lists(&occupancy, &mut terrain, Some(0)),
        );
        assert_eq!(result.receivers.len(), result.hits.len());
        let mut distances: Vec<_> = result.hits.iter().map(|hit| hit.distance_leptons).collect();
        distances.sort_unstable();
        distances
    }

    for enhanced in [false, true] {
        let _mode = crate::rules::ares_switch::read_ares_way(enhanced);
        let mut layers = RulesLayerStack::new(IniFile::from_str(
            "[BuildingTypes]\n0=PLANT\n[PLANT]\nStrength=100\nArmor=heavy\n\
             [Warheads]\n0=AREA\n[AREA]\nCellSpread=2\nCellSpread.MaxAffect=1\nPercentAtMax=1\n",
        ));
        let initial = RuleSet::from_processed_rules(&layers.process().unwrap()).unwrap();
        let unlimited = vec![0, 256, 256];
        assert_eq!(
            hits(&initial),
            if enhanced { vec![0] } else { unlimited.clone() }
        );
        for (setting, field, expected) in [
            ("no", "", unlimited.clone()),
            ("yes", "CellSpread.MaxAffect=invalid", vec![0]),
            ("yes", "CellSpread.MaxAffect=2", vec![0, 256]),
            ("yes", "CellSpread.MaxAffect=0", Vec::new()),
            ("yes", "CellSpread.MaxAffect=-1", unlimited),
        ] {
            layers.push(
                RulesLayerKind::GameMode,
                IniFile::from_str(&format!(
                    "[Capabilities]\ncombat.area_damage.max_affect={setting}\n[AREA]\n{field}\n"
                )),
            );
            let rules = RuleSet::from_processed_rules(&layers.process().unwrap()).unwrap();
            assert_eq!(rules.ares(), enhanced);
            assert_eq!(
                hits(&rules),
                expected,
                "enhanced={enhanced}, {setting}, {field}"
            );
        }
    }
}

/// Three entries on a single foundation, two independent terrain entries
/// among mobile units and a building, and a cell with only a tree. Registration
/// order for the two airborne members deliberately opposes their stable ids.
fn mixed_spatial_area(
    reference: bool,
    height: i32,
    ticks: usize,
) -> (
    Vec<Vec<AreaDamageReceiver>>,
    Vec<crate::sim::spatial::observation::Sample>,
) {
    use crate::map::entities::EntityCategory;
    use crate::sim::occupancy::air_spatial_bucket_index;
    use crate::sim::spatial::observation::measure;
    use crate::sim::terrain_object::TerrainObjectStore;

    let (rules, warhead, _) = wall_aoe_fixture("2", "PercentAtMax=1");
    let mut entities = EntityStore::new();
    let mut grid = OccupancyGrid::new();
    let mut terrain = crate::map::resolved_terrain::test_grid(48, 48, test_terrain_cell);
    for id in [10, 11] {
        entities.insert(GameEntity::test_default(id, "MTNK", "Soviet", 20, 20));
        prepend_ground(&mut grid, 20, 20, id);
    }
    entities.insert(GameEntity::test_default_of_category(
        40,
        "PLANT",
        "Soviet",
        20,
        20,
        EntityCategory::Structure,
    ));
    for x in 19..=21 {
        grid.add(
            x,
            20,
            40,
            MovementLayer::Ground,
            None,
            CellListInsertion::AppendBuilding,
        );
    }
    let mut store = TerrainObjectStore::default();
    let tree = test_intern("TREE01");
    for (id, y) in [(120, 20), (121, 20), (122, 21)] {
        store.insert_constructed(TerrainObjectState::for_test(id, tree, 20, y), false);
        store.add_to_cell(id, (20, y));
    }
    let bucket = air_spatial_bucket_index(20, 20, 48, 48);
    let distant = air_spatial_bucket_index(40, 40, 48, 48);
    for (id, order, z, bucket) in [
        (60, 2, 256, bucket),
        (61, 1, 384, bucket),
        (62, 3, 4096, bucket),
        // The actor moved but its tracker registration has not yet changed.
        (63, 4, 256, distant),
    ] {
        let mut actor = GameEntity::test_default(id, "MTNK", "Soviet", 20, 20)
            .with_air_spatial_membership_for_test(Some(bucket), order);
        actor.lifecycle.set_object_alive_for_test(true);
        actor.lifecycle.set_cell_marked_for_test(true);
        actor.lifecycle.set_in_limbo_for_test(false);
        actor.position.set_exact_z_leptons_for_test(Some(z));
        entities.insert(actor);
    }
    let mut interner = test_interner();
    let wh = interner.intern("WH");
    measure(reference, || {
        (0..ticks)
            .map(|_| {
                apply_aoe_damage_with_terrain(
                    &mut entities,
                    20,
                    20,
                    30,
                    &warhead,
                    &rules,
                    &mut interner,
                    (crate::sim::combat::RAD_NO_ATTACKER, wh),
                    native_lists(&grid, &mut terrain, Some(height)),
                    Some(TerrainCollectionView { store: &store }),
                )
                .receivers
            })
            .collect()
    })
}

#[test]
fn spatial_area_keeps_flight_order_tree_only_cells_and_repeated_foundations() {
    for height in [0, 128] {
        let (reference, _) = mixed_spatial_area(true, height, 1);
        let (live, metrics) = mixed_spatial_area(false, height, 1);
        assert_eq!(live, reference);
        assert_eq!(metrics.len(), 1);
        assert!(!metrics[0].fallback);
        let ids: Vec<_> = live[0]
            .iter()
            .map(|record| match record {
                AreaDamageReceiver::Entity(e) => e.target_id,
                AreaDamageReceiver::Terrain(e) => e.stable_id,
            })
            .collect();
        let start = ids.iter().position(|&id| id == 11).unwrap();
        if height == 0 {
            assert_eq!(start, 0, "impact on the ground must skip the flight pass");
        } else {
            assert!(start > 0);
            assert!(ids[..start].chunks(2).all(|chunk| chunk == [61, 60]));
            assert!(
                !ids.contains(&62),
                "three-dimensional range precedes admission"
            );
            assert!(
                !ids.contains(&63),
                "membership is not derived from current XY"
            );
            assert!(metrics[0].candidates > ids.len());
        }
        assert_eq!(&ids[start..start + 5], &[11, 10, 121, 120, 40]);
        assert_eq!(ids.iter().filter(|&&id| id == 40).count(), 3);
        assert_eq!(ids.iter().filter(|&&id| id == 122).count(), 1);
    }
}

#[test]
fn spatial_area_freezes_the_selected_bridge_layer_for_the_entire_sweep() {
    use crate::sim::spatial::observation::measure;
    let (mut entities, grid, mut terrain, rules, warhead, mut interner) =
        bridge_layer_test_fixture();
    let wh = interner.intern("BridgeSplash");
    let mut trees = crate::sim::terrain_object::TerrainObjectStore::default();
    trees.insert_constructed(
        TerrainObjectState::for_test(77, interner.intern("TREE01"), 5, 5),
        false,
    );
    trees.add_to_cell(77, (5, 5));
    let mut run = |z| {
        apply_aoe_damage_with_terrain(
            &mut entities,
            5,
            5,
            30,
            &warhead,
            &rules,
            &mut interner,
            (crate::sim::combat::RAD_NO_ATTACKER, wh),
            native_lists(&grid, &mut terrain, Some(z)),
            Some(TerrainCollectionView { store: &trees }),
        )
    };
    for (z, expected) in [(0, 1), (416, 2), (0, 1)] {
        let (reference, _) = measure(true, || run(z));
        let (live, samples) = measure(false, || run(z));
        assert_eq!(live.object_list_layer, reference.object_list_layer);
        assert_eq!(live.receivers, reference.receivers);
        assert_eq!(hit_ids(&live.hits), [expected]);
        assert_eq!(samples[0].candidates, if z == 0 { 2 } else { 1 });
        assert_eq!(live.receivers.len(), samples[0].candidates);
    }
}

#[test]
#[ignore = "time live area collection including retained airborne order"]
fn measure_spatial_mixed_damage_query() {
    use crate::sim::spatial::observation::report;
    const TICKS: usize = 128;
    let (expected, raw) = mixed_spatial_area(true, 128, TICKS);
    let (actual, hot) = mixed_spatial_area(false, 128, TICKS);
    assert_eq!(actual, expected);
    assert_eq!(hot.len(), TICKS);
    report("mixed", &hot, TICKS);
    report("reference", &raw, TICKS);
}
