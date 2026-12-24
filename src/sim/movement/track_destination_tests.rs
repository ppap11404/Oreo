//! Original MoveTo/Foot and ordinary Unit destination comparisons. The retained
//! class owners also replay the AnyTown MTNK/E1 non-cell AreaGuard destination
//! receipts; additional radio/docking class branches remain required ports.
use super::*;
use crate::sim::components::FootPathQueue;
use crate::sim::movement::locomotor::LocomotorState;
use crate::sim::movement::teleport_movement::{TeleportPhase, TeleportState};
use crate::sim::movement::{DriveLocomotionRuntime, ShipLocomotionRuntime};
use crate::sim::timer::CdTimer;
use serde_json::{Value, json};

const ZERO: DriveCoord = DriveCoord { x: 0, y: 0, z: 0 };

fn coord(v: &Value) -> DriveCoord {
    DriveCoord {
        x: v[0].as_i64().unwrap() as i32,
        y: v[1].as_i64().unwrap() as i32,
        z: v[2].as_i64().unwrap() as i32,
    }
}

fn terrain(bridge: bool) -> ResolvedTerrainGrid {
    ResolvedTerrainGrid::from_cells(
        32,
        32,
        (0..32)
            .flat_map(|y| {
                (0..32).map(move |x| {
                    crate::sim::world::common_raw_test_terrain_cell(
                        x,
                        y,
                        0,
                        bridge && (x, y) == (11, 10),
                    )
                })
            })
            .collect(),
    )
}

fn actor(input: &Value) -> GameEntity {
    let mut e = GameEntity::test_default(1, "MOVER", "Americans", 10, 10);
    e.set_category_for_test(crate::map::entities::EntityCategory::Unit);
    e.position.set_sub_x_for_test(SimFixed::from_num(128));
    e.position.set_sub_y_for_test(SimFixed::from_num(128));
    let kind = if input["family"] == "drive" {
        LocomotorKind::Drive
    } else {
        LocomotorKind::Ship
    };
    e.locomotor = Some(LocomotorState::for_test_kind(kind));
    e.locomotor
        .as_mut()
        .unwrap()
        .set_powered_for_test(input["power_off"] != true);
    let head = input.get("head").map_or(
        DriveCoord {
            x: 2816,
            y: 2688,
            z: 123,
        },
        coord,
    );
    let head = (head != ZERO).then_some(head);
    let destination = Some(DriveCoord {
        x: 700,
        y: 800,
        z: 900,
    });
    if kind == LocomotorKind::Drive {
        assert!(
            e.locomotor
                .as_mut()
                .unwrap()
                .install_drive_state_for_test(Some(
                    DriveLocomotionRuntime::default()
                        .with_destination_for_test(destination)
                        .with_head_to_for_test(head)
                ))
        );
    } else {
        assert!(
            e.locomotor
                .as_mut()
                .unwrap()
                .install_ship_state_for_test(Some(
                    ShipLocomotionRuntime::default()
                        .with_destination_for_test(destination)
                        .with_head_to_for_test(head)
                ))
        );
    }
    e.navigation
        .set_nav_com_aux_for_test(Some(NavTargetRef::cell(0, 0)));
    e.navigation
        .set_nav_com_for_test((input["same_nav"] == true).then(|| NavTargetRef::cell(11, 10)));
    e.seldom
        .setter_force_reassign
        .set_for_test(input["force_reassign"] == true);
    e.navigation.set_nav_queue_for_test(vec![
        NavTargetRef::cell(11, 10);
        input["nav_queue"].as_u64().unwrap_or(0) as usize
    ]);
    e.navigation.path_replay = {
        let mut value = FootPathQueue::default();
        value.set_directions_for_test(vec![2, 3, 4, 5]);
        value.set_reference_cell_for_test(Some((9, 8)));
        value
    };
    let path_runtime = &mut e.navigation.path_runtime;
    path_runtime.set_movement_timer_for_test(CdTimer::started(50, 5));
    path_runtime.set_blocked_timer_for_test(CdTimer::started(40, 6));
    path_runtime.set_path_blocked_for_test(true);
    path_runtime.set_retries_left_for_test(7);
    // `+0x270` through a Temporal chain's head (any id); `+0x271` through
    // the teleport's warp-in.
    if input["warp_out"] == true {
        e.set_temporal_for_test(crate::sim::temporal::TemporalState::warped_by_for_test(99));
    }
    if input["warp_in"] == true {
        e.install_teleport_state_for_test(Some(TeleportState::for_test(
            TeleportPhase::ChronoDelay,
            11,
            10,
            3,
        )));
    }
    e
}

#[test]
fn live_drive_target_refresh_resumes_after_owner_warp_ends() {
    let mut e = actor(&json!({"family":"drive","warp_in":true}));
    let before = e
        .locomotor
        .as_ref()
        .and_then(|l| l.selected_drive_runtime())
        .and_then(|r| r.retained())
        .cloned();
    let terrain = terrain(false);
    let destination = DriveCoord {
        x: 2944,
        y: 2688,
        z: -123,
    };
    assert!(!refresh_drive_destination_coord(
        &mut e,
        destination,
        Some(&terrain),
        0
    ));
    assert_eq!(
        e.locomotor
            .as_ref()
            .and_then(|l| l.selected_drive_runtime())
            .and_then(|r| r.retained())
            .cloned(),
        before
    );
    // Existing teleport owner clears the arrival byte when its timer expires.
    e.teleport_state_for_test_mut()
        .unwrap()
        .set_ticks_for_test(0);
    assert!(refresh_drive_destination_coord(
        &mut e,
        destination,
        Some(&terrain),
        0
    ));
    assert_eq!(
        e.locomotor
            .as_ref()
            .and_then(|l| l.selected_drive_runtime())
            .and_then(|r| r.retained())
            .unwrap()
            .destination(),
        Some(destination)
    );
    assert_eq!(
        e.locomotor
            .as_ref()
            .and_then(|l| l.selected_drive_runtime())
            .and_then(|r| r.retained())
            .unwrap()
            .head_to(),
        before.unwrap().head_to()
    );
}

