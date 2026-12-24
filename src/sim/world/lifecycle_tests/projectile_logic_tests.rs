//! Projectile lifecycle tests: bullet logic slots, mixed six-family logic
//! order, projectile source and target retargeting on expiry, and graph
//! restore of fired objects.

use super::*;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::lifecycle::register_live_object;
use crate::sim::world::lifecycle::register_terrain_object;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::lifecycle::unregister_live_object;
use crate::sim::world::sim_object_admission::admit_projectile;
use crate::sim::world::sim_object_admission::admit_wave;
use crate::sim::world::sim_object_admission::debug_assert_logic_membership_consistent;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::sim_object_admission::set_logic_order_for_test;

fn gsi_05_04_guided_projectile(
    source_id: u64,
    target: ProjectileTarget,
    initial_target_position: ProjectileCoord,
) -> ProjectileSpawn {
    let mut spawn = gsi_05_02_projectile(source_id, None);
    // These fixtures test pointer lifetime/steering, above the native ground
    // impact plane (including their level-2 terrain). Impact tests override it.
    spawn.origin.z = 1000;
    spawn.target = target;
    spawn.initial_target_position = initial_target_position;
    spawn.guidance = Some(ProjectileGuidance {
        rot: 60,
        missile_rot_var: crate::util::native_x87::NativeF64Bits::from_bits(0.25f64.to_bits()),
        course_lock_duration: 0,
        course_frames: 0,
        course_locked: true,
        very_high: false,
        max_speed: 0,
        acceleration: 3,
        closing_frames: 0,
        closing_accumulator_bits: 0,
    });
    spawn.tracks_target = true;
    spawn.target_expiry = TargetExpiryPolicy::DetonateAtLastKnown;
    spawn
}

#[test]
fn homing_mode_one_fuse_snaps_to_cell_location_below_bridge_aim_point() {
    let mut sim = Simulation::new();
    install_common_raw_terrain(&mut sim, 16, 16, 2, Some((5, 5)));
    let aim = cell_target_coord(sim.map.resolved_terrain.as_ref(), 5, 5);
    assert_eq!(aim.z, 624);
    let mut shot = gsi_05_04_guided_projectile(
        crate::sim::combat::RAD_NO_ATTACKER,
        ProjectileTarget::Cell { rx: 5, ry: 5 },
        aim,
    );
    shot.origin = ProjectileCoord::new(4 * 256 + 128, 5 * 256 + 128, 400);
    shot.speed_leptons_per_frame = 4;
    shot.velocity = ProjectileVelocity::new(4, 0, 0);
    shot.ranged_fuse = true;
    shot.guidance.as_mut().unwrap().max_speed = 4;
    let origin = shot.origin;
    let id = sim.substrate.allocate_stable_id();
    admit_projectile(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.lifecycle_outputs,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        sim.map.smudge_grid.as_ref(),
        sim.session.binary_frame(),
        id,
        shot,
    );
    sim.projectiles
        .get_mut(id)
        .unwrap()
        .set_proximity_reference_for_test(origin);
    let result = sim.projectiles.advance(
        0,
        &BTreeMap::new(),
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        |_, _| None,
    );
    assert_eq!(result.detonations.len(), 1);
    assert_eq!(
        result.detonations[0].impact,
        ProjectileCoord::new(aim.x, aim.y, 208)
    );
    assert_eq!(
        result.detonations[0].reason,
        crate::sim::projectile::ProjectileDetonationReason::Fuse
    );
}

/// The Wave owner's type (`insert_entity`'s TEST), whose fire coordinate
/// keeps a Wave tracking; the warhead a detonating fixture projectile names;
/// the particle system type `insert_particle_system` places; and the ART of
/// `insert_anim`'s TESTANIM.
fn gsi_05_02_rules() -> crate::rules::ruleset::RuleSet {
    use crate::rules::ini_parser::IniFile;
    let mut rules = crate::rules::ruleset::RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=TEST\n[TEST]\nStrength=100\n\
         [Warheads]\n0=GSIWH\n[GSIWH]\nCellSpread=0\n\
         [ParticleSystems]\n0=GSISYS\n[GSISYS]\nBehavesLike=Smoke\n",
    ))
    .expect("GSI fixture rules");
    let mut art =
        crate::rules::art_data::ArtRegistry::from_ini(&IniFile::from_str("[TESTANIM]\nEnd=10\n"));
    art.bind_anim_frame_count_for_test("TESTANIM", 10);
    rules.replace_art_registry_for_test(art);
    rules
}

