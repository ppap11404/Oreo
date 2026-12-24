//! Tests for the sprite animation system.
//!
//! Separated from animation.rs to stay within the 400-line file limit.

use crate::rules::art_data::ArtRegistry;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::animation::*;
use crate::sim::components::DriveCoord;
use crate::sim::game_options::GameOptions;
use crate::util::fixed_math::{SIM_ZERO, SimFixed};

/// Helper: create a SequenceDef for tests.
fn test_def(
    start_frame: u16,
    frame_count: u16,
    facings: u8,
    frame_delay: u16,
    loop_mode: LoopMode,
) -> SequenceDef {
    SequenceDef {
        start_frame,
        frame_count,
        facings,
        facing_multiplier: frame_count,
        frame_delay,
        normalized: false,
        completion_facing: None,
        loop_mode,
        facing_slots: FacingSlots::InfantryTable,
    }
}

// --- SHP vehicle frame blocks ---

/// Terror Drone walk block: `WalkFrames=6`, `FiringFrames=4`, 8 facings, no
/// `StandingFrames`. Walk occupies frame 0 and strides 6 frames per slot.
fn dron_walk_def() -> SequenceDef {
    SequenceDef {
        start_frame: 0,
        frame_count: 6,
        facings: 8,
        facing_multiplier: 6,
        frame_delay: 3,
        normalized: false,
        completion_facing: None,
        loop_mode: LoopMode::Loop,
        facing_slots: FacingSlots::VehicleOctant,
    }
}

#[test]
fn test_shp_vehicle_non_eight_facings_draws_slot_zero() {
    // The vehicle draw path only computes a facing slot when the body declares
    // exactly 8 blocks; any other count draws block 0 for every facing.
    let def = SequenceDef {
        facings: 6,
        ..dron_walk_def()
    };
    assert_eq!(resolve_shp_frame(&def, 0, 0), 0);
    assert_eq!(resolve_shp_frame(&def, 128, 0), 0);
    assert_eq!(resolve_shp_frame(&def, 128, 2), 2);
}

/// Ares `UnitClass_DrawSHP_FacingsA` (`0x10047FE0`) buckets 16 and 32 SHP
/// facings by `floor(log2(Facings))` where stock draws bucket 0; at 8 it
/// agrees with stock, and a disguised Unit still draws bucket 0.
#[test]
fn ares_shp_unit_buckets_more_than_eight_facings() {
    for facing in [0, 0x1000, 0xF000] {
        assert_eq!(
            shp_vehicle_facing_slot(8, facing, false, true),
            shp_vehicle_facing_slot(8, facing, false, false)
        );
    }
    assert_eq!(shp_vehicle_facing_slot(16, 0, false, false), 0);
    assert_eq!(shp_vehicle_facing_slot(16, 0, false, true), 2);
    assert_eq!(shp_vehicle_facing_slot(16, 0xF000, false, true), 1);
    assert_eq!(shp_vehicle_facing_slot(32, 0xC000, false, true), 28);
    assert_eq!(shp_vehicle_facing_slot(32, 0xC000, true, true), 0);
}

// --- advance_animation tests ---

#[test]
fn test_advance_loop_wraps_to_zero() {
    let def = test_def(0, 3, 1, 1, LoopMode::Loop);
    let mut anim: Animation = Animation::new(SequenceKind::Walk);
    anim.frame_index = 2; // Last frame
    advance_animation(&mut anim, &def, &GameOptions::default());
    assert_eq!(anim.frame_index, 0, "Should wrap to frame 0");
}

/// Production rules and ART readers establish the action records; the class
/// owners use them directly. GI layouts supply the counts; the completed idle
/// hint and a different Ready hint are authored completion controls below.
fn infantry_action_fixture(
    idle_hint: Option<&str>,
) -> (crate::sim::world::Simulation, RuleSet, u64) {
    infantry_action_fixture_with(idle_hint, "", &[])
}

