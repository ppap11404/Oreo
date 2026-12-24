//! Original executable state continuations, separate from the ordinary shot test.

use super::*;
// Ares CreateWave swaps the constructor's coordinates (ares_wave tests).
/// `75EA59`: `(46_341, 46_341)` wraps the native square to 9,266, so the
/// constructor reads 96 leptons and rejects the wave; the true square is
/// 65,536 and the wave is live.
#[test]
fn vera_only_wave_construction_uses_the_true_square() {
    let source = ProjectileCoord::new(0, 0, 0);
    let target = ProjectileCoord::new(46_341, 46_341, 0);
    let wave = Wave::new(3, source, target);
    assert!(!wave.constructor_distance_is_live(false));
    assert!(wave.constructor_distance_is_live(true));
}

/// NPatch bug-fix item 14 (#2944): a wave remembers FireAt's weapon index;
/// its geometry anchor reads that slot instead of the hardcoded primary.
/// Stock keeps the primary and leaves the field unset (and unhashed).
#[test]
fn npatch_a_secondary_sonic_wave_reads_the_emitting_weapon() {
    use crate::rules::ini_parser::IniFile;
    use crate::rules::ruleset::RuleSet;
    use crate::sim::world::Simulation;

    let mut rules = RuleSet::from_ini(&IniFile::from_str(
        "[WeaponTypes]\n0=Ping\n1=LoudPing\n[ProjectileTypes]\n0=SonicP\n[VehicleTypes]\n0=SONIC\n1=MTNK\n\
         [MTNK]\nStrength=300\nArmor=heavy\n\
         [SONIC]\nStrength=300\nArmor=light\nPrimary=Ping\nSecondary=LoudPing\n\
         [Ping]\nDamage=10\nROF=30\nRange=8\nWarhead=Sonic\nIsSonic=yes\nAmbientDamage=10\nProjectile=SonicP\n\
         [LoudPing]\nDamage=90\nROF=30\nRange=8\nWarhead=Sonic\nIsSonic=yes\nAmbientDamage=90\nProjectile=SonicP\n\
         [SonicP]\nSonic=yes\n\
         [Warheads]\n0=Sonic\n[Sonic]\nVersus=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
    ))
    .unwrap();
    let mut sim = Simulation::with_seed(5);
    crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
    for (name, index) in [("Americans", 0i32), ("Russians", 1i32)] {
        let house = sim.intern(name);
        sim.houses_mut_for_test()
            .register(crate::sim::house_state::HouseState::new(
                house,
                index,
                None,
                index == 0,
                10_000,
                10,
            ));
    }
    sim.intern_rule_type_ids(&rules);
    sim.resolve_type_handles(&rules);
    let source = sim
        .spawn_object("SONIC", "Americans", 10, 10, 0, &rules)
        .unwrap();
    let target = sim
        .spawn_object("MTNK", "Russians", 14, 10, 0, &rules)
        .unwrap();
    sim.substrate
        .entities
        .get_mut(source)
        .unwrap()
        .attack_target
        .set_for_test(Some(TargetKind::Entity(target)));
    let secondary: i32 = 1;
    let (fire, primary_anchor) = {
        let owner = sim.substrate.entities.get(source).unwrap();
        let object = sim.interner.object_type(owner.type_ref(), &rules).unwrap();
        let source_ref = crate::sim::combat::fire_coord::FireSource::of_entity(owner);
        let fire = crate::sim::combat::fire_coord::fire_coordinate(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            sim.session.binary_frame(),
            &rules,
            &source_ref,
            object,
            secondary,
            0,
            crate::rules::flh::Flh::default(),
        );
        let primary = crate::sim::combat::fire_coord::fire_coordinate(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            sim.session.binary_frame(),
            &rules,
            &source_ref,
            object,
            0,
            0,
            crate::rules::flh::Flh::default(),
        );
        (fire.coord, primary.coord)
    };
    let mut event = crate::sim::world::SimFireEvent::for_test(source);
    event.weapon_id = sim.intern("LoudPing");
    event.target = TargetKind::Entity(target);
    event.fire_coord = fire;

    sim.commit_fired_wave(&rules, &event, 3, secondary);
    let wave = sim.waves.get(sim.active_wave_id(source).unwrap()).unwrap();
    assert_eq!(wave.emitting_weapon_index(), None, "stock keeps no slot");
    assert_eq!(
        [wave.target().x, wave.target().y],
        [primary_anchor.x, primary_anchor.y],
        "stock geometry reads the primary"
    );

    rules.set_npatch_fixes_for_test(true);
    let mut npatch = Simulation::with_seed(5);
    crate::sim::arena_fixture::flat_arena(&mut npatch, &rules);
    for (name, index) in [("Americans", 0i32), ("Russians", 1i32)] {
        let house = npatch.intern(name);
        npatch
            .houses_mut_for_test()
            .register(crate::sim::house_state::HouseState::new(
                house,
                index,
                None,
                index == 0,
                10_000,
                10,
            ));
    }
    npatch.intern_rule_type_ids(&rules);
    npatch.resolve_type_handles(&rules);
    let source2 = npatch
        .spawn_object("SONIC", "Americans", 10, 10, 0, &rules)
        .unwrap();
    let target2 = npatch
        .spawn_object("MTNK", "Russians", 14, 10, 0, &rules)
        .unwrap();
    npatch
        .substrate
        .entities
        .get_mut(source2)
        .unwrap()
        .attack_target
        .set_for_test(Some(TargetKind::Entity(target2)));
    let (fire2, secondary_anchor) = {
        let owner2 = npatch.substrate.entities.get(source2).unwrap();
        let object2 = npatch
            .interner
            .object_type(owner2.type_ref(), &rules)
            .unwrap();
        let source_ref = crate::sim::combat::fire_coord::FireSource::of_entity(owner2);
        let fire = crate::sim::combat::fire_coord::fire_coordinate(
            &npatch.substrate.entities,
            &npatch.interner,
            &npatch.terrain_objects,
            npatch.map.resolved_terrain.as_ref(),
            npatch.session.binary_frame(),
            &rules,
            &source_ref,
            object2,
            secondary,
            0,
            crate::rules::flh::Flh::default(),
        );
        let anchor = crate::sim::combat::fire_coord::fire_coordinate(
            &npatch.substrate.entities,
            &npatch.interner,
            &npatch.terrain_objects,
            npatch.map.resolved_terrain.as_ref(),
            npatch.session.binary_frame(),
            &rules,
            &source_ref,
            object2,
            secondary,
            0,
            crate::rules::flh::Flh::default(),
        );
        (fire.coord, anchor.coord)
    };
    let mut event2 = crate::sim::world::SimFireEvent::for_test(source2);
    event2.weapon_id = npatch.intern("LoudPing");
    event2.target = TargetKind::Entity(target2);
    event2.fire_coord = fire2;
    npatch.commit_fired_wave(&rules, &event2, 3, secondary);
    let wave2 = npatch
        .waves
        .get(npatch.active_wave_id(source2).unwrap())
        .unwrap();
    assert_eq!(
        wave2.emitting_weapon_index(),
        Some(1),
        "the wave keeps its slot"
    );
    assert_eq!(
        [wave2.target().x, wave2.target().y],
        [secondary_anchor.x, secondary_anchor.y],
        "secondary FLH anchor"
    );
}