fn gsi_05_02_mixed_fixture() -> (Simulation, [u64; 6]) {
    let mut sim = Simulation::new();

    let entity_id = sim.substrate.allocate_stable_id();
    insert_entity(&mut sim, entity_id, EntityCategory::Unit);
    sim.substrate
        .entities
        .get_mut(entity_id)
        .unwrap()
        .attack_target
        .set_for_test(Some(TargetKind::Cell(1, 0)));
    register_live_object(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.smudge_grid.as_ref(),
        entity_id,
    );

    let anim_id = sim.substrate.allocate_stable_id();
    insert_anim(&mut sim, anim_id, false);
    register_live_object(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.smudge_grid.as_ref(),
        anim_id,
    );

    let particle_id = sim.substrate.allocate_stable_id();
    insert_particle_system(&mut sim, particle_id);
    register_live_object(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.smudge_grid.as_ref(),
        particle_id,
    );

    let terrain_id = sim.substrate.allocate_stable_id();
    sim.terrain_objects.insert_constructed(
        {
            let mut terrain =
                TerrainObjectState::for_test(terrain_id, sim.interner.intern("TREE01"), 8, 9);
            terrain.set_health_for_test(10);
            terrain.set_max_health_for_test(10);
            terrain
        },
        false,
    );
    sim.terrain_objects.add_to_cell(terrain_id, (8, 9));
    assert!(register_terrain_object(
        &mut sim.substrate,
        &sim.interner,
        &mut sim.terrain_objects,
        &sim.session,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.resolved_terrain.as_ref(),
        sim.map.smudge_grid.as_ref(),
        &mut sim.alpha_shapes,
        terrain_id,
        crate::rules::ruleset::RuleSet::empty_for_test()
    ));

    let projectile_id = sim.substrate.allocate_stable_id();
    admit_projectile(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.lifecycle_outputs,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        sim.map.smudge_grid.as_ref(),
        sim.session.binary_frame(),
        projectile_id,
        gsi_05_02_projectile(entity_id, None),
    );

    let wave_id = sim.substrate.allocate_stable_id();
    admit_wave(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.smudge_grid.as_ref(),
        wave_id,
        Wave::new_owned(
            3,
            entity_id,
            TargetKind::Cell(1, 0),
            ProjectileCoord::new(0, 0, 0),
            ProjectileCoord::new(256, 0, 0),
        ),
    );

    // Each visit before the last keeps its object, since an object leaving
    // the vector during its own visit makes the walk skip its successor (see
    // the terminal-current test below). So the Wave precedes its owner, whose
    // visit drops the cell target (TEST has no weapon) that keeps the Wave
    // tracking, and the particle system, which has nothing to spawn and
    // retires at once, comes last.
    let mixed = [
        terrain_id,
        wave_id,
        entity_id,
        anim_id,
        projectile_id,
        particle_id,
    ];
    set_logic_order_for_test(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.smudge_grid.as_ref(),
        mixed.to_vec(),
    );
    (sim, mixed)
}

#[test]
fn gsi_05_02_mixed_six_family_order_roundtrips_and_dispatches_every_slot() {
    let (sim, mixed) = gsi_05_02_mixed_fixture();
    let [
        terrain_id,
        wave_id,
        entity_id,
        anim_id,
        projectile_id,
        particle_id,
    ] = mixed;
    let bytes = GameSnapshot::save(&sim, 0, 0, "logic-membership", 0);
    let mut restored = GameSnapshot::load(&bytes)
        .expect("mixed Logic snapshot")
        .sim;
    restored
        .restore_after_snapshot_load()
        .expect("mixed Logic identities restore");

    assert_eq!(restored.live_object_order_snapshot(), mixed);
    assert!(
        restored
            .terrain_objects
            .objects()
            .get(&terrain_id)
            .unwrap()
            .in_logic_vector()
    );
    assert!(
        restored
            .substrate
            .entities
            .get(entity_id)
            .unwrap()
            .seldom
            .in_logic_vector
            .is_member()
    );
    assert!(restored.waves.get(wave_id).unwrap().in_logic_vector());
    assert!(
        restored
            .substrate
            .anims
            .get(anim_id)
            .unwrap()
            .in_logic_vector()
    );
    assert!(
        restored
            .projectiles
            .get(projectile_id)
            .unwrap()
            .in_logic_vector()
    );
    assert!(
        restored
            .substrate
            .particle_systems
            .get(particle_id)
            .unwrap()
            .in_logic_vector()
    );

    let rules = gsi_05_02_rules();
    let mut visited = Vec::new();
    restored.for_each_live_object(|sim, id| {
        if sim.object_ai_visit_one(id, Some(&rules), &mut ObjectAiCtx::default()) {
            visited.push(id);
        }
    });
    assert_eq!(visited, mixed);
    debug_assert_logic_membership_consistent(
        &restored.substrate.logic,
        &restored.substrate.entities,
        &restored.substrate.anims,
        &restored.substrate.voxel_anims,
        &restored.substrate.spotlights,
        &restored.substrate.particle_systems,
        &restored.terrain_objects,
        &restored.projectiles,
        &restored.waves,
        restored.map.smudge_grid.as_ref(),
    );
}

