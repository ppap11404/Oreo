//! Executed FireAt6FF57D -> Spawn6FD570 -> Create6FD460 -> Init4C2A60
//! comparisons. The native birth corpus executes Building GetFLH/target
//! getters; its Spark constructor boundary is checked against the separate
//! original full constructor/Logic controls in the same corpus.

use super::electric_bolt::{self};
use super::TargetKind;
use crate::rules::retail_ini_fixture::retail_battle_rules_for_map;
use crate::rules::ruleset::RuleSet;
use crate::sim::anim_class::present_effect_anims;
use crate::sim::particles::spawn::spawn_effect_particle_system;
use crate::sim::projectile::ProjectileCoord;
use crate::sim::world::intern_rule_type_ids;
use crate::sim::world::rng_views;
use crate::sim::world::LifecycleOutput;
// Ares simulates this Spark system itself (hooks 0x62DF05, 0x62FD60) and
// builds no ParticleClass children.
/// SpawnElectricBoltEffect (`0x006FD5E2..0x006FD606`) names a live Unit
/// firer as its bolt's owner with the selected weapon index, and the tactical
/// pass's owner read (`0x004C2830`) answers the same FLH the bolt started at
/// until the Unit moves, then its new one; a gone Unit answers nothing.
#[test]
fn a_tesla_tank_bolt_names_its_firer_and_follows_its_flh() {
    let Some(retail) = retail_battle_rules_for_map("Hills.mmx") else {
        return;
    };
    let rules = retail.rules;
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 0x6FD570);
    let tank = sim
        .spawn_object("TTNK", "Russians", 10, 10, 0, &rules)
        .expect("TTNK spawns");
    let target = sim
        .spawn_object("MTNK", "Americans", 13, 10, 0, &rules)
        .expect("MTNK spawns");
    electric_bolt::fired(
        &mut sim.substrate,
        &sim.interner,
        &mut sim.terrain_objects,
        &mut sim.main_rng,
        &mut sim.native_unique_ids,
        &sim.house_alliances,
        &mut sim.lifecycle_outputs,
        &mut sim.lifecycle_test_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &sim.effect_anims,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        sim.map.overlay_grid.as_ref(),
        sim.map.smudge_grid.as_ref(),
        &mut sim.alpha_shapes,
        sim.session.binary_frame(),
        &rules,
        tank,
        TargetKind::Entity(target),
        rules.weapon("TankBolt").unwrap(),
        None,
    );
    let birth = sim
        .lifecycle_outputs
        .iter()
        .find_map(|output| match output {
            LifecycleOutput::ElectricBoltCreated(birth) => Some(*birth),
            _ => None,
        })
        .expect("TankBolt builds a bolt");
    let owner = birth.owner.expect("the Unit owns its bolt");
    assert_eq!(
        owner,
        electric_bolt::ElectricBoltOwner {
            unit: tank,
            weapon_index: 0
        }
    );
    assert_eq!(
        electric_bolt::owner_source(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            sim.session.binary_frame(),
            &rules,
            owner
        ),
        Some(birth.from)
    );

    let entity = sim.substrate.entities.get_mut(tank).unwrap();
    entity.position.set_rx_for_test(11);
    let moved = electric_bolt::owner_source(
        &sim.substrate.entities,
        &sim.interner,
        &sim.terrain_objects,
        sim.map.resolved_terrain.as_ref(),
        sim.session.binary_frame(),
        &rules,
        owner,
    )
    .expect("tank present");
    assert_eq!(moved.x, birth.from.x + 256, "the source follows the tank");

    sim.uninit_with_rules(tank, &rules);
    sim.substrate.entities.remove(tank);
    assert_eq!(
        electric_bolt::owner_source(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            sim.session.binary_frame(),
            &rules,
            owner
        ),
        None
    );
}

