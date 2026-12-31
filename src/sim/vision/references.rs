//! Match-local player handles for an already admitted set. Never part of a
//! world checksum or replay. Callers still revalidate sight and ownership
//! on every use. Newly disclosed objects consume numbers in disclosure order.
use std::collections::BTreeMap;

// Below the superweapon and house tag bits, exact in JSON and wasm i64.
const BASE: u64 = 1 << 44;
const END: u64 = 1 << 46;

#[derive(Clone)]
pub struct ObserverHandles {
    next: u64,
    by_entity: BTreeMap<u64, u64>,
    by_handle: BTreeMap<u64, u64>,
    sweep: u64,
}

impl Default for ObserverHandles {
    fn default() -> Self {
        Self {
            next: BASE,
            by_entity: BTreeMap::new(),
            by_handle: BTreeMap::new(),
            sweep: BASE,
        }
    }
}

impl ObserverHandles {
    /// Reserved even after a view switch. An expired observer handle must
    /// never be retried as a literal simulation anchor.
    pub fn in_handle_range(value: u64) -> bool {
        (BASE..END).contains(&value)
    }

    pub fn expose(&mut self, id: u64) -> Option<u64> {
        if id == 0 || id >= END {
            return None;
        }
        if let Some(handle) = self.by_entity.get(&id) {
            return Some(*handle);
        }
        if self.next >= END {
            return None;
        }
        let handle = self.next;
        self.next += 1;
        self.by_entity.insert(id, handle);
        self.by_handle.insert(handle, id);
        Some(handle)
    }

    pub fn handle(&self, id: u64) -> Option<u64> {
        self.by_entity.get(&id).copied()
    }

    pub fn resolve(&self, handle: u64) -> Option<u64> {
        self.by_handle.get(&handle).copied()
    }

    /// A replayed branch can reuse a simulation ID from the abandoned
    /// future. Keep existing handles but never reuse a retired one.
    pub fn restore(&mut self, mut saved: Self) {
        saved.next = saved.next.max(self.next);
        *self = saved;
    }

    /// Only forget actually destroyed objects, never ones that left sight.
    /// Each call visits a bounded portion of the table in disclosure order.
    pub fn sweep_retired(&mut self, budget: usize, mut exists: impl FnMut(u64) -> bool) {
        if self.by_handle.is_empty() || budget == 0 {
            return;
        }
        let mut next = None;
        let mut dead = Vec::new();
        for (&handle, &id) in self.by_handle.range(self.sweep..).take(budget) {
            if !exists(id) {
                dead.push((handle, id));
            }
            next = Some(handle + 1);
        }
        self.sweep = next.filter(|&n| n < self.next).unwrap_or(BASE);
        for (handle, id) in dead {
            self.by_entity.remove(&id);
            self.by_handle.remove(&handle);
        }
    }
}

#[cfg(all(test, tests_sim_t_z))]
mod tests {
    use super::*;
    #[test]
    fn observer_references_survive_sight_loss_but_not_retirement_or_viewer_changes() {
        let mut a = ObserverHandles::default();
        let mut b = ObserverHandles::default();
        let mut rows = Vec::new();
        for i in 1..=1024 {
            let h = a.expose(91 * i).unwrap();
            assert_eq!(b.expose(i), Some(h));
            assert_eq!(a.resolve(i), None);
            rows.push(h);
        }
        let mut work = 0;
        for _ in 0..16 {
            a.sweep_retired(64, |id| {
                work += 1;
                id % 2 == 0
            });
        }
        assert_eq!(work, 1024);
        assert_eq!(a.resolve(rows[0]), None);
        assert_eq!(a.resolve(rows[1]), Some(182));
        let fresh = a.expose(91).unwrap();
        assert_ne!(fresh, rows[0]);
        let saved = a.clone();
        let abandoned = a.expose(33).unwrap();
        a.restore(saved);
        assert_eq!(a.resolve(abandoned), None);
        assert_ne!(a.expose(33), Some(abandoned));
        a.restore(ObserverHandles::default());
        assert_eq!(a.resolve(fresh), None);
        assert_ne!(a.expose(91), Some(fresh));
    }
}