/// F13: the centralized object-kind dispatch (`classify_object` +
/// membership-flag get/set) preserves the exact pre-consolidation
/// registration/removal contract across all six object families — member
/// gate, tail append, first-match compacting erase, flag repair, and the
/// unrepresented-id rejection.
#[test]
fn substrate_registration_and_removal_dispatch_is_order_identical() {
    let (mut sim, mixed) = gsi_05_02_mixed_fixture();
    let [
        terrain_id,
        wave_id,
        entity_id,
        anim_id,
        projectile_id,
        particle_id,
    ] = mixed;

    // Re-registering an existing member of every family reports success and
    // appends nothing (the membership gate short-circuits before the push).
    for id in mixed {
        assert!(
            register_live_object(
                &mut sim.substrate,
                &mut sim.terrain_objects,
                &mut sim.lifecycle_test_events,
                &mut sim.projectiles,
                &mut sim.waves,
                sim.map.smudge_grid.as_ref(),
                id
            ),
            "member re-register {id}"
        );
    }
    assert_eq!(sim.live_object_order_snapshot(), mixed);

    // An id represented nowhere is rejected by both directions and leaves the
    // order untouched.
    let ghost = sim.substrate.allocate_stable_id();
    assert!(!register_live_object(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.smudge_grid.as_ref(),
        ghost
    ));
    assert!(!unregister_live_object(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.smudge_grid.as_ref(),
        ghost
    ));
    assert_eq!(sim.live_object_order_snapshot(), mixed);

    // First-match compacting erase from the middle: relative order of the
    // survivors is preserved and only the removed object's flag is repaired.
    assert!(unregister_live_object(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.smudge_grid.as_ref(),
        wave_id
    ));
    assert_eq!(
        sim.live_object_order_snapshot(),
        vec![terrain_id, entity_id, anim_id, projectile_id, particle_id]
    );
    assert!(!sim.waves.get(wave_id).unwrap().in_logic_vector());
    assert!(
        sim.terrain_objects
            .objects()
            .get(&terrain_id)
            .unwrap()
            .in_logic_vector()
    );
    assert!(
        sim.substrate
            .entities
            .get(entity_id)
            .unwrap()
            .seldom
            .in_logic_vector
            .is_member()
    );
    assert!(sim.substrate.anims.get(anim_id).unwrap().in_logic_vector());
    assert!(
        sim.projectiles
            .get(projectile_id)
            .unwrap()
            .in_logic_vector()
    );
    assert!(
        sim.substrate
            .particle_systems
            .get(particle_id)
            .unwrap()
            .in_logic_vector()
    );

    // The flag gates a second removal; re-registration tail-appends rather
    // than restoring the old slot.
    assert!(!unregister_live_object(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.smudge_grid.as_ref(),
        wave_id
    ));
    assert!(register_live_object(
        &mut sim.substrate,
        &mut sim.terrain_objects,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.smudge_grid.as_ref(),
        wave_id
    ));
    assert_eq!(
        sim.live_object_order_snapshot(),
        vec![
            terrain_id,
            entity_id,
            anim_id,
            projectile_id,
            particle_id,
            wave_id
        ]
    );
    assert!(sim.waves.get(wave_id).unwrap().in_logic_vector());

    // The retire subset dispatches through the same classifier: Terrain /
    // Bullet / Wave retire; Entity and Anim do not.
    assert!(!sim.retire_non_entity_object(entity_id, crate::sim::world::UninitContext::default()));
    assert!(!sim.retire_non_entity_object(anim_id, crate::sim::world::UninitContext::default()));
    assert!(sim.retire_non_entity_object(terrain_id, crate::sim::world::UninitContext::default()));
    assert!(sim.substrate.pending_delete.contains_object(&terrain_id));
    assert!(!sim.live_object_order_snapshot().contains(&terrain_id));

    debug_assert_logic_membership_consistent(
        &sim.substrate.logic,
        &sim.substrate.entities,
        &sim.substrate.anims,
        &sim.substrate.voxel_anims,
        &sim.substrate.spotlights,
        &sim.substrate.particle_systems,
        &sim.terrain_objects,
        &sim.projectiles,
        &sim.waves,
        sim.map.smudge_grid.as_ref(),
    );
}

