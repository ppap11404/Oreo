//! Draw from a captured frame and click in the live world. These paths must
//! agree even if the camera and the shroud compositor have changed since capture.
use super::*;
use crate::app::presentation::frame::PresentationFrame;
use crate::app::presentation::instances::{
    TacticalEntityPurpose, object_fog_viewer, tactical_entity_admission,
};
use crate::rules::ini_parser::IniFile;
use crate::sim::house_state::HouseState;
use crate::sim::scenario_session::ScenarioGameMode;
use crate::sim::world::Simulation;

fn fixture() -> (Simulation, RuleSet, InternedId, u64) {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[Clear]\nBuildable=yes\n\
         [Countries]\n0=Americans\n1=Russians\n\
         [Sides]\nAllied=Americans\nSoviet=Russians\n\
         [Americans]\nSide=Allied\n[Russians]\nSide=Soviet\n\
         [VehicleTypes]\n0=MTNK\n\
         [MTNK]\nOwner=Americans,Russians\nStrength=400\nSight=4\n",
    ))
    .unwrap();
    let mut sim = Simulation::with_seed(73);
    sim.session_mut_for_test()
        .set_game_mode(ScenarioGameMode::Skirmish);
    sim.session_mut_for_test()
        .game_options_mut_for_test()
        .fog_of_war = true;
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    let viewer = sim.intern("Americans");
    let enemy = sim.intern("Russians");
    sim.register_house(HouseState::new(viewer, 0, Some(viewer), true, 0, 10));
    sim.register_house(HouseState::new(enemy, 1, Some(enemy), false, 0, 10));
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(viewer));
    let id = sim
        .spawn_object("MTNK", "Russians", 12, 12, 0, &rules)
        .unwrap();
    *sim.fog_mut_for_test() = FogState::new(32, 32);
    (sim, rules, viewer, id)
}

fn check(sim: &Simulation, rules: &RuleSet, id: u64, full: bool, expected: bool) {
    let before = sim.state_hash();
    let viewer = object_fog_viewer(sim, full);
    let frame = PresentationFrame::of_test(sim, rules);
    let object = frame.object(id).unwrap();
    let view = PresentedWorld {
        sim,
        rules: Some(rules),
        unit_motion: None,
        object_viewer: viewer,
        high_terrain: HighTerrainLift::Native,
    };
    let actor = sim.entities().get(id).unwrap();
    let (x, y) = view.screen_position(actor);
    let fog = viewer.map(|_| sim.fog());
    let mut selectors = Vec::new();
    for (camera_x, camera_y, zoom, strength) in [
        (-200.0, 0.0, 1.0, 1000),
        (-80.0, 45.0, 2.0, 500),
        (-100.0, 60.0, 0.5, 0),
    ] {
        // Each pass resolves the same object through a different screen point
        // and reads a different A-plane palette selector.
        let screen = ((x - camera_x) * zoom, (y - camera_y) * zoom);
        let world = (screen.0 / zoom + camera_x, screen.1 / zoom + camera_y);
        selectors.push(crate::render::shroud_buffer::fog_lifted_a(1, strength));
        for purpose in [
            TacticalEntityPurpose::Drawing,
            TacticalEntityPurpose::Extras,
            TacticalEntityPurpose::ScreenSelection,
        ] {
            assert_eq!(
                tactical_entity_admission(
                    purpose,
                    object,
                    viewer,
                    sim.fog(),
                    full,
                    0,
                    0,
                    object.seen.observer,
                )
                .is_some(),
                expected,
                "{purpose:?}, full={full}, strength={strength}"
            );
        }
        assert_eq!(
            pick_entity_at_point(
                view,
                &[id],
                fog,
                Some("Americans"),
                world.0,
                world.1,
                Some(sim.interner()),
                sim.resolved_terrain(),
            ),
            expected.then_some(id)
        );
        assert_eq!(
            band_rect_contains_drawn_object(
                view,
                &[id],
                world.0 - 2.,
                world.1 - 2.,
                world.0 + 2.,
                world.1 + 2.,
            ),
            expected
        );
        assert_eq!(radar_admits_object(sim, viewer, id), expected);
    }
    assert_eq!(selectors, [1, 64, 127]);
    assert_eq!(sim.state_hash(), before);
}

#[test]
fn object_fog_camera_and_shading_cannot_reveal_an_enemy_or_enable_targeting() {
    let (mut sim, rules, viewer, id) = fixture();
    check(&sim, &rules, id, false, false);
    check(&sim, &rules, id, true, true);

    // The clicked ground is mapped. Filtering only the ground click would
    // admit the unseen unit, including through the occupancy fallback.
    for x in 11..=13 {
        for y in 11..=13 {
            sim.fog_mut_for_test()
                .set_ground_bits_for_test(viewer, x, y, 0x08);
        }
    }
    assert!(sim.fog().is_cell_revealed(viewer, 12, 12));
    assert!(!sim.fog().is_cell_visible(viewer, 12, 12));
    check(&sim, &rules, id, false, false);

    // Only the scenario can change the live-object policy on explored ground.
    sim.session_mut_for_test()
        .game_options_mut_for_test()
        .fog_of_war = false;
    check(&sim, &rules, id, false, true);
    sim.session_mut_for_test()
        .game_options_mut_for_test()
        .fog_of_war = true;
    sim.fog_mut_for_test()
        .mark_visible_for_owner(viewer, 12, 12);
    check(&sim, &rules, id, false, true);
}
