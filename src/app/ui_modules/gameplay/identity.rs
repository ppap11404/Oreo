//! Gameplay HUD references. Only admitted objects are disclosed. Internally
//! attached labels and orders retain their authoritative object identities.
use super::{ClientView, LocalState, Targeting, packet};
use crate::sim::ext_modules::client_reads::sees_object;
use crate::sim::vision::ObserverHandles;
use serde_json::Value;

#[derive(Clone, Copy, Default)]
pub(super) struct Subject {
    pub raw: i64,
    pub handle: i64,
}

impl Subject {
    fn expose(local: &mut LocalState, raw: i64) -> Option<Self> {
        let handle = local.disclose(raw);
        (handle > 0).then_some(Self { raw, handle })
    }

    pub(super) fn selected(view: &ClientView<'_>, local: &mut LocalState) -> Self {
        view.local
            .selected
            .first()
            .copied()
            .and_then(|id| i64::try_from(id).ok())
            .filter(|&raw| active(view, raw))
            .and_then(|raw| Self::expose(local, raw))
            .unwrap_or_default()
    }

    /// A literal and a typed binding both arrive as observer handles.
    /// Only an explicitly empty subject can fall back to a waypoint.
    pub(super) fn callout(
        view: &ClientView<'_>,
        local: &mut LocalState,
        reference: i64,
        waypoint: bool,
    ) -> Option<Self> {
        if reference == 0 {
            return waypoint.then(Self::default);
        }
        let raw = visible_anchor(view, local, reference)?;
        Self::expose(local, raw)
    }
}

/// Simulation reads also know about a player's own corpses and passengers.
/// A HUD subject must additionally have a current, live presentation. Keep
/// the SDK's projectile checks when the reference is not a Techno.
fn active(view: &ClientView<'_>, raw: i64) -> bool {
    raw > 0
        && sees_object(view, raw)
        && view
            .frame
            .runtime
            .simulation
            .entities()
            .get(raw as u64)
            .is_none_or(|unit| {
                unit.is_alive()
                    && unit.is_object_alive()
                    && !unit.in_limbo()
                    && !unit.passenger_role().is_inside_transport()
            })
}

/// No numeric literal can authorize itself, even when it equals an owned ID.
pub(super) fn visible_anchor(
    view: &ClientView<'_>,
    local: &LocalState,
    reference: i64,
) -> Option<i64> {
    let handle = u64::try_from(reference).ok()?;
    if !ObserverHandles::in_handle_range(handle) {
        return None;
    }
    let raw = local.resolve(reference)?;
    active(view, raw).then_some(raw)
}

/// Recheck both ends of the current shot, including deferred keyframes.
/// A lent presentation can only use this answer for the same simulation tick.
pub(super) fn camera(
    view: &ClientView<'_>,
    local: &LocalState,
    director: &mut crate::app::presentation::story::Director,
) {
    let sim = &view.frame.runtime.simulation;
    director.bind_subjects(sim.session().binary_frame(), |handle| {
        let raw = visible_anchor(view, local, i64::try_from(handle).ok()?)?;
        sim.entities().get(raw as u64).map(|_| raw as u64)
    });
}

/// Only follow/target are object references. FX handles, parameters and
/// coordinates belong to other namespaces. Never drop a bad field and
/// accidentally let the rest of the command fall back to another location.
pub(super) fn resolve_fx(view: &ClientView<'_>, local: &LocalState, command: &mut Value) -> bool {
    for field in ["follow", "target"] {
        let Some(value) = command.get_mut(field).filter(|v| !v.is_null()) else {
            continue;
        };
        let Some(raw) = value
            .as_i64()
            .and_then(|id| visible_anchor(view, local, id))
        else {
            return false;
        };
        *value = Value::from(raw);
    }
    true
}

/// Resolve an explicit oversized handle only at the input boundary. The
/// gameplay VM still receives an ordinary signed 32-bit argument. Never
/// truncate or reinterpret signed scalars, house references or packed cells.
fn wire_argument(view: &ClientView<'_>, local: &LocalState, value: i64) -> Option<i32> {
    if let Ok(scalar) = i32::try_from(value) {
        return Some(scalar);
    }
    let raw = local.handles.resolve(u64::try_from(value).ok()?)?;
    let arg = i32::try_from(raw).ok()?;
    sees_object(view, i64::from(arg)).then_some(arg)
}

pub(super) fn encode(
    view: &ClientView<'_>,
    local: &LocalState,
    request: Targeting,
    target: i64,
) -> Option<(Vec<u8>, i64)> {
    if (request.actor != 0 && !sees_object(view, request.actor))
        || (request.kind == 2 && !sees_object(view, target))
    {
        return None;
    }
    let original = request.action.arg;
    if i32::try_from(original).is_err() && !request.route.accepts_object() {
        return None;
    }
    let arg = wire_argument(view, local, original)?;
    let bytes = packet(
        request.route.slot,
        &request.action.command,
        request.actor,
        request.kind,
        target,
        arg,
    )?;
    Some((bytes, original))
}

/// Only SDK fields and explicit View.object publications arrive here. Values
/// published by a project remain ordinary numbers even if they equal an ID.
pub(super) fn field(view: &ClientView<'_>, local: &mut LocalState, value: i64) -> i64 {
    if active(view, value) {
        local.disclose(value)
    } else {
        0
    }
}

/// Project numbers stay numbers, including ones equal to live object IDs.
/// Only the SDK and View.object can publish a typed reference. The active
/// cast sequence is shared by all houses, so ordinary players see a flag.
pub(super) fn projection(
    view: &ClientView<'_>,
    local: &mut LocalState,
    selected: Subject,
    scope: i64,
    key: &str,
    value: i64,
    full_trace: bool,
) -> i64 {
    let suffix = key.split_once(':').map_or("", |(_, suffix)| suffix);
    let unit = scope > 0 && scope == selected.raw;
    if suffix.starts_with('@')
        || unit && suffix == "ai.target"
        || scope > 0
            && scope == view.frame.viewer.house
            && crate::sim::ext_modules::client_reads::house_object_field(key)
    {
        field(view, local, value)
    } else if unit && suffix.starts_with("casting.") && !full_trace {
        i64::from(value != 0)
    } else {
        value
    }
}
