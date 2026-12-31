//! Entity identity at the player RPC boundary. Simulation IDs are allocated
//! even for distant, concealed objects. Neither gaps in that sequence nor
//! the project digest belong in a human seat's observation.
use super::*;

use vera20k_core::sim::vision::ObserverHandles;

#[derive(Clone, Default)]
pub struct SeatReferences(ObserverHandles);

impl SeatReferences {
    pub fn restore(&mut self, saved: Self) {
        self.0.restore(saved.0)
    }
    pub(super) fn expose(&mut self, id: u64) -> Result<u64> {
        self.0.expose(id).context("player reference capacity")
    }

    pub(super) fn sweep(&mut self, sim: &Simulation) {
        self.0
            .sweep_retired(512, |id| sim.entities().get(id).is_some());
    }

    fn resolve(
        &self,
        value: &mut Value,
        target: bool,
        allowed: &impl Fn(u64, bool) -> bool,
    ) -> Result<()> {
        let handle = item(value.as_u64().context("expected integer entity ID")?)?;
        // Validate each position before parsing the next one. An old enemy
        // handle used as an actor must give the same rejection before and
        // after a death in fog, even if the target is invalid too.
        let id = self
            .0
            .resolve(handle)
            .filter(|id| allowed(*id, target))
            .context(if target {
                Denied("UnavailableTarget", "no visible target")
            } else {
                Denied(
                    "UnavailableActor",
                    "expected an active unit owned by this player",
                )
            })?;
        *value = json!(id);
        Ok(())
    }

    /// Only translate the entity positions in the command schema. Numbers
    /// in cells, group digits, bounded scalar values and type IDs stay literal.
    pub(super) fn decode_order(
        &self,
        order: &Value,
        allowed: impl Fn(u64, bool) -> bool,
    ) -> Result<Value> {
        let mut raw = order.clone();
        if let Some(actor) = raw.get_mut("actor") {
            self.resolve(actor, false, &allowed)?;
        }
        if let Some(target) = raw.get_mut("target") {
            self.resolve(target, true, &allowed)?;
        }
        if let Some(actors) = raw.get_mut("actors").and_then(Value::as_array_mut) {
            ensure!(actors.len() <= MAX_GROUP, "too many actors");
            for actor in actors {
                self.resolve(actor, false, &allowed)?;
            }
        }
        // Align the optional extension argument with UI.send: ordinary
        // signed values stay literal. Only an issued observer handle in
        // the reserved range is translated, subject to current sight.
        if raw.get("op").and_then(Value::as_str) == Some("command")
            && let Some(arg) = raw.get_mut("arg")
            && arg.as_u64().is_some_and(ObserverHandles::in_handle_range)
        {
            self.resolve(arg, true, &allowed)?;
        }
        Ok(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_allocations_do_not_shift_public_identifiers_or_grant_raw_access() -> Result<()> {
        let mut a = SeatReferences::default();
        let mut b = SeatReferences::default();
        let first = a.expose(1)?;
        assert_eq!(first, b.expose(938)?);
        assert_eq!(first, b.expose(938)?);
        let second = b.expose(2)?;
        assert_eq!(a.expose(700_000)?, second);
        let input = json!({"actor":first,"target":second,"actors":[second,first],"group":2,"cell":[2,1],"value":first});
        assert_eq!(
            b.decode_order(&input, |_, _| true)?,
            json!({"actor":938,"target":2,"actors":[2,938],"group":2,"cell":[2,1],"value":first})
        );
        for raw in [1, 2, 938, 77_777] {
            for invalid in [
                json!({"actor":raw}),
                json!({"target":raw}),
                json!({"actors":[first,raw]}),
            ] {
                assert!(b.decode_order(&invalid, |_, _| true).is_err());
            }
        }
        for n in [i32::MIN, 1, i32::MAX] {
            let scalar = json!({"op":"command","arg":n});
            assert_eq!(b.decode_order(&scalar, |_, _| false)?, scalar);
        }
        let by_handle = json!({"op":"command","arg":first});
        assert_eq!(
            b.decode_order(&by_handle, |id, target| target && id == 938)?["arg"],
            938
        );
        assert!(b.decode_order(&by_handle, |_, _| false).is_err());
        let mark = b.clone();
        let future = b.expose(22)?;
        b.restore(mark);
        assert!(
            b.decode_order(&json!({"actor":future}), |_, _| true)
                .is_err()
        );
        assert_eq!(b.expose(938)?, first);
        assert_ne!(b.expose(22)?, future);
        Ok(())
    }

    #[test]
    fn response_does_not_reveal_retirement_even_when_two_fields_fail() -> Result<()> {
        let mut retained = SeatReferences::default();
        let visible = retained.expose(1)?;
        let hidden = retained.expose(2)?;
        let mut expired = retained.clone();
        expired.0.sweep_retired(8, |id| id == 1);
        assert_eq!(expired.0.resolve(hidden), None);
        for (order, expected) in [
            (
                json!({"op":"attack","actor":hidden,"target":9000000}),
                "UnavailableActor",
            ),
            (
                json!({"op":"attack","actor":visible,"target":hidden}),
                "UnavailableTarget",
            ),
            (
                json!({"op":"group","actors":[visible,hidden,"invalid"]}),
                "UnavailableActor",
            ),
            (
                json!({"op":"attack","actor":visible,"target":hidden,"actors":["invalid"]}),
                "UnavailableTarget",
            ),
        ] {
            let deny =
                |refs: &SeatReferences| refs.decode_order(&order, |id, _| id == 1).unwrap_err();
            let first = deny(&retained);
            assert_eq!(first.downcast_ref::<Denied>().unwrap().0, expected);
            assert_eq!(first.to_string(), deny(&expired).to_string());
        }
        Ok(())
    }
}