/// A presentation spark changes nothing the simulation hashes and takes no
/// Scenario draw: a world that made one ends each frame as its twin that
/// did not, while the system's own stream bursts its sparks.
#[test]
fn a_presentation_spark_changes_no_state_hash_and_takes_no_scenario_draw() {
    let Some(retail) = retail_battle_rules_for_map("Hills.mmx") else {
        return;
    };
    let rules = retail.rules;
    let world = || {
        let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 0x5EED);
        // A spark's collision reads the overlay grid every map has
        // (`SparkCollisionWorld`); without one it retires on its first visit.
        sim.map.overlay_grid = Some(crate::sim::overlay_grid::OverlayGrid::new(32, 32));
        present_effect_anims(&mut sim.effect_anims);
        sim.spawn_object("MTNK", "Americans", 13, 10, 0, &rules)
            .unwrap();
        sim
    };
    let (mut sparked, mut plain) = (world(), world());
    spawn_effect_particle_system(
        &mut sparked.substrate,
        &sparked.interner,
        &mut sparked.terrain_objects,
        &mut sparked.native_unique_ids,
        &mut sparked.lifecycle_test_events,
        &mut sparked.projectiles,
        &mut sparked.waves,
        &sparked.effect_anims,
        sparked.map.resolved_terrain.as_ref(),
        &sparked.map.shared_cell_dummy,
        sparked.map.smudge_grid.as_ref(),
        &mut sparked.alpha_shapes,
        rules.ps_type_id_by_name("SparkSys").unwrap(),
        glam::IVec3::new(13 * 256 + 128, 10 * 256 + 128, 0),
        None,
        None,
        glam::IVec3::ZERO,
        None,
        &rules,
    );
    let mut sparks = 0usize;
    for _ in 0..3 {
        assert_eq!(sparked.state_hash(), plain.state_hash());
        assert_eq!(
            rng_views(
                &sparked.scenario_rng,
                &sparked.main_rng,
                &sparked.mapgen_rng
            )
            .scenario,
            rng_views(&plain.scenario_rng, &plain.main_rng, &plain.mapgen_rng).scenario
        );
        for sim in [&mut sparked, &mut plain] {
            sim.advance_tick(&[], Some(&rules), None, None, 67);
        }
        sparks = sparks.max(
            sparked
                .particle_systems()
                .presented_systems()
                .map(|(_, system)| system.particles().len())
                .sum(),
        );
    }
    assert_eq!(sparked.state_hash(), plain.state_hash());
    assert!(sparks > 0, "the presentation system ran");
}

/// Ares TechnoClass_FireEBolt (Ares.dll 10056350) and EBolt_Fire_Particles
/// (100562C0): a 6FD460 bolt carries its weapon's Bolt.Color1..3 and spawns
/// Bolt.ParticleSystem instead of DefaultSparkSystem; `none` spawns nothing.
#[test]
fn ares_bolt_keys_choose_colors_and_spark_system() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
        "[InfantryTypes]\n0=ZAPPER\n1=MARK\n[ZAPPER]\nPrimary=ZAP\nSecondary=OFF\n[MARK]\n\
         [CombatDamage]\nDefaultSparkSystem=SPARKSYS\n\
         [ParticleSystems]\n0=SPARKSYS\n1=BOLTSYS\n[SPARKSYS]\n[BOLTSYS]\n\
         [ZAP]\nIsElectricBolt=yes\nBolt.Color2=1,2,3\nBolt.ParticleSystem=BOLTSYS\n\
         [OFF]\nIsElectricBolt=yes\nBolt.ParticleSystem=none\n",
    ))
    .unwrap();
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 11);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let source = sim
        .spawn_object("ZAPPER", "Americans", 16, 16, 64, &rules)
        .unwrap();
    let target = sim
        .spawn_object("MARK", "Russians", 18, 16, 0, &rules)
        .unwrap();
    let mut fire = |weapon: &str| {
        sim.lifecycle_outputs.clear_for_test();
        let before = sim.particle_systems().len();
        electric_bolt::create(
            &mut sim.substrate,
            &sim.interner,
            &mut sim.terrain_objects,
            &mut sim.main_rng,
            &mut sim.native_unique_ids,
            &mut sim.lifecycle_outputs,
            &mut sim.lifecycle_test_events,
            &mut sim.projectiles,
            &mut sim.waves,
            &sim.effect_anims,
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy,
            sim.map.smudge_grid.as_ref(),
            &mut sim.alpha_shapes,
            sim.session.binary_frame(),
            &rules,
            source,
            crate::sim::projectile::ProjectileTarget::Entity(target),
            rules.weapon(weapon).unwrap(),
            ProjectileCoord::new(4096, 4096, 0),
            None,
            None,
        );
        let [LifecycleOutput::ElectricBoltCreated(birth)] = sim.lifecycle_outputs.as_slice() else {
            panic!("one bolt");
        };
        let colors = birth.colors;
        let spawned: Vec<_> = sim
            .particle_systems()
            .iter()
            .skip(before)
            .map(|(_, system)| system.type_id())
            .collect();
        (colors, spawned)
    };
    assert_eq!(
        fire("ZAP"),
        (
            [None, Some([1, 2, 3]), None],
            vec![rules.ps_type_id_by_name("BOLTSYS").unwrap()]
        )
    );
    assert_eq!(fire("OFF"), ([None; 3], Vec::new()));
}
