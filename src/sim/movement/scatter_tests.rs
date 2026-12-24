use super::*;
use crate::sim::components::{DriveCoord, NavTargetRef};
use crate::sim::mission::{MissionId, MissionType};
use crate::sim::movement::locomotor::LocomotorState;
fn no_rules() -> RuleSet {
    RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str("")).unwrap()
}

fn with_mission(actor: &GameEntity, mission: MissionType) -> GameEntity {
    let mut actor = actor.clone();
    actor
        .mission
        .apply_test_fixture(crate::sim::mission::state::MissionTestFixture {
            current: MissionId::from_known(mission),
            queued: MissionId::NONE,
            suspended: MissionId::NONE,
            movement_bypass_latch: 0,
            handler_state: 0,
            mission_start_frame: 0,
            ai_counter: 0,
            dispatch_timer: crate::sim::mission::MissionDispatchTimer::at_frame(0),
        });
    actor
}

#[test]
fn unit_checks_active_locomotor_and_body_rotation_not_stashed_slot_or_turret() {
    let rules = no_rules();
    let flags = ScatterFlags::new(true, true);
    let mut actor = GameEntity::test_default(1, "CMIN", "Allies", 5, 5);
    actor.set_category_for_test(EntityCategory::Unit);
    let mut actor = with_mission(&actor, MissionType::Move);
    actor.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Teleport));
    assert!(!unit_scatter_admitted(
        &StringInterner::new(),
        &actor,
        flags,
        &rules,
        100
    ));
    assert!(crate::sim::movement::locomotor_owner::begin_drive_for_teleporter(&mut actor, 100));
    actor
        .navigation
        .set_nav_com_for_test(Some(NavTargetRef::cell(8, 8)));
    assert!(
        actor
            .locomotor
            .as_mut()
            .unwrap()
            .install_drive_state_for_test(Some(
                crate::sim::movement::DriveLocomotionRuntime::default()
                    .with_head_to_for_test(Some(DriveCoord::cell(6, 5, 0)))
            ))
    );
    assert!(
        unit_scatter_admitted(&StringInterner::new(), &actor, flags, &rules, 100),
        "no moving or turret gate, and no-kidding passes the NavCom"
    );
}

/// Stock skirmish gate values: `[CombatDamage] PlayerScatter=no`,
/// `[IQ] Scatter=2`.
fn stock_eligibility() -> ScatterEligibility {
    ScatterEligibility {
        player_scatter: false,
        iq_scatter: 2,
    }
}

#[test]
fn scatter_dispatch_gate_matches_the_native_disjunction() {
    let stock = stock_eligibility();
    let techno = |house_iq| {
        Some(ScatterTechno {
            has_scatter_ability: false,
            house_iq,
        })
    };
    // Nothing set: no dispatch.
    assert!(!scatter_dispatch_allowed(stock, false, false, techno(0)));
    // No-kidding (every locomotor blocked-cell caller) always dispatches.
    assert!(scatter_dispatch_allowed(stock, true, false, techno(0)));
    // An elite in the cell releases it.
    assert!(scatter_dispatch_allowed(stock, false, true, techno(0)));
    // An AI house at MaxIQLevels=5 clears [IQ] Scatter=2.
    assert!(scatter_dispatch_allowed(stock, false, false, techno(5)));
    // Exactly at the threshold: `IQ.Scatter <= house.IQ`.
    assert!(scatter_dispatch_allowed(stock, false, false, techno(2)));
    assert!(!scatter_dispatch_allowed(stock, false, false, techno(1)));
}
