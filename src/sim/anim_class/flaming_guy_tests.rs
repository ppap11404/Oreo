//! Original FLAMEGUY component histories plus the stock OilExplosion producer.
//! Register this as a child of `flaming_guy`, keeping production helpers private.

use crate::sim::world::FrameEffects;
use crate::sim::world::intern_rule_type_ids;
#[test]
#[ignore = "slow; CI runs it"]
fn stock_oil_derrick_death_weapon_produces_a_running_flameguy_in_master_frames() {
    use crate::sim::command::{Command, CommandEnvelope};
    use crate::sim::world::TickLane;

    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let mut rules = retail.rules;
    let (_, assets) = crate::rules::retail_ini_fixture::retail_assets().unwrap();
    let roots = crate::rules::effect_asset_catalog::anim_class_roots(&rules);
    rules.bind_anim_class_assets(&roots, &assets, "TEM", "TEMPERATE");
    rules.bind_scheduler_anim_assets(
        &rules
            .general
            .damage_fire_types
            .iter()
            .map(|anim| anim.name.clone())
            .collect::<Vec<_>>(),
        &assets,
        "TEM",
        "TEMPERATE",
    );
    rules.bind_effect_assets(&assets, "TEM", "TEMPERATE");
    assert_eq!(
        rules.object("CAOILD").unwrap().death_weapon.as_deref(),
        Some("OilExplosion")
    );
    assert_eq!(
        rules.weapon("OilExplosion").unwrap().warhead.as_deref(),
        Some("OilExplosionWH")
    );
    assert_eq!(rules.warhead("OilExplosionWH").unwrap().inf_death, 4);
    assert_eq!(rules.general.infantry_death_anim(4), Some("FLAMEGUY"));
    let runner = rules.art().anim_runtime_config("FLAMEGUY").unwrap();
    assert!(runner.is_flaming_guy && runner.running_frames > 0);

    let mut sim = crate::sim::arena_fixture::rival_arena_with_size(&rules, 2466, 64);
    // This encounter uses two human-controlled opponents.
    let opponent = sim.interner.intern("Russians");
    sim.houses
        .get_mut(&opponent)
        .unwrap()
        .set_is_human_for_test(true);
    sim.houses
        .get_mut(&opponent)
        .unwrap()
        .set_player_control_for_test(true);
    sim.fog = crate::sim::vision::FogState::new(64, 64);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    sim.resolve_rule_animation_lists(&rules);
    let planter = sim
        .spawn_object("TANY", "Americans", 30, 32, 0, &rules)
        .unwrap();
    let oil = sim
        .spawn_object("CAOILD", "Russians", 32, 32, 0, &rules)
        .unwrap();
    let infantry = sim
        .spawn_object("E1", "Americans", 31, 32, 0, &rules)
        .unwrap();
    for (house, x, y) in [("Americans", 4, 4), ("Russians", 58, 58)] {
        sim.spawn_object("TRUCKA", house, x, y, 0, &rules).unwrap();
    }
    let owner = sim.substrate.entities.get(planter).unwrap().owner();
    sim.session.set_current_house_for_test(Some(owner));
    sim.fog.mark_visible_for_owner(owner, 32, 32);
    sim.queue_command(CommandEnvelope::new(
        owner,
        1,
        Command::Attack {
            attacker_id: planter,
            target_id: oil,
        },
    ));
    let mut first_runner = None;
    let mut moved = false;
    for _ in 0..2400 {
        let commands = sim.take_due_commands();
        let output = sim
            .advance_app_frame(
                &commands,
                &rules,
                33,
                TickLane::Ordinary,
                &mut FrameEffects::default(),
            )
            .expect("ordinary oil combat frame");
        assert!(output.tick.frame_committed);
        if first_runner.is_none() {
            first_runner = sim.anims().find_map(|(id, anim)| {
                (sim.interner.resolve(anim.type_id()) == "FLAMEGUY")
                    .then_some((*id, anim.world_coord))
            });
        }
        if let Some((id, origin)) = first_runner {
            if let Some(anim) = sim.anim(id) {
                moved |= anim.world_coord != origin;
            } else if moved {
                break;
            }
        }
    }
    let actor_state = |id| {
        sim.substrate.entities.get(id).map(|actor| {
            (
                actor.health.current(),
                actor.lifecycle.object_alive(),
                format!("{:?}", actor.attack_target),
            )
        })
    };
    let (id, _) = first_runner.unwrap_or_else(|| {
        panic!(
            "stock OilExplosion must create FLAMEGUY: planter {:?}, oil {:?}, infantry {:?}",
            actor_state(planter),
            actor_state(oil),
            actor_state(infantry),
        )
    });
    assert!(
        sim.substrate
            .entities
            .get(oil)
            .is_none_or(|e| !e.lifecycle.object_alive())
    );
    assert!(
        sim.substrate
            .entities
            .get(infantry)
            .is_none_or(|e| !e.lifecycle.object_alive())
    );
    assert!(
        moved,
        "the ordinary LogicVector must move its retained FLAMEGUY"
    );
    assert!(
        sim.anim(id).is_none(),
        "the runner must naturally expire and drain"
    );
}