// This supplies the retail cell and type dependencies used by the two original
// destination bodies, not a whole native Scenario_Load or movement comparison.
// The recorded pose, path/vector and timers are explicit native caller controls.

/// Component priors enter at Foot's locomotor dispatch: the canonical
/// ParalysisTimer is already armed by its owner. Original Drive4AFD5E and
/// Ship69F46E refuse before destination/map reads, even for XYZ zero;
/// Foot4D9510 has already published NavCom. This does not fabricate a grab.
#[test]
fn paralyzed_track_move_to_retains_destination_but_foot_publishes_navcom() {
    for (name, family) in [("drive", TrackFamily::Drive), ("ship", TrackFamily::Ship)] {
        let mut e = actor(&json!({"family":name}));
        let paralysis = CdTimer::started(100, 30);
        e.parasite.set_paralysis_for_test(paralysis);
        let loco = e.locomotor.as_ref().unwrap();
        let original_destination = loco.track_destination(family);
        let original_head = loco.track_head(family);
        let requested = DriveCoord {
            x: 2944,
            y: 2688,
            z: -123,
        };
        let target = NavTargetRef::cell(11, 10);
        let terrain = ResolvedTerrainGrid::from_cells(1, 1, Vec::new());
        terrain.stamp_dummy_cell_requested_coord(7, 8);
        let dummy = terrain.shared_cell_dummy().snapshot();

        set_destination_internal_coord(
            &mut e,
            crate::sim::animation::UnitDeathCounter::default(),
            target,
            requested,
            Some(&terrain),
            129,
        );
        assert_eq!(e.navigation.nav_com(), Some(target), "{name}");
        assert_eq!(e.navigation.nav_com_aux(), None, "{name}");
        assert_eq!(
            e.locomotor.as_ref().unwrap().track_destination(family),
            original_destination,
            "{name}"
        );
        assert_eq!(
            e.locomotor.as_ref().unwrap().track_head(family),
            original_head,
            "{name}"
        );
        assert_eq!(
            terrain.shared_cell_dummy().snapshot(),
            dummy,
            "no map lookup: {name}"
        );

        // A zero Move_To is not Stop_Moving. Paralysis precedes its write too.
        track_move_to(&mut e, ZERO, None, 129);
        assert_eq!(
            e.locomotor.as_ref().unwrap().track_destination(family),
            original_destination,
            "{name}"
        );
        assert!(track_stop_moving(&mut e));
        assert_eq!(
            e.locomotor.as_ref().unwrap().track_destination(family),
            None,
            "Stop: {name}"
        );
        assert_eq!(
            e.navigation.nav_com(),
            Some(target),
            "Stop retains NavCom: {name}"
        );
        assert_eq!(
            e.locomotor.as_ref().unwrap().track_head(family),
            original_head,
            "Stop retains committed head: {name}"
        );

        // Move_To reads the current frame, not timer duration or a cached flag.
        track_move_to(&mut e, requested, None, 130);
        assert_eq!(
            e.locomotor.as_ref().unwrap().track_destination(family),
            Some(requested),
            "expired: {name}"
        );
        assert_eq!(
            e.locomotor.as_ref().unwrap().track_head(family),
            original_head,
            "{name}"
        );
        assert_eq!(
            e.parasite.paralysis(),
            paralysis,
            "admission must not rewrite timer: {name}"
        );
    }
}

/// Native4B05D0's live Infantry coordinate refresh and the outer Process
/// reissue both enter the same Move_To gate, without another Foot publication.
#[test]
fn paralyzed_live_drive_refresh_and_process_reissue_resume_at_timer_expiry() {
    let mut e = actor(&json!({"family":"drive", "same_nav":true}));
    let paralysis = CdTimer::started(100, 30);
    e.parasite.set_paralysis_for_test(paralysis);
    let before = e
        .locomotor
        .as_ref()
        .unwrap()
        .selected_drive_runtime()
        .unwrap()
        .retained()
        .cloned();
    let requested = DriveCoord {
        x: 2944,
        y: 2688,
        z: -123,
    };
    assert!(!refresh_drive_destination_coord(
        &mut e, requested, None, 129
    ));
    track_move_to(&mut e, requested, None, 129);
    assert_eq!(
        e.locomotor
            .as_ref()
            .unwrap()
            .selected_drive_runtime()
            .unwrap()
            .retained()
            .cloned(),
        before
    );
    assert!(refresh_drive_destination_coord(
        &mut e, requested, None, 130
    ));
    assert_eq!(
        e.locomotor
            .as_ref()
            .unwrap()
            .track_destination(TrackFamily::Drive),
        Some(requested)
    );
    assert_eq!(
        e.locomotor.as_ref().unwrap().track_head(TrackFamily::Drive),
        before.unwrap().head_to()
    );
    assert_eq!(e.navigation.nav_com(), Some(NavTargetRef::cell(11, 10)));
    assert_eq!(e.parasite.paralysis(), paralysis);
}
