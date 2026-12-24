//! Stock TERROR FireAt through the existing synchronous receiver and death owners.

use super::{FrameEffects, Simulation};
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::{TargetKind, world_fire::FireVisit};
use crate::sim::world::command_schedule::queue_command;
use crate::sim::world::command_schedule::take_due_commands;
use crate::sim::world::sim_construction::intern_rule_type_ids;
use crate::sim::world::sim_construction::resolve_rule_animation_lists;
use crate::sim::world::sim_construction::resolve_type_handles;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::world_spawn::spawn_object_limbo_at_height;

struct TerrorScene {
    rules: RuleSet,
    sim: Simulation,
    source: u64,
    target: u64,
}

fn retail_scene() -> Option<TerrorScene> {
    let mut rules = crate::rules::retail_ini_fixture::retail_battle_rules()?.rules;
    let (_, assets) = crate::rules::retail_ini_fixture::retail_assets().unwrap();
    let mut roots = crate::rules::effect_asset_catalog::tolerant_anim_class_roots(&rules);
    roots.extend(
        rules
            .general
            .damage_fire_types
            .iter()
            .map(|anim| anim.name.clone()),
    );
    rules.bind_anim_class_assets(&roots, &assets, "TEM", "TEMPERATE");
    rules.bind_effect_assets(&assets, "TEM", "TEMPERATE");
    let object = rules.object("TERROR").unwrap();
    assert_eq!(object.strength, 75);
    assert_eq!(object.primary(), Some("TerrorBomb"));
    assert_eq!(object.death_weapon.as_deref(), Some("TerrorBomb"));
    assert!(rules.weapon("TerrorBomb").unwrap().suicide);
    assert_eq!(rules.bridge_warheads.c4_name, "Super");

    // Declared flat admitted-world prior. Both actors and their effects use
    // retail definitions; the separate app captures use the authored Cuba map.
    let mut sim = Simulation::with_seed(31);
    crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
    for (name, human) in [("Confederation", true), ("Americans", false)] {
        let id = sim.interner.intern(name);
        let side = rules.country_side_index_raw(name).unwrap();
        sim.houses
            .register(crate::sim::house_state::HouseState::new(
                id,
                side,
                Some(id),
                human,
                10_000,
                10,
            ));
    }
    intern_rule_type_ids(&mut sim.interner, &rules);
    resolve_type_handles(&mut sim.interner, &mut sim.rule_handles, &rules);
    resolve_rule_animation_lists(
        &mut sim.interner,
        &mut sim.bridge_explosions,
        &mut sim.metallic_debris,
        &rules,
    );
    let target = sim
        .spawn_object("GAPOWR", "Americans", 10, 10, 0, &rules)
        .unwrap();
    let held_source = spawn_object_limbo_at_height(
        &mut sim.substrate,
        &mut sim.interner,
        &sim.session,
        &sim.object_placement_scope,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.houses,
        &mut sim.planning,
        "TERROR",
        "Confederation",
        9,
        10,
        0,
        0,
        &rules,
    )
    .unwrap();
    // Match the original Unlimbo request, rather than asking the grid API
    // for its different cell-center input and randomly selected subcell.
    let source = sim
        .reveal_constructed_object_at_coord_with_overlay_context(
            held_source,
            crate::sim::components::DriveCoord {
                x: 2496,
                y: 2752,
                z: 0,
            },
            0,
            super::PlacementEvidence::EvaluateMark,
            &rules,
            None,
            &mut FrameEffects::default(),
        )
        .unwrap();
    let owner = sim.substrate.entities.get(source).unwrap().owner();
    sim.session.set_current_house_for_test(Some(owner));
    for y in 10..12 {
        for x in 10..12 {
            sim.fog.mark_visible_for_owner(owner, x, y);
        }
    }
    Some(TerrorScene {
        rules,
        sim,
        source,
        target,
    })
}

