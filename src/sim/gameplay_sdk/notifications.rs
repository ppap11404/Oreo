//! Event fields shared by offline Forge traces and trial observations.
//! The runtime owns the committed snapshot. No entity or script lookup is
//! needed to inspect it, even if the subject is already gone.
use crate::sim::world::ObservedEvent;
use serde_json::Value;
use vera20k_wasm_ext::triggers::{EVENT_SHIELD_BROKEN, shield_break_damage};

/// Add the same scalar fields as the Lua event to an offline observer row.
/// Preserve the raw ABI words for tooling. Exposing the halves independently
/// also avoids packed-integer precision loss in JSON consumers.
pub fn add_observed_fields(row: &mut Value, event: &ObservedEvent) {
    if event.kind == EVENT_SHIELD_BROKEN {
        let (absorbed, overflow) = shield_break_damage(event.value2);
        row["raisedBinaryFrame"] = event.raised_binary_frame.into();
        row["hpBefore"] = event.value.into();
        row["absorbed"] = absorbed.into();
        row["overflow"] = overflow.into();
        row["reason"] = event.id.into();
    }
}
