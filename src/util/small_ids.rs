// Copyright (c) 2026 Halvor Nikolai Rusten and VERA20K contributors.
// SPDX-License-Identifier: GPL-3.0-only

//! Unordered membership for reverse references. Most targets have one
//! shooter, a few have thousands. Keep the common case allocation-free,
//! bound linear searches, and let each reader choose its own visit order.
use std::collections::BTreeSet;

const LINEAR_LIMIT: usize = 32;
const SHRINK_AT: usize = LINEAR_LIMIT / 4;

#[derive(Debug, Clone)]
enum Storage<const N: usize> {
    Inline([u64; N], u8),
    Few(Vec<u64>),
    Many(BTreeSet<u64>),
}

/// Holds each id once when its writer adds only new ids. Iteration order
/// varies with insertion history, so there is no equality on this type.
#[derive(Debug, Clone)]
pub(crate) struct SmallIds<const N: usize>(Storage<N>);

impl<const N: usize> Default for SmallIds<N> {
    fn default() -> Self {
        const { assert!(N > 0 && N <= u8::MAX as usize) };
        Self(Storage::Inline([0; N], 0))
    }
}

impl<const N: usize> SmallIds<N> {
    /// Add a new id. Do not pay for a tree for small, short-lived groups.
    pub(crate) fn add(&mut self, id: u64) {
        match &mut self.0 {
            Storage::Inline(slots, len) => {
                debug_assert!(!slots[..usize::from(*len)].contains(&id));
                if let Some(slot) = slots.get_mut(usize::from(*len)) {
                    *slot = id;
                    *len += 1;
                } else {
                    let mut all = Vec::with_capacity((N + 1).next_power_of_two());
                    all.extend_from_slice(slots);
                    all.push(id);
                    self.0 = Storage::Few(all);
                }
            }
            Storage::Few(all) => {
                debug_assert!(!all.contains(&id));
                if all.len() >= LINEAR_LIMIT {
                    let mut ordered: BTreeSet<_> = std::mem::take(all).into_iter().collect();
                    ordered.insert(id);
                    self.0 = Storage::Many(ordered);
                } else {
                    all.push(id);
                }
            }
            Storage::Many(all) => {
                let fresh = all.insert(id);
                debug_assert!(fresh);
            }
        }
    }

    /// The two thresholds prevent changes in membership around one size
    /// from continually paying to convert the whole collection.
    pub(crate) fn remove(&mut self, id: u64) -> bool {
        match &mut self.0 {
            Storage::Inline(slots, len) => {
                let Some(i) = slots[..usize::from(*len)].iter().position(|&v| v == id) else {
                    return false;
                };
                *len -= 1;
                slots[i] = slots[usize::from(*len)];
            }
            Storage::Few(all) => {
                if all.last() == Some(&id) {
                    all.pop();
                } else if let Some(i) = all.iter().position(|&v| v == id) {
                    all.swap_remove(i);
                } else {
                    return false;
                }
                if all.len() <= N / 2 {
                    let mut slots = [0; N];
                    slots[..all.len()].copy_from_slice(all);
                    self.0 = Storage::Inline(slots, all.len() as u8);
                }
            }
            Storage::Many(all) => {
                if !all.remove(&id) {
                    return false;
                }
                if all.len() <= SHRINK_AT {
                    self.0 = Storage::Few(all.iter().copied().collect());
                }
            }
        }
        true
    }