#[test]
fn ordinary_terror_attack_finishes_die2_and_retires_its_source() {
    use crate::sim::command::{Command, CommandEnvelope};

    let Some(mut scene) = retail_scene() else {
        return;
    };
    // Stock power plants keep both houses alive under ShortGame while the
    // source's own death sequence runs. Neither has a weapon.
    for (name, house, cell) in [
        ("NAPOWR", "Confederation", (4, 4)),
        ("GAPOWR", "Americans", (27, 27)),
    ] {
        scene
            .sim
            .spawn_object(name, house, cell.0, cell.1, 0, &scene.rules)
            .unwrap();
    }
    let source = scene.sim.substrate.entities.get(scene.source).unwrap();
    let owner = source.owner();
    let rearm = source.seldom.rearm_timer;
    let last_fire = scene
        .sim
        .substrate
        .entities
        .last_fire_frame(scene.source)
        .unwrap();
    queue_command(
        &scene.sim.session,
        &mut scene.sim.pending_commands,
        &scene.sim.local_commands,
        &scene.sim.dispatch_reserved_slots,
        &mut scene.sim.frame_command_admissions,
        scene.sim.replaying_recorded_commands,
        CommandEnvelope::new(
            owner,
            1,
            Command::Attack {
                attacker_id: scene.source,
                target_id: scene.target,
            },
        ),
    );
    let mut saw_die2 = false;
    let mut retired = false;
    for _ in 0..100 {
        let commands = take_due_commands(&scene.sim.session, &mut scene.sim.pending_commands);
        let output = scene
            .sim
            .advance_app_frame(
                &commands,
                &scene.rules,
                33,
                super::TickLane::Ordinary,
                &mut FrameEffects::default(),
            )
            .unwrap();
        assert!(output.tick.frame_committed);
        assert!(
            !scene.sim.houses.get(&owner).unwrap().is_defeated(),
            "ordinary source cleanup must not be a house-defeat removal"
        );
        assert!(
            output
                .fire_events
                .iter()
                .all(|shot| shot.attacker_id != scene.source),
            "Suicide has no ordinary outgoing shot"
        );
        match scene.sim.substrate.entities.get(scene.source) {
            Some(source) if source.health.current() == 0 => {
                saw_die2 = true;
                assert!(!source.death.is_dying() && source.lifecycle.object_alive());
                assert_eq!(source.mission_leaf.as_infantry().unwrap().doing(), 12);
                assert_eq!(source.seldom.rearm_timer, rearm);
                assert_eq!(
                    scene
                        .sim
                        .substrate
                        .entities
                        .last_fire_frame(scene.source)
                        .unwrap()
                        .frame(),
                    last_fire.frame()
                );
                assert!(source.attack_target.target().is_none());
            }
            Some(source) => assert_eq!(source.health.current(), 75),
            None => {
                retired = true;
                break;
            }
        }
    }
    assert!(
        saw_die2,
        "the fatal receiver must retain the ordinary Die2 sequence"
    );
    assert!(
        retired,
        "the sequence must finish through ordinary UnInit and retirement"
    );
    assert!(
        scene.sim.substrate.anims.iter().any(|(_, anim)| {
            let name = scene.sim.interner.resolve(anim.type_id());
            scene
                .rules
                .general
                .dead_bodies
                .iter()
                .any(|body| body == name)
        }),
        "the completed sequence must leave its retail corpse"
    );
    assert!(
        scene
            .sim
            .substrate
            .entities
            .get(scene.target)
            .unwrap()
            .health
            .current()
            > 0
    );
}

#[test]
fn direct_and_ordinary_suicide_blasts_report_building_loss() {
    for direct in [true, false] {
        assert_suicide_blast_reports_building_loss(direct);
    }
}

fn assert_suicide_blast_reports_building_loss(direct: bool) {
    use crate::sim::combat::{EntityDamageEvent, RAD_NO_ATTACKER, ReceiverCallFlags};
    use crate::sim::command::{Command, CommandEnvelope};

    let Some(mut scene) = retail_scene() else {
        return;
    };
    // The target entered Logic before its attacker: a later target AI visit
    // cannot accidentally supply the firing caller's missing notification.
    // The same stock receiver reaches a real wounded target. No HP field
    // write or replacement damage/death producer supplies the outcome.
    let c4 = scene
        .sim
        .interner
        .intern(&scene.rules.bridge_warheads.c4_name);
    scene.sim.commit_direct_damage_receiver(
        &scene.rules,
        None,
        EntityDamageEvent::direct_receiver(
            scene.target,
            650,
            0,
            RAD_NO_ATTACKER,
            None,
            c4,
            ReceiverCallFlags {
                ignore_defenses: true,
                arg6: false,
            },
        ),
        &mut FrameEffects::default(),
    );
    assert_eq!(
        scene
            .sim
            .substrate
            .entities
            .get(scene.target)
            .unwrap()
            .health
            .current(),
        100
    );
    if direct {
        let receipt = scene.sim.commit_fire_visit(
            FireVisit::Direct {
                id: scene.source,
                target: TargetKind::Entity(scene.target),
                weapon_index: 0,
            },
            &scene.rules,
            None,
            &mut FrameEffects::default(),
        );
        assert!(
            scene
                .sim
                .substrate
                .entities
                .get(scene.target)
                .unwrap()
                .death
                .is_dying()
        );
        assert!(
            receipt.structure_destroyed,
            "nested DeathWeapon loss must reach its direct FireAt caller"
        );
        return;
    }
    for (name, house, cell) in [
        ("NAPOWR", "Confederation", (4, 4)),
        ("GAPOWR", "Americans", (27, 27)),
    ] {
        scene
            .sim
            .spawn_object(name, house, cell.0, cell.1, 0, &scene.rules)
            .unwrap();
    }
    let owner = scene
        .sim
        .substrate
        .entities
        .get(scene.source)
        .unwrap()
        .owner();
    queue_command(
        &scene.sim.session,
        &mut scene.sim.pending_commands,
        &scene.sim.local_commands,
        &scene.sim.dispatch_reserved_slots,
        &mut scene.sim.frame_command_admissions,
        scene.sim.replaying_recorded_commands,
        CommandEnvelope::new(
            owner,
            1,
            Command::Attack {
                attacker_id: scene.source,
                target_id: scene.target,
            },
        ),
    );
    let mut killed = false;
    for _ in 0..100 {
        let commands = take_due_commands(&scene.sim.session, &mut scene.sim.pending_commands);
        let output = scene
            .sim
            .advance_app_frame(
                &commands,
                &scene.rules,
                33,
                super::TickLane::Ordinary,
                &mut FrameEffects::default(),
            )
            .unwrap();
        if scene
            .sim
            .substrate
            .entities
            .get(scene.target)
            .is_none_or(|target| target.health.current() <= 0)
        {
            assert!(
                output.tick.destroyed_structure,
                "ordinary Infantry fire must publish the same-frame building loss"
            );
            killed = true;
            break;
        }
    }
    assert!(
        killed,
        "the ordinary Suicide blast must kill the wounded building"
    );
}

