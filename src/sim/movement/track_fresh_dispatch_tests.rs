//! Compare the real pure caller owner with original-byte continuation outputs.
//! This proves sampled coercion/dispatch and normalization only: callbacks are
//! external supplied returns, and no response body/world effect executes here.

use super::*;
#[test]
fn retry_flags_preserve_stage_and_required_preceding_effects() {
    // Rust regression from original response-body instructions, not native
    // executable comparison: the148-row witness stops before these bodies.
    for allow_retry in [false, true] {
        let single = FreshRetry {
            allow_retry,
            force_single_direction: true,
        };
        assert_eq!(
            dispatch_entry(FreshStage::Second, 2, allow_retry, true),
            Some(FreshDispatch::Retry(single))
        );
        for code in [4, 5] {
            assert_eq!(
                dispatch_entry(FreshStage::Second, code, allow_retry, true),
                Some(FreshDispatch::ClearSecondThenRetry(single))
            );
        }
        let retry = allow_retry.then_some(FreshRetry {
            allow_retry: false,
            force_single_direction: false,
        });
        for stage in [FreshStage::First, FreshStage::Second] {
            assert_eq!(
                dispatch_entry(stage, 1, allow_retry, true),
                Some(FreshDispatch::UncloakContacts { retry })
            );
        }
        assert_eq!(
            dispatch_entry(FreshStage::First, 7, allow_retry, true),
            Some(FreshDispatch::FirstOtherBlocked { retry })
        );
        assert_eq!(
            dispatch_entry(FreshStage::Second, 7, allow_retry, true),
            Some(FreshDispatch::SecondRetryOrStop { retry })
        );
    }
    assert_eq!(
        dispatch_entry(FreshStage::First, 0, true, false),
        Some(FreshDispatch::Accept),
        "the first response boundary has no post-query alive gate"
    );
    assert_eq!(coerce_entry_code(8, true, true, 0), None);
    assert_eq!(dispatch_entry(FreshStage::First, 8, true, true), None);
}