#[test]
fn gsi_05_02_lethal_terrain_unregisters_and_inactive_slot_cannot_roundtrip() {
    let rules =
        crate::rules::ruleset::RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
            "[InfantryTypes]\n[VehicleTypes]\n[AircraftTypes]\n[BuildingTypes]\n\
             [TerrainTypes]\n0=TREE01\n[Warheads]\n0=WOODWH\n\
             [TREE01]\nStrength=10\nArmor=wood\nImmune=no\n\
             [WOODWH]\nWood=yes\nCellSpread=1\nPercentAtMax=1\n\
             Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,0%,0%\n",
        ))
        .expect("lethal terrain rules");
    let mut sim = Simulation::new();
    let terrain_id = sim.substrate.allocate_stable_id();
    let type_ref = sim.interner.intern("TREE01");
    let warhead_ref = sim.interner.intern("WOODWH");
    sim.terrain_objects
        .objects_mut_for_test()
        .insert(terrain_id, {
            let mut terrain = TerrainObjectState::for_test(terrain_id, type_ref, 5, 6);
            terrain.set_health_for_test(10);
            terrain.set_max_health_for_test(10);
            terrain
        });
    sim.terrain_objects
        .cell_index_mut_for_test()
        .insert((5, 6), terrain_id);
    assert!(register_terrain_object(
        &mut sim.substrate,
        &sim.interner,
        &mut sim.terrain_objects,
        &sim.session,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        sim.map.resolved_terrain.as_ref(),
        sim.map.smudge_grid.as_ref(),
        &mut sim.alpha_shapes,
        terrain_id,
        crate::rules::ruleset::RuleSet::empty_for_test()
    ));

    sim.commit_noncombat_aoe_receivers(
        &rules,
        None,
        &[crate::sim::combat::combat_aoe::AreaDamageReceiver::Terrain(
            crate::sim::combat::TerrainDamageEvent {
                damage_writeback: None,
                stable_id: terrain_id,
                rx: 5,
                ry: 6,
                damage: 10,
                distance_leptons: 0,
                warhead_ref,
                near_center_ic_isolation_eligible: false,
            },
        )],
        &mut crate::sim::world::FrameEffects::default(),
    );
    let terrain = &sim.terrain_objects.objects()[&terrain_id];
    assert_eq!(terrain.lifecycle(), TerrainObjectLifecycle::Destroyed);
    assert!(!terrain.in_logic_vector());
    assert!(sim.live_object_order_snapshot().is_empty());
    assert_eq!(sim.substrate.pending_delete.object_ids(), vec![terrain_id]);

    let bytes = GameSnapshot::save(&sim, 0, 0, "inactive-terrain", 0);
    let mut restored = GameSnapshot::load(&bytes)
        .expect("inactive terrain snapshot")
        .sim;
    restored
        .restore_after_snapshot_load()
        .expect("inactive terrain remains outside Logic");
    assert!(restored.live_object_order_snapshot().is_empty());

    set_logic_order_for_test(
        &mut restored.substrate,
        &mut restored.terrain_objects,
        &mut restored.projectiles,
        &mut restored.waves,
        restored.map.smudge_grid.as_ref(),
        vec![terrain_id],
    );
    assert_eq!(
        restored.restore_after_snapshot_load(),
        Err(SnapshotRestoreError::InactiveLogicIdentity {
            registry: "TerrainObjectStore",
            object_id: terrain_id,
        })
    );
}

#[test]
fn gsi_05_02_graph_restore_allows_static_terrain_and_requires_fired_objects() {
    let mut terrain = Simulation::new();
    let terrain_id = terrain.substrate.allocate_stable_id();
    terrain.terrain_objects.insert_constructed(
        {
            let mut terrain =
                TerrainObjectState::for_test(terrain_id, terrain.interner.intern("TREE01"), 1, 1);
            terrain.set_health_for_test(1);
            terrain.set_max_health_for_test(1);
            terrain
        },
        false,
    );
    terrain.terrain_objects.add_to_cell(terrain_id, (1, 1));
    terrain
        .restore_after_snapshot_load()
        .expect("static Terrain has no required Logic slot");

    let mut projectile = Simulation::new();
    let projectile_id = projectile.substrate.allocate_stable_id();
    projectile
        .projectiles
        .spawn(projectile_id, gsi_05_02_projectile(0, None));
    assert_eq!(
        projectile.restore_after_snapshot_load(),
        Err(SnapshotRestoreError::MissingRequiredLogicIdentity {
            registry: "ProjectileStore",
            object_id: projectile_id,
        })
    );

    let mut wave = Simulation::new();
    let wave_id = wave.substrate.allocate_stable_id();
    wave.waves.spawn(
        wave_id,
        Wave::new(
            3,
            ProjectileCoord::new(0, 0, 0),
            ProjectileCoord::new(1, 0, 0),
        ),
    );
    assert_eq!(
        wave.restore_after_snapshot_load(),
        Err(SnapshotRestoreError::MissingRequiredLogicIdentity {
            registry: "WaveStore",
            object_id: wave_id,
        })
    );
}
