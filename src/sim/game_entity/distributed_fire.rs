//! Techno's paired candidates/scores (+458/+440) and fired history (+470).
//! Native709550 selects without RNG;707BCE..707CA4 removes first occurrences.
//! Shared scoring, class target assignment and pointer broadcast remain with
//! their existing owners. Native executable controls: distributed_fire.json.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use super::GameEntity;
use crate::sim::combat::TargetKind;

/// One accepted EvaluateCandidate result, before GreatestThreat's best keep.
/// The optional identity preserves native NULL controls; actual scanners
/// append represented entities and FireAt can remember a Cell target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) struct DistributedFireCandidate {
    pub(crate) target: Option<TargetKind>,
    pub(crate) score: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct DistributedFireState {
    candidates: Vec<DistributedFireCandidate>,
    history: Vec<Option<TargetKind>>,
}

impl crate::util::sparse::SparseDefault for DistributedFireState {
    fn sparse_default() -> &'static Self {
        static DEFAULT: std::sync::LazyLock<DistributedFireState> =
            std::sync::LazyLock::new(DistributedFireState::default);
        &DEFAULT
    }
}

impl DistributedFireState {
    ///709550: empty means NO setter call; a nonempty list whose usable scores
    /// are <=0 calls AssignTarget(NULL). First equal scores retain their order.
    fn select(&mut self) -> Option<Option<TargetKind>> {
        if self.candidates.is_empty() {
            self.history.clear();
            return None;
        }
        // Only membership is read from these temporary sets, never iteration:
        // hash seeding therefore cannot change the ordered native decisions.
        let current: HashSet<_> = self.candidates.iter().map(|entry| entry.target).collect();
        self.history.retain(|target| current.contains(target));
        let visited: HashSet<_> = self.history.iter().copied().collect();
        let unused = self
            .candidates
            .iter()
            .any(|entry| !visited.contains(&entry.target));
        if !unused {
            self.history.clear();
        }
        let mut best = None;
        let mut best_score = 0;
        for entry in &self.candidates {
            if (!unused || !visited.contains(&entry.target)) && entry.score > best_score {
                best = entry.target;
                best_score = entry.score;
            }
        }
        Some(best)
    }

    fn pointer_expired(&mut self, expired: Option<TargetKind>) {
        if let Some(index) = self
            .candidates
            .iter()
            .position(|entry| entry.target == expired)
        {
            self.candidates.remove(index);
        }
        if let Some(index) = self.history.iter().position(|target| *target == expired) {
            self.history.remove(index);
        }
    }
}

impl GameEntity {
    pub(crate) fn distributed_fire_candidates(&self) -> &[DistributedFireCandidate] {
        &self.seldom.distributed_fire.candidates
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn distributed_fire_history(&self) -> &[Option<TargetKind>] {
        &self.seldom.distributed_fire.history
    }

    /// GreatestThreat6F8F80..6F8FA5 replaces only candidates/scores, never history.
    pub(crate) fn replace_distributed_fire_candidates(
        &mut self,
        candidates: Vec<DistributedFireCandidate>,
    ) {
        let _ = self.note_names();
        self.seldom.distributed_fire.candidates = candidates;
    }

    pub(crate) fn select_distributed_fire_target(&mut self) -> Option<Option<TargetKind>> {
        self.seldom.distributed_fire.select()
    }

    /// FireAt6FF872..6FF8EB appends its argument before the class null setter.
    pub(crate) fn remember_distributed_fire_target(&mut self, target: TargetKind) {
        let _ = self.note_names();
        self.seldom.distributed_fire.history.push(Some(target));
    }

    /// Outside PointerExpired's control/sensor gate, after the Techno forwards.
    pub(crate) fn distributed_fire_pointer_expired(&mut self, expired: u64) {
        self.seldom
            .distributed_fire
            .pointer_expired(Some(TargetKind::Entity(expired)));
    }

    pub(crate) fn distributed_fire_references(&self) -> impl Iterator<Item = u64> + '_ {
        self.seldom
            .distributed_fire
            .candidates
            .iter()
            .map(|entry| entry.target)
            .chain(self.seldom.distributed_fire.history.iter().copied())
            .filter_map(|target| match target {
                Some(TargetKind::Entity(id)) => Some(id),
                _ => None,
            })
    }

    /// Successful Unit74451C/Aircraft41B4DC/Infantry521A0C/Building453ECF
    /// Load calls NoInit -> Techno6F43AB..6F4410, constructing empty vectors.
    /// Raw saved vector headers have no element swizzles. Clear BEFORE strong
    /// reference restoration; mechanical serde/Clone does not call this.
    pub(crate) fn clear_distributed_fire_after_load(&mut self) {
        self.seldom.distributed_fire = crate::util::sparse::Sparse::default();
    }

    /// Native CRC70C51A..70C599 includes paired order/scores and fired history.
    pub(crate) fn hash_distributed_fire(&self, hasher: &mut impl Hasher) {
        // Preserve existing idle streams; nonempty runtime state is independent.
        if !self.seldom.distributed_fire.candidates.is_empty()
            || !self.seldom.distributed_fire.history.is_empty()
        {
            0x0070_9550u32.hash(hasher);
            self.seldom.distributed_fire.candidates.hash(hasher);
            self.seldom.distributed_fire.history.hash(hasher);
        }
    }
}

#[cfg(all(test, tests_sim_c_g))]
mod tests {
    use super::*;

    #[test]
    fn sparse_distributed_fire_avoids_default_storage_and_roundtrips() {
        let mut state = crate::util::sparse::Sparse::<DistributedFireState>::default();
        assert!(!state.is_stored());
        let bytes = crate::util::save_codec::serialize(&state).unwrap();
        assert_eq!(
            bytes,
            crate::util::save_codec::serialize(&DistributedFireState::default()).unwrap()
        );

        state.candidates.push(DistributedFireCandidate {
            target: Some(TargetKind::Entity(7)),
            score: 3,
        });
        state.history.push(Some(TargetKind::Entity(7)));
        assert!(state.is_stored());
        let bytes = crate::util::save_codec::serialize(&state).unwrap();
        let loaded: crate::util::sparse::Sparse<DistributedFireState> =
            crate::util::save_codec::deserialize(&bytes).unwrap();
        assert!(loaded.is_stored());
        assert_eq!(*loaded, *state);
    }

}
