use super::*;
use crate::rules::ini_parser::IniFile;
#[test]
fn do_action_refuses_unchanged_and_uninterruptible_actions() {
    // Oracle astar_null rows: Doing 0 with request 0 leaves frame/timer alone.
    assert!(!do_action_admits(0, 0, false));
    assert!(do_action_admits(-1, 0, false));
    // Walk (3) is interruptible in the 0x7EAF7C table; Die1 (11) is not.
    assert!(do_action_admits(3, 0, false));
    assert!(!do_action_admits(11, 0, false));
    assert!(do_action_admits(11, 0, true));
    assert!(!do_action_admits(11, 11, true));
}

/// `FootClass::SetSpeedFraction @ 0x004D3710` retains the native double:
/// a Jumpjet at speed 30 braking by 3 reaches 3/30 and
/// 24/30, which the truncating native division leaves just below 0.1 and 0.8.
/// The clamp itself is checked against the original setter in
/// `components::tests::speed_fraction_setter_matches_the_original`.
#[test]
fn a_native_speed_fraction_retains_bits_below_its_thresholds() {
    let mut speed = crate::sim::components::FootSpeedState::default();
    let mut set = |bits: u64| {
        speed.set_speed_fraction_native_bits(bits);
        speed.native_applied_fraction().bits()
    };
    // 3/30 and 24/30 divided with truncation: one ulp below 0.1 and 0.8.
    let tenth = 0x3FB9_9999_9999_9999;
    let eight_tenths = 0x3FE9_9999_9999_9999;
    assert!(f64::from_bits(tenth) < 0.1 && f64::from_bits(eight_tenths) < 0.8);
    assert_eq!(set(tenth), tenth);
    assert_eq!(set(eight_tenths), eight_tenths);
    // Neither reads as above its threshold; the next step above does.
    let mut entity =
        crate::sim::game_entity::GameEntity::test_default(1, "JUMPJET", "Americans", 0, 0);
    entity.foot_speed.set_speed_fraction_native_bits(tenth);
    assert!(!entity.foot_speed.above_tenth());
    entity
        .foot_speed
        .set_speed_fraction_native_bits(eight_tenths);
    assert!(!entity.foot_speed.above_eight_tenths());
    entity
        .foot_speed
        .set_speed_fraction_native_bits((4.0f64 / 30.0).to_bits());
    assert!(entity.foot_speed.above_tenth());
    entity
        .foot_speed
        .set_speed_fraction_native_bits((26.0f64 / 30.0).to_bits());
    assert!(entity.foot_speed.above_eight_tenths());
}

/// An infantryman of a type with all 42 native records of six frames, his
/// action `doing` at stage 7 (its loop over), the prone byte and fear given,
/// Health 100, standing at frame 100.
fn finished_loop(doing: i32, prone: bool, fear: u16) -> Option<(Simulation, RuleSet, u64)> {
    let ini = IniFile::from_str(
        "[InfantryTypes]\n0=E1\n[E1]\nStrength=100\nSpeed=4\nCrawls=yes\n\
         Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}\nMovementZone=Infantry\n",
    );
    let mut text = String::from("[E1]\nSequence=SuppliedSequence\n[SuppliedSequence]\n");
    for name in crate::rules::infantry_sequence::NATIVE_SEQUENCE_NAMES {
        text.push_str(&format!("{name}=0,6,0\n"));
    }
    let art = IniFile::from_str(&text);
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
    rules.replace_art_registry_for_test(crate::rules::art_data::ArtRegistry::from_ini(&art));
    let mut sim = Simulation::with_seed(0);
    sim.session.set_binary_frame_for_test(100);
    let house = sim.interner.intern("Americans");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            house, 0, None, true, 0, 10,
        ));
    let id = sim
        .construct_object_limbo_at_height(
            "E1",
            "Americans",
            10,
            10,
            0,
            0,
            &rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .expect("infantryman");
    let (entity, stage) = sim.substrate.entities.get_mut_with_stage(id).unwrap();
    entity.lifecycle.set_in_limbo_for_test(false);
    entity.health.set_for_test(100);
    let infantry = entity.infantry.as_mut().unwrap();
    infantry.set_is_prone_for_test(prone);
    infantry.set_fear_level_for_test(fear);
    entity
        .mission_leaf
        .set_infantry_doing_verified(doing)
        .ok()?;
    *stage = crate::sim::stage::StageClass::from_native_fixture(
        7,
        0,
        crate::sim::timer::CdTimer::from_raw(17, 91),
        92,
        0,
    );
    Some((sim, rules, id))
}