/// [`infantry_action_fixture`] with extra `GISequence` lines and the type
/// sounds bound against a SOUNDMD `[SoundList]` of `sound_names`.
fn infantry_action_fixture_with(
    idle_hint: Option<&str>,
    sequence_lines: &str,
    sound_names: &[&str],
) -> (crate::sim::world::Simulation, RuleSet, u64) {
    let ini = IniFile::from_str(
        "[InfantryTypes]\n0=E1\n\
         [E1]\nStrength=125\nSpeed=4\nImage=GI\n\
         Locomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\nMovementZone=Infantry\n",
    );
    let hint = idle_hint.map_or(String::new(), |hint| format!(",{hint}"));
    let art = IniFile::from_str(&format!(
        "[GI]\nCrawls=yes\nSequence=GISequence\n\
         [GISequence]\nReady=0,1,1,E\nGuard=0,1,1\nProne=86,1,6\nWalk=8,6,6\n\
         FireUp=164,6,6\nDown=260,2,2\nCrawl=86,6,6\nUp=276,2,2\nFireProne=212,6,6\n\
         Idle1=56,15,0{hint}\nIdle2=71,15,0,E\nDie1=134,15,0\nDie2=149,15,0\n\
         {sequence_lines}",
    ));
    let mut rules =
        RuleSet::from_ini_with_fixed_art_and_sounds_for_test(&ini, &art, sound_names).unwrap();
    rules.install_art_data(ArtRegistry::from_ini(&art));
    assert_eq!(
        rules
            .animation_sequence("E1")
            .unwrap()
            .infantry_action(11)
            .unwrap()
            .frames_per_facing,
        15,
        "the declared Die1 record must reach the gameplay owner"
    );
    let mut sim = crate::sim::world::Simulation::with_seed(0);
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
        .unwrap();
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .lifecycle
        .set_in_limbo_for_test(false);
    assert!(sim.infantry_do_action(id, 0, false, &rules).unwrap());
    (sim, rules, id)
}

/// Install the retained Walk +0x36 byte that `Is_Really_Moving_Now` answers
/// (`0x0075CB20`): a moving man's head went through Process `0x0075BD25`; a
/// stopped man was Stopped with no head (`0x0075ADEC`).
fn set_infantry_walk_motion(sim: &mut crate::sim::world::Simulation, id: u64, moving: bool) {
    let actor = sim.substrate.entities.get_mut(id).unwrap();
    let locomotor = actor.locomotor.as_mut().unwrap();
    let coord = moving.then(|| DriveCoord::cell(11, 10, 0));
    locomotor.set_step_head(coord);
    locomotor.set_walk_destination(coord);
    if moving {
        locomotor.begin_walk_motion();
    } else {
        locomotor.stop_walk();
    }
    actor
        .foot_speed
        .set_speed_fraction(if moving { SimFixed::ONE } else { SIM_ZERO });
}

fn assert_infantry_pose(
    sim: &crate::sim::world::Simulation,
    id: u64,
    doing: i32,
    kind: SequenceKind,
    stage: i32,
) {
    let actor = sim.substrate.entities.get(id).unwrap();
    assert_eq!(actor.mission_leaf.as_infantry().unwrap().doing(), doing);
    assert_eq!(sim.substrate.entities.stage(id).unwrap().value(), stage);
    assert_eq!(
        sim.substrate.entities.infantry_sprite_pose(id),
        Some((doing, stage))
    );
    assert_eq!(
        crate::rules::infantry_sequence::action_kind(doing),
        Some(kind)
    );
    assert!(
        actor.animation.is_none(),
        "Infantry has no writable presentation clock"
    );
}

/// `InfantryClass::Limbo @ 0x0051DF10` stops the locomotor's movement
/// animation (`0x0051DF30`, Walk `0x0075CBC0` clears +0x36) and stores the
/// water state's constructor sentinel (`0x0051DF38`) beside its prone and
/// Doing stores, so the next locomotion action after Unlimbo starts from Ready.
#[test]
fn infantry_limbo_stops_walk_animation_and_resets_water_state() {
    let (mut sim, rules, id) = infantry_action_fixture(Some("S"));
    set_infantry_walk_motion(&mut sim, id, true);
    sim.infantry_movement_actions(
        id,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    );
    assert_infantry_pose(&sim, id, 3, SequenceKind::Walk, 0);
    let actor = sim.substrate.entities.get_mut(id).unwrap();
    actor.mission_leaf.install_infantry_water_state_fixture(1);
    actor.infantry.as_mut().unwrap().set_is_prone_for_test(true);
    let _ = sim.techno_limbo(id);
    let actor = sim.substrate.entities.get(id).unwrap();
    assert_eq!(
        actor.locomotor.as_ref().unwrap().walk_animation_moving(),
        Some(false)
    );
    let leaf = actor.mission_leaf.as_infantry().unwrap();
    assert_eq!(leaf.water_state(), 2);
    assert_eq!(leaf.doing(), 0);
    assert!(!actor.infantry.as_ref().unwrap().is_prone());
}

