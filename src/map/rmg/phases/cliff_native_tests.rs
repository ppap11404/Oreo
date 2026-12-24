//! Original-executable component comparisons; scene inputs are supplied by the
//! native producer, independently of the ordinary Generate regression.
use std::cell::RefCell;
use super::shore::PlacementResult;
/// One cliff-selector `0x57B440` call: tile, origin, AL, caller out-bool.
type Placement = (i32, (i32, i32), bool, bool);

thread_local! {
    /// Placements observed while a comparison records; `None` otherwise.
    static PLACEMENTS: RefCell<Option<Vec<Placement>>> = const { RefCell::new(None) };
}

/// Test hook in the cliff selector after each shared placement call.
pub(super) fn observe_placement(tile: i32, origin: (i32, i32), result: &PlacementResult) {
    PLACEMENTS.with_borrow_mut(|log| {
        if let Some(log) = log {
            log.push((tile, origin, result.complete, result.admitted));
        }
    });
}