/// NPATCH (#2947): a `Suicide=` weapon in a non-primary slot still runs the
/// type's `DeathWeapon`. Native's death arm reads `CurrentWeaponNumber`, which
/// is 0 without a gunner, so an `Explodes=no` type only self-destructed and
/// left the target untouched. The fired slot counts under the switch; the
/// primary Terrorist and the IFV passenger keep their native single blast.
#[test]
fn npatch_a_secondary_suicide_weapon_triggers_the_death_weapon() {
    fn target_health(npatch: bool) -> i32 {
        let ini = "[CombatDamage]\nC4Warhead=SA\n\
                   [VehicleTypes]\n0=TEST\n\
                   [TEST]\nStrength=100\nArmor=heavy\nPrimary=Gun\nSecondary=Bomb\n\
                   Explodes=no\nDeathWeapon=Blast\n\
                   [Gun]\nDamage=5\nROF=100\nRange=8\nProjectile=InvisibleLow\nWarhead=SA\n\
                   [SA]\nVerses.heavy=100%\n\
                   [Bomb]\nDamage=10\nROF=100\nRange=8\nProjectile=InvisibleLow\nWarhead=SA\nSuicide=yes\n\
                   [Blast]\nDamage=100\nROF=100\nRange=8\nProjectile=InvisibleLow\nWarhead=BlastWH\n\
                   [BlastWH]\nCellSpread=2\nVerses.heavy=100%\n";
        let mut rules =
            RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(ini)).unwrap();
        rules.set_npatch_fixes_for_test(npatch);
        let mut sim = Simulation::with_seed(0x2947);
        crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
        for (index, (name, human)) in [("Americans", true), ("Russians", false)]
            .into_iter()
            .enumerate()
        {
            let id = sim.interner.intern(name);
            sim.houses
                .register(crate::sim::house_state::HouseState::new(
                    id,
                    index as u8,
                    None,
                    human,
                    10_000,
                    10,
                ));
        }
        sim.intern_rule_type_ids(&rules);
        sim.resolve_type_handles(&rules);
        sim.resolve_rule_animation_lists(&rules);
        let source = sim
            .spawn_object("TEST", "Americans", 10, 10, 0, &rules)
            .unwrap();
        let target = sim
            .spawn_object("TEST", "Russians", 11, 10, 0, &rules)
            .unwrap();
        let owner = sim.entities().get(source).unwrap().owner();
        sim.session.set_current_house_for_test(Some(owner));
        sim.commit_fire_visit(
            FireVisit::Direct {
                id: source,
                target: TargetKind::Entity(target),
                weapon_index: 1,
            },
            &rules,
            None,
            &mut FrameEffects::default(),
        );
        assert!(
            sim.entities()
                .get(source)
                .is_none_or(|source| source.death.is_dying()),
            "the suicide packet kills the firer"
        );
        sim.entities().get(target).unwrap().health.current()
    }
    assert_eq!(
        target_health(false),
        100,
        "stock leaves the target untouched"
    );
    assert!(
        target_health(true) < 100,
        "the fired secondary slot runs the death weapon under NPatch"
    );
}