// --- Animation component tests ---

// --- Default sequence set tests ---

// --- Infantry class action and presentation integration tests ---

fn animation_catalog_rules(ready_start: u16) -> RuleSet {
    let rules_ini = IniFile::from_str(
        "[InfantryTypes]\n0=E1\n\
         [VehicleTypes]\n0=DRON\n\
         [AircraftTypes]\n\
         [BuildingTypes]\n0=GAPOWR\n\
         [E1]\nImage=GI\nStrength=100\n\
         [DRON]\nStrength=100\nWalkRate=3\nIdleRate=2\n\
         [GAPOWR]\nStrength=100\n",
    );
    let art_ini = IniFile::from_str(&format!(
        "[GI]\nSequence=GISequence\n\
         [GISequence]\nReady={ready_start},1,8\nWalk=8,6,8\nDie1=56,2,1\n\
         [DRON]\nVoxel=no\nWalkFrames=6\nFiringFrames=4\n",
    ));
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&rules_ini, &art_ini)
        .expect("animation catalog rules with fixed ART supplied to UnitType reads");
    rules.install_art_data(ArtRegistry::from_ini(&art_ini));
    rules
}

#[test]
fn mirage_voxel_unit_shp_layout_does_not_create_a_second_stand_walk_clock() {
    let rules_ini = IniFile::from_str(
        "[VehicleTypes]\n0=ACTOR\n[ACTOR]\nImage=IMAGE\nStrength=100\nWalkRate=3\nIdleRate=4\n",
    );
    let art = IniFile::from_str("[IMAGE]\nVoxel=yes\nFacings=8\nWalkFrames=6\nStandingFrames=1\n");
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&rules_ini, &art).unwrap();
    rules.install_art_data(ArtRegistry::from_ini(&art));
    assert!(
        rules.animation_sequence("ACTOR").is_some(),
        "a Unit keeps its actual immutable SHP layout even when its normal body is voxel"
    );
    let mut sim = crate::sim::world::Simulation::new();
    let id = sim
        .spawn_object_limbo_at_height("ACTOR", "Americans", 3, 3, 0, 0, &rules)
        .unwrap();
    // Nothing switches the generic sequence: the Unit SHP draw asks
    // Is_Moving itself.
    for sequence in [SequenceKind::Stand, SequenceKind::Walk] {
        sim.substrate
            .entities
            .body_frame_counter_mut_for_test(id)
            .unwrap()
            .set_for_test(17);
        assert!(sim.substrate.entities.get(id).unwrap().is_voxel());
        sim.substrate.entities.set_animation_for_test(
            id,
            Some(Animation {
                sequence,
                frame_index: 3,
                elapsed_frames: 2,
                finished: false,
            }),
        );
        for now in [0, 4, 100] {
            assert!(
                tick_animations(
                    &mut sim.substrate.entities,
                    rules.animation_sequences(),
                    &sim.session.game_options(),
                    &sim.interner,
                    now,
                )
                .is_empty()
            );
            let actor = sim.substrate.entities.get(id).unwrap();
            let animation = actor.animation.as_ref().unwrap();
            assert_eq!(
                (
                    animation.sequence,
                    animation.frame_index,
                    animation.elapsed_frames
                ),
                (sequence, 3, 2)
            );
            assert_eq!(
                sim.substrate.entities.body_frame_counter(id).unwrap().get(),
                17,
                "only the reached Foot AI owns this counter"
            );
        }
    }
}

#[test]
fn simulation_config_hash_changes_with_resolved_sequence_layout() {
    let first = animation_catalog_rules(3);
    let second = animation_catalog_rules(11);

    assert_eq!(first.source_ini_hash(), second.source_ini_hash());
    assert_ne!(
        first.simulation_config_hash(),
        second.simulation_config_hash()
    );
}
