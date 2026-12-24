//! Original Bullet4666E0 trailer constructor and independent Anim lifetime.
//! Native witnesses supply an in-flight Bullet boundary for exact headers and
//! Anim lifetimes. Scalable fixtures also exercise actual UnitTarget/Direct
//! FireAt, shared expiry and load normalization. Release profiles cover SUB.

use super::{Simulation, techno_ai::ObjectAiCtx};
use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
fn only_bubble(sim: &Simulation) -> u64 {
    let ids: Vec<_> = sim
        .substrate
        .anims
        .iter()
        .filter_map(|(id, anim)| {
            (sim.interner.resolve(anim.type_id()) == "BBBLELRG").then_some(*id)
        })
        .collect();
    assert_eq!(ids.len(), 1);
    ids[0]
}

/// Authored Scalable+Trailer combination through the real Unit FireAt
/// receiver. Original Unit741439 enrolls each returned Bullet; InitScalable
/// 46B280 updates this retained type's cadence at the eighth live member.
/// This is not a stock Medusa visual claim (its Trailer is null).
fn scalable_unit_scene(shots: usize) -> Option<(Simulation, RuleSet, u64, u64)> {
    // Four tests start from this patched load, so it is read once.
    let fixture = crate::test_fixture::once_per_process("scalable Cannon Battle rules", || {
        crate::rules::retail_ini_fixture::retail_battle_rules_with_map_patch(&IniFile::from_str(
            "[Cannon]\nImage=SUBT\nScalable=yes\n",
        ))
    })?
    .with_fresh_serial();
    let (_, assets) = crate::rules::retail_ini_fixture::retail_assets().unwrap();
    let mut rules = fixture.rules;
    assert_eq!(rules.object("MTNK").unwrap().primary(), Some("105mm"));
    assert_eq!(
        rules.weapon("105mm").unwrap().projectile.as_deref(),
        Some("Cannon")
    );
    let kind = rules.projectile("Cannon").unwrap();
    assert!(kind.scalable);
    assert_eq!(kind.trailer.as_deref(), Some("BBBLELRG"));
    assert_eq!(kind.spawn_delay, 3);
    let roots = crate::rules::effect_asset_catalog::anim_class_roots(&rules);
    rules.bind_anim_class_assets(&roots, &assets, "TEM", "TEMPERATE");

    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 31);
    let tank = sim
        .spawn_object("MTNK", "Americans", 10, 20, 0, &rules)
        .unwrap();
    let target = sim
        .spawn_object("MTNK", "Russians", 13, 20, 0, &rules)
        .unwrap();
    // Native70BCB0 aims through live TarCom independently of FireAt's
    // explicit target. A direct mission call starts after this assignment.
    sim.assign_target_represented(
        tank,
        Some(crate::sim::combat::TargetKind::Entity(target)),
        &rules,
        &mut super::FrameEffects::default(),
    )
    .unwrap();
    for _ in 0..shots {
        let before = sim.projectiles.len();
        sim.commit_fire_visit(
            crate::sim::combat::world_fire::FireVisit::Direct {
                id: tank,
                target: crate::sim::combat::TargetKind::Entity(target),
                weapon_index: 0,
            },
            &rules,
            None,
            &mut super::FrameEffects::default(),
        );
        assert_eq!(
            sim.projectiles.len(),
            before + 1,
            "each actual FireAt returned a Bullet"
        );
    }
    assert!(
        sim.substrate
            .anims
            .iter()
            .all(|(_, anim)| { sim.interner.resolve(anim.type_id()) != "BBBLELRG" })
    );
    Some((sim, rules, tank, target))
}

#[test]
fn scalable_unit_shots_emit_a_real_trailer_on_the_shared_eighth_member_cadence() {
    let Some((mut sim, rules, _, _)) = scalable_unit_scene(8) else {
        return;
    };
    let ids: Vec<_> = sim.projectiles.iter().map(|(&id, _)| id).collect();
    assert_eq!(sim.projectiles.scalable_members(), ids);
    let kind = sim.interner.get("Cannon").unwrap();
    assert_eq!(sim.projectiles.scaled_spawn_delay(kind), 4);
    let (&bullet, projectile) = sim.projectiles.iter().next().unwrap();
    let origin = projectile.position();
    sim.session.set_binary_frame_for_test(4);
    sim.object_ai_visit_one_with_effects(bullet, &rules, &mut ObjectAiCtx::default());
    let bubble = only_bubble(&sim);
    let position = sim.anim(bubble).unwrap().world_coord();
    assert_eq!(
        [position.x, position.y, position.z],
        [origin.x, origin.y, origin.z],
        "the real Anim constructor receives pre-flight Location"
    );
    assert!(sim.substrate.logic.as_slice().contains(&bubble));
    assert_ne!(sim.projectiles.get(bullet).unwrap().position(), origin);
}

#[test]
fn scalable_unit_target_and_direct_share_enrollment_but_failed_launch_does_not() {
    let Some((mut sim, rules, tank, target)) = scalable_unit_scene(0) else {
        return;
    };
    let source = sim.substrate.entities.get_mut(tank).unwrap();
    source.body_facing.snap(0x4000, 0);
    source.barrel_facing.as_mut().unwrap().snap(0x4000, 0);
    sim.commit_fire_visit(
        crate::sim::combat::world_fire::FireVisit::UnitTarget(tank),
        &rules,
        None,
        &mut super::FrameEffects::default(),
    );
    let ids: Vec<_> = sim.projectiles.iter().map(|(&id, _)| id).collect();
    assert_eq!(
        ids.len(),
        1,
        "the actual UnitTarget admission fires one shot"
    );
    assert_eq!(sim.projectiles.scalable_members(), ids);
    //70BCB0's null TarCom aim is zero, independently of Direct's target;
    // this exact supplied history previously demonstrated failed arc launch.
    sim.assign_target_represented(tank, None, &rules, &mut super::FrameEffects::default())
        .unwrap();
    sim.commit_fire_visit(
        crate::sim::combat::world_fire::FireVisit::Direct {
            id: tank,
            target: crate::sim::combat::TargetKind::Entity(target),
            weapon_index: 0,
        },
        &rules,
        None,
        &mut super::FrameEffects::default(),
    );
    assert_eq!(sim.projectiles.len(), 1);
    assert_eq!(
        sim.projectiles.scalable_members(),
        ids,
        "a null returned Bullet cannot enroll"
    );
}
