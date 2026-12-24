use super::*;
#[test]
fn rejected_chain_cannot_publish_the_null_raw_record_as_a_curve() {
    let retained = TrackProgress::for_test(1, 37, true, 971);
    for family in [TrackFamily::Drive, TrackFamily::Ship] {
        for rejected in [-1, 0, 3, 72] {
            let mut candidate = retained;
            assert!(!candidate.accept_chain(family, rejected));
            assert_eq!(candidate, retained);
        }
    }
}

#[test]
fn accepted_chain_advances_refetched_cursor_and_preserves_old_residual_until_store() {
    let mut progress = TrackProgress::for_test(0, 0, false, 6);
    let mut call = TrackProcess::begin(TrackFamily::Drive, &progress, 9, false);
    let TrackPayment::Sample(sample) = call.pay_current(&progress).unwrap() else {
        panic!("paid first sample")
    };
    assert_eq!(sample.xy, [0, 245]);
    assert_eq!(call.budget(), 8);
    assert!(call.accept_chain(&mut progress, 1));
    assert_eq!(progress.cursor(), 11);
    // A native callback exit stops here, preserving entry-1 and old residual.
    assert_eq!(progress.residual(), 6);
    let callback_exit_state = progress;
    assert!(call.finish_surviving_point(&mut progress));
    assert_eq!(progress.cursor(), 12);
    assert_eq!(callback_exit_state.cursor(), 11);
    let TrackPayment::Sample(next) = call.pay_current(&progress).unwrap() else {
        panic!("same-process successor")
    };
    assert_eq!(next.xy, [-256, 373]);
    assert!(!call.finish_surviving_point(&mut progress));
    call.store_residual(&mut progress);
    assert_eq!(progress.residual(), 1);
}

#[test]
fn forced_selector_clearing_does_not_reconstruct_constructor_state() {
    let mut progress = TrackProgress::default();
    assert_eq!((progress.turn_index(), progress.cursor()), (-1, -1));
    progress.set_reversed(true);
    progress.set_residual(971);
    progress.select_forced(-1);
    assert_eq!(
        (
            progress.turn_index(),
            progress.cursor(),
            progress.reversed(),
            progress.residual()
        ),
        (-1, 0, true, 971)
    );
    progress.select_forced(71);
    assert_eq!(
        (
            progress.turn_index(),
            progress.cursor(),
            progress.reversed(),
            progress.residual()
        ),
        (71, 0, true, 971)
    );
    progress.clear_selector();
    assert_eq!(
        (
            progress.turn_index(),
            progress.cursor(),
            progress.reversed(),
            progress.residual()
        ),
        (-1, 0, true, 971)
    );
}

#[test]
fn residual_only_continuation_uses_current_pose_and_preserves_height_and_selectors() {
    let progress = TrackProgress::for_test(0, 0, false, 4);
    let head = DriveCoord {
        x: 2176,
        y: 1920,
        z: -731,
    };
    let current = DriveCoord {
        x: 2176,
        y: 2169,
        z: 731,
    };
    let first = progress
        .residual_step(TrackFamily::Drive, current, head)
        .unwrap();
    assert_eq!(
        first.full,
        DriveCoord {
            x: 2176,
            y: 2165,
            z: 731
        }
    );
    let second = progress
        .residual_step(TrackFamily::Drive, first.interpolated, head)
        .unwrap();
    assert_ne!(
        first.interpolated, second.interpolated,
        "each residual-only pass starts from current XYZ"
    );
    assert_eq!(second.interpolated.z, 731);
    assert_eq!(progress.cursor(), 0);
    assert!(
        {
            let mut value = progress;
            value.set_cursor(23);
            value
        }
        .residual_step(TrackFamily::Drive, current, head)
        .is_none(),
        "unpaid sentinel cannot interpolate to the head"
    );
}
