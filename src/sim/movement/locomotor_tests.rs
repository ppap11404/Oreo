//! Locomotor unit tests — verifies locomotor state initialization, speed type mapping,
//! and ObjectType-to-LocomotorState conversion for various unit categories.

use super::*;
use crate::rules::jumpjet_params::JumpjetParams;
use crate::rules::locomotor_type::{LocomotorKind, MovementZone, SpeedType};
use crate::rules::object_type::{ObjectCategory, ObjectType};

/// Parse defaults through the ObjectType owner, then supply the locomotor
/// inputs these initialization fixtures vary. Unrelated type defaults stay
/// with the production reader instead of a second hundreds-field constructor.
fn make_obj(locomotor: LocomotorKind, category: ObjectCategory) -> ObjectType {
    let ini = crate::rules::ini_parser::IniFile::from_str("[TEST]\n");
    let mut object = ObjectType::from_ini_section("TEST", ini.section_or_empty("TEST"), category);
    object.locomotor = locomotor;
    object.speed_type = SpeedType::Track;
    object.movement_zone = MovementZone::Normal;
    object.turret_rot = 0;
    object.jumpjet_params = JumpjetParams::default();
    object.airport_bound = false;
    object.balloon_hover = false;
    object.hover_attack = false;
    object
}

#[test]
fn fly_target_uses_type_flight_level_without_changing_other_locomotors() {
    let mut obj = make_obj(LocomotorKind::Fly, ObjectCategory::Aircraft);
    for (configured, expected) in [(-1, 1500), (0, 0), (-2, -2), (2200, 2200)] {
        obj.flight_level = configured;
        let mut state = LocomotorState::from_object_type(&obj, 0);
        assert_eq!(state.fly_target_height(), 0, "constructor4CC9EE");
        state.begin_fly_takeoff(obj.flight_level(1500));
        assert_eq!(
            state.fly_target_height(),
            expected,
            "admitted BeginTakeoff4CF9F8"
        );
    }
    obj.flight_level = 2200;
    obj.locomotor = LocomotorKind::Jumpjet;
    let state = LocomotorState::from_object_type(&obj, 0);
    assert_eq!(
        state.jumpjet_runtime().unwrap().params().height(),
        obj.jumpjet_params.height
    );
    assert!(state.fly_runtime().is_none());
}

#[test]
fn cmin_locomotor_initializes_primary_and_active_teleport() {
    let mut obj = make_obj(LocomotorKind::Teleport, ObjectCategory::Vehicle);
    obj.harvester = true;
    obj.teleporter = true;

    let state = LocomotorState::from_object_type(&obj, 0);

    assert_eq!(state.active_kind(), LocomotorKind::Teleport);
    assert_eq!(state.effective_kind(), LocomotorKind::Teleport);
    assert!(state.is_primary_active());
}

// --- Override/Piggyback mechanism tests ---

#[test]
fn test_override_teleport_round_trip() {
    let obj = make_obj(LocomotorKind::Drive, ObjectCategory::Vehicle);
    let mut state = LocomotorState::from_object_type(&obj, 0);
    assert!(!state.is_overridden());
    assert_eq!(state.kind, LocomotorKind::Drive);
    assert_eq!(state.layer, MovementLayer::Ground);

    // Begin teleport override.
    state.begin_piggyback(LocomotorKind::Teleport, 0);
    assert!(state.is_overridden());
    assert_eq!(state.kind, LocomotorKind::Teleport);
    assert_eq!(state.layer, MovementLayer::Ground);

    // End override — should restore Drive.
    assert!(state.end_piggyback().is_some());
    assert!(!state.is_overridden());
    assert_eq!(state.kind, LocomotorKind::Drive);
    assert_eq!(state.layer, MovementLayer::Ground);
}

#[test]
fn drive_piggyback_restores_primary_teleport_only_after_not_moving() {
    let obj = make_obj(LocomotorKind::Teleport, ObjectCategory::Vehicle);
    let mut state = LocomotorState::from_object_type(&obj, 0);

    assert!(state.begin_piggyback(LocomotorKind::Drive, 0));
    assert_eq!(state.active_kind(), LocomotorKind::Drive);
    assert_eq!(state.effective_kind(), LocomotorKind::Teleport);
    assert!(state.end_piggyback().is_some());
    assert_eq!(state.active_kind(), LocomotorKind::Teleport);
    assert_eq!(state.effective_kind(), LocomotorKind::Teleport);
    assert!(state.is_primary_active());
}

/// End of the production chain for the two units the `JumpJet=` gate broke:
/// retail INI bytes -> `ObjectType::from_ini_section` -> `LocomotorState`.
///
/// gamemd copies the type's jumpjet block into the locomotor unconditionally
/// once the Jumpjet locomotor is installed (parameter copy at `0x0054AD30`,
/// reading `TechnoType+0xD70`..`+0xD8C`), and `TechnoTypeClass::ReadINI`
/// `0x00715020`-`0x0071520F` filled that block with no reference to
/// `JumpJet=`. So a stock Kirov hovers at its authored 750, not at the
/// constructor's 500.
#[test]
fn retail_kirov_and_disc_reach_their_authored_hover_altitude() {
    let Some(ini) = crate::rules::retail_ini_fixture::retail_ini("rulesmd.ini") else {
        return;
    };

    // (section, JumpjetSpeed, JumpjetClimb, JumpjetCrash) as authored.
    for (id, speed, climb, crash) in [("ZEP", 5, 6.0_f32, 12.0_f32), ("DISK", 16, 8.0, 15.0)] {
        let obj = ObjectType::from_ini_section(
            id,
            ini.section(id).unwrap_or_else(|| panic!("[{id}] section")),
            ObjectCategory::Vehicle,
        );
        let state = LocomotorState::from_object_type(&obj, 0);

        assert_eq!(state.kind, LocomotorKind::Jumpjet, "[{id}]");
        let params = state.jumpjet_runtime().unwrap().params();
        assert_eq!(
            params.height(),
            750,
            "[{id}] hovers at its authored JumpjetHeight"
        );
        assert_eq!(params.speed(), speed, "[{id}]");
        assert_eq!(params.climb_bits(), climb.to_bits(), "[{id}]");
        assert_eq!(params.crash_bits(), crash.to_bits(), "[{id}]");
        // The constructor's acceleration and turn rate, because stock spells
        // the keys `JumpJetAccel=`/`JumpJetTurnRate=` and gamemd looks up
        // `JumpjetAccel`/`JumpjetTurnRate`.
        assert_eq!(params.accel_bits(), 2.0f32.to_bits(), "[{id}]");
        assert_eq!(params.turn_rate(), 4, "[{id}]");
    }
}
