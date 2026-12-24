//! Hover arithmetic against original execution:
//! `tools/spatial_oracle/hover_speed_altitude.{py,json,meta.json}` runs
//! SpeedUpdate (0x00515ED0) and the altitude controller (0x00513D20), and
//! `tools/robot_offline_oracle.{py,json,meta.json}` runs Power_Off
//! (0x00516BF0).

use super::*;
use crate::rules::ini_parser::IniFile;

/// `HoverBoost=1e999` reads as infinity, which the masked FPU carries: a zero
/// request then makes the target `inf * 0`, NaN, and the unordered compare
/// at 0x0051615E (`TEST AH,0x1`) makes that target 1, so the Foot keeps
/// ramping up exactly as it does toward a full request.
#[test]
fn infinite_hover_boost_ramps_toward_full_speed() {
    let infinite = RuleSet::from_ini(&IniFile::from_str("[General]\nHoverBoost=1e999\n")).unwrap();
    let ordinary = RuleSet::from_ini(&IniFile::from_str("")).unwrap();
    let mut boosted = HoverRuntime::moving_for_test(None, NativeF64Bits::ONE);
    let mut plain = boosted.clone();
    boosted.ramp_speed(true, &infinite);
    boosted.speed_request = NativeF64Bits::POSITIVE_ZERO;
    boosted.ramp_speed(true, &infinite);
    plain.ramp_speed(false, &ordinary);
    plain.ramp_speed(false, &ordinary);
    assert_eq!(boosted.speed_mult, infinite.general.hover_boost);
    assert_eq!(boosted.speed_current, plain.speed_current);
}

/// `HoverDampen=1e999` reads as infinity: the spring offset becomes
/// `(offset - Gravity) * inf`, -inf, and the next step's height converts
/// that through ftol's integer indefinite instead of trapping.
#[test]
fn infinite_hover_dampen_drives_the_spring_to_negative_infinity() {
    let rules = RuleSet::from_ini(&IniFile::from_str("[General]\nHoverDampen=1e999\n")).unwrap();
    let mut hover = HoverRuntime::default();
    let height = rules.general.hover_height;
    hover.altitude_step(height, false, 1, 0, true, &rules);
    hover.altitude_step(height, false, 1, 1, true, &rules);
    assert_eq!(hover.bob_offset.bits(), f64::NEG_INFINITY.to_bits());
}

/// `HoverBob=1e999` reads as infinity, so the bob period's ftol gives the
/// integer indefinite's low dword, 0, where gamemd's `IDIV` at 0x00513E35
/// faults. VERA takes a zero remainder instead: no bob, the Foot rests at its
/// height.
#[test]
fn infinite_hover_bob_leaves_the_foot_without_a_bob() {
    let rules = RuleSet::from_ini(&IniFile::from_str("[General]\nHoverBob=1e999\n")).unwrap();
    let mut hover = HoverRuntime::default();
    let height = rules.general.hover_height;
    assert_eq!(
        hover.altitude_step(height, false, 1, 7, false, &rules),
        height
    );
}

/// Run_AStar `0x004CBBA0` starts at Foot vt+0x4C (`0x004DBDF0`): a Hover whose
/// route ran out short of its live head searches from the head's cell, so the
/// new route holds no step back onto the head.
#[test]
fn a_route_search_starts_at_the_cell_of_the_live_head() {
    use crate::rules::ini_parser::IniFile;
    use crate::sim::components::{DriveCoord, NavTargetRef};
    use crate::sim::movement::FindPathResult;
    use crate::sim::movement::movement_tick::FootPathRequest;
    use crate::sim::world::{FrameEffects, Simulation};

    let rules = crate::rules::ruleset::RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=HOVR\n[HOVR]\nStrength=300\nArmor=heavy\nSpeed=8\n\
         MovementZone=Amphibious\nSpeedType=Hover\n\
         Locomotor={4A582742-9839-11d1-B709-00A024DDAFD1}\n",
    ))
    .expect("hover rules");
    let mut sim = Simulation::with_seed(7);
    crate::sim::arena_fixture::supply_native_map(&mut sim);
    let id = sim
        .spawn_object("HOVR", "Americans", 10, 10, 64, &rules)
        .expect("spawn hover");
    assert!(sim.set_unit_destination(
        id,
        NavTargetRef::cell(14, 10),
        &rules,
        true,
        &mut FrameEffects::default(),
    ));
    sim.process_hover_locomotor(id, &rules, None, &mut FrameEffects::default())
        .expect("first step");
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .navigation
        .path_replay_mut()
        .set_directions_for_test(Vec::new());

    let request = FootPathRequest::track(
        &sim.substrate.entities,
        id,
        DriveCoord::cell(14, 10, 0),
        0,
        sim.playfield_bounds(),
    )
    .expect("live hover");
    let found = sim
        .foot_find_path(&request, &rules, None, &mut FrameEffects::default())
        .expect("searches");

    assert_ne!(found, FindPathResult::Failed);
    let directions = sim
        .substrate
        .entities
        .get(id)
        .unwrap()
        .navigation
        .path_replay()
        .remaining_directions()
        .to_vec();
    assert_eq!(directions.len(), 3, "from the head at (11,10) to (14,10)");
}