/// Phase 3 keeps an infantryman whose action's loop is over on its
/// parallel plan when the default arm's request is one `Do_Action` refuses
/// (`combat::parallel_fire`, the default arm). For every action that ends
/// in the default arm, standing and lying down, calm and panicking: where
/// [`forced_do_action_refused`] answers a refusal, the sequencer leaves the
/// world's hash as it was; where it answers none, the sequencer starts
/// another action.
#[test]
fn a_default_arm_refusal_answers_as_the_sequencer_acts() {
    let (mut refused, mut started) = (0, 0);
    for doing in 0..crate::rules::infantry_sequence::NATIVE_SEQUENCE_NAMES.len() as i32 {
        if !sequencer_takes_default_arm(doing) {
            continue;
        }
        for prone in [false, true] {
            for fear in [0, 250] {
                let Some((mut sim, rules, id)) = finished_loop(doing, prone, fear) else {
                    continue;
                };
                let actor = sim.substrate.entities.get(id).unwrap();
                let sequences = sim.interner.animation_sequence_in_category(
                    actor.type_ref(),
                    crate::rules::object_type::ObjectCategory::Infantry,
                    &rules,
                );
                let object = sim.interner.object_type(actor.type_ref(), &rules).unwrap();
                let DefaultArm::Request(requested) = default_arm_request(actor, doing) else {
                    panic!("Doing {doing}: no designator here");
                };
                let answer = forced_do_action_refused(
                    actor,
                    sequences,
                    object.movement_zone,
                    object.crawls,
                    fear,
                    || {
                        crate::sim::movement::air_movement::is_high_flying(
                            actor,
                            sim.map.resolved_terrain.as_ref(),
                            Some((&rules, &sim.interner)),
                        )
                    },
                    requested,
                );
                let before = sim.state_hash();
                let uninit = sim.infantry_sequencer(
                    id,
                    &rules,
                    &mut crate::sim::world::FrameEffects::default(),
                );
                assert!(!uninit, "Doing {doing}");
                let now = sim.substrate.entities.get(id).unwrap();
                let now_doing = now.mission_leaf.as_infantry().unwrap().doing();
                let case = format!("Doing {doing}, prone {prone}, fear {fear}");
                match answer {
                    Some(true) => {
                        refused += 1;
                        assert_eq!(sim.state_hash(), before, "{case}");
                        assert_eq!(now_doing, doing, "{case}");
                    }
                    Some(false) => {
                        started += 1;
                        assert_ne!(sim.state_hash(), before, "{case}");
                    }
                    None => panic!("{case}: neither amphibious nor a slave"),
                }
            }
        }
    }
    assert!(
        refused >= 4 && started >= 20,
        "{refused} refused, {started} started"
    );
}

/// [`forced_do_action_refused`] answers as `Do_Action` acts on the moving
/// requests too, which the default arm makes while the man walks: Walk and
/// Crawl asked by force of every action, standing and lying down, calm and
/// at fear 250, where Walk becomes Panic (`0x0051D8F5`). Where it answers a
/// refusal, `Do_Action` refuses and leaves the world's hash as it was;
/// where it answers none, `Do_Action` takes the action.
#[test]
fn a_forced_walk_or_crawl_refusal_answers_as_do_action_acts() {
    let (mut refused, mut taken, mut panicked) = (0, 0, 0);
    for doing in 0..crate::rules::infantry_sequence::NATIVE_SEQUENCE_NAMES.len() as i32 {
        for requested in [DO_WALK, DO_CRAWL] {
            for prone in [false, true] {
                for fear in [0, 250] {
                    let Some((mut sim, rules, id)) = finished_loop(doing, prone, fear) else {
                        continue;
                    };
                    let actor = sim.substrate.entities.get(id).unwrap();
                    let sequences = sim.interner.animation_sequence_in_category(
                        actor.type_ref(),
                        crate::rules::object_type::ObjectCategory::Infantry,
                        &rules,
                    );
                    let object = sim.interner.object_type(actor.type_ref(), &rules).unwrap();
                    let answer = forced_do_action_refused(
                        actor,
                        sequences,
                        object.movement_zone,
                        object.crawls,
                        fear,
                        || {
                            crate::sim::movement::air_movement::is_high_flying(
                                actor,
                                sim.map.resolved_terrain.as_ref(),
                                Some((&rules, &sim.interner)),
                            )
                        },
                        requested,
                    );
                    let before = sim.state_hash();
                    let case =
                        format!("Doing {doing}, asked {requested}, prone {prone}, fear {fear}");
                    let taken_now = sim
                        .infantry_do_action(id, requested, true, &rules)
                        .unwrap_or_else(|error| panic!("{case}: {error}"));
                    match answer {
                        Some(true) => {
                            refused += 1;
                            assert!(!taken_now, "{case}");
                            assert_eq!(sim.state_hash(), before, "{case}");
                        }
                        Some(false) => {
                            taken += 1;
                            assert!(taken_now, "{case}");
                            let now = sim.substrate.entities.get(id).unwrap();
                            let now_doing = now.mission_leaf.as_infantry().unwrap().doing();
                            panicked += usize::from(now_doing == DO_PANIC && requested == DO_WALK);
                        }
                        None => panic!("{case}: neither amphibious nor a slave"),
                    }
                }
            }
        }
    }
    assert!(
        refused >= 4 && taken >= 40 && panicked >= 20,
        "{refused} refused, {taken} taken, {panicked} panicked"
    );
}