    pub(crate) fn contains(&self, id: u64) -> bool {
        match &self.0 {
            Storage::Inline(slots, len) => slots[..usize::from(*len)].contains(&id),
            Storage::Few(all) => all.contains(&id),
            Storage::Many(all) => all.contains(&id),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        match &self.0 {
            Storage::Inline(_, len) => *len == 0,
            Storage::Few(all) => all.is_empty(),
            Storage::Many(all) => all.is_empty(),
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = u64> + '_ {
        let (slice, tree): (&[u64], _) = match &self.0 {
            Storage::Inline(slots, len) => (&slots[..usize::from(*len)], None),
            Storage::Few(ids) => (ids.as_slice(), None),
            Storage::Many(ids) => (&[], Some(ids)),
        };
        slice.iter().chain(tree.into_iter().flatten()).copied()
    }
}

#[cfg(all(test, tests_util))]
mod tests {
    use super::SmallIds;

    fn sorted<const N: usize>(ids: &SmallIds<N>) -> Vec<u64> {
        let mut ids: Vec<u64> = ids.iter().collect();
        ids.sort_unstable();
        ids
    }

    /// Ids beyond the places in line go to the list, a removal anywhere
    /// keeps the rest, and the set reads empty only once every id left.
    #[test]
    fn holds_what_was_added_and_not_removed() {
        let mut ids = SmallIds::<2>::default();
        assert!(ids.is_empty());
        for id in [5, 3, 9, 7] {
            ids.add(id);
        }
        assert_eq!(sorted(&ids), vec![3, 5, 7, 9]);
        assert!(!ids.remove(4));
        assert!(ids.remove(3));
        assert_eq!(sorted(&ids), vec![5, 7, 9]);
        assert!(ids.remove(9));
        assert!(ids.contains(5) && ids.contains(7) && !ids.contains(9));
        assert!(ids.remove(5));
        assert!(ids.remove(7));
        assert!(ids.is_empty() && ids.iter().next().is_none());
        assert!(!ids.remove(7));
        ids.add(1);
        assert_eq!(sorted(&ids), vec![1]);
    }

    /// Against a sorted list: any order of adds and removes leaves the same
    /// ids.
    #[test]
    fn matches_a_plain_set_under_mixed_adds_and_removes() {
        let mut ids = SmallIds::<3>::default();
        let mut plain: Vec<u64> = Vec::new();
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        for _ in 0..2000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let id = state % 12;
            if plain.contains(&id) {
                assert!(ids.remove(id));
                plain.retain(|&held| held != id);
            } else {
                ids.add(id);
                plain.push(id);
            }
            plain.sort_unstable();
            assert_eq!(sorted(&ids), plain);
            assert_eq!(ids.is_empty(), plain.is_empty());
        }
    }

    #[test]
    fn arbitrary_fan_in_order_uses_bounded_lists_and_releases_the_tree() {
        assert!(std::mem::size_of::<SmallIds<2>>() <= 48);
        assert!(std::mem::size_of::<SmallIds<3>>() <= 56);
        for count in [1024u64, 4096, 8192] {
            for shuffle in [false, true] {
                let mut ids = SmallIds::<2>::default();
                for i in 0..count {
                    // Any odd multiplier permutes all residues of a power of two.
                    ids.add(if shuffle { i * 2753 % count } else { i });
                }
                assert_eq!(sorted(&ids), (0..count).collect::<Vec<_>>());
                let mut clone = ids.clone();
                let mut linear_bound = 0;
                let mut tree_ops = 0;
                for i in (0..count).rev() {
                    match &ids.0 {
                        super::Storage::Inline(_, n) => linear_bound += u64::from(*n),
                        super::Storage::Few(v) => linear_bound += v.len() as u64,
                        super::Storage::Many(_) => tree_ops += 1,
                    }
                    assert!(ids.contains(i));
                    assert!(ids.remove(i));
                    assert!(!ids.remove(i));
                    assert!(clone.remove(i * 3451 % count));
                }
                assert!(matches!(ids.0, super::Storage::Inline(_, 0)));
                assert!(clone.is_empty());
                assert!(linear_bound <= 36);
                assert_eq!(tree_ops, count - super::SHRINK_AT as u64);
                let old_descending_comparisons = (count - 2) * (count - 1) / 2;
                eprintln!(
                    "FANIN count={count} shuffle={shuffle} linear_bound={linear_bound} tree_ops={tree_ops} prior_sorted_comparisons={old_descending_comparisons}"
                );
            }
        }
    }

    #[test]
    fn oscillation_around_promotion_does_not_rebuild_the_tree() {
        let mut ids = SmallIds::<3>::default();
        for i in 0..=super::LINEAR_LIMIT as u64 {
            ids.add(i);
        }
        for i in 100..400 {
            assert!(ids.remove(1));
            ids.add(i);
            assert!(ids.remove(i));
            ids.add(1);
            assert!(matches!(ids.0, super::Storage::Many(_)));
        }
        for i in (0..=super::LINEAR_LIMIT as u64).rev() {
            assert!(ids.remove(i));
        }
        assert!(ids.is_empty());
    }
}
