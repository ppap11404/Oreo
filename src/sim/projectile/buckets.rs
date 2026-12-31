//! Optional index of the last committed bullet positions. A flight intent
//! belongs to its worker until commit. All filters, including height, use
//! the live bullet. A radius search does not infer travel from launch_origin.
use super::{Projectile, ProjectileStore, Touched};
use crate::sim::spatial::{Bucket, BucketRange, world_bucket};
use crate::sim::touch_log::live_read_check_enabled;
use crate::util::lookup_hash::LookupMap;

pub(super) const SPATIAL: usize = 1;

pub(super) fn key(projectile: &Projectile) -> Bucket {
    let p = projectile.position();
    world_bucket(i64::from(p.x), i64::from(p.y))
}

#[derive(Default, Debug)]
pub(super) struct Cache {
    grid: Option<Box<Grid>>,
    deferred: bool,
}

impl Cache {
    pub(super) fn active(&self) -> bool {
        self.grid.is_some()
    }
}

// Copying a scene never publishes an old index.
impl Clone for Cache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for Cache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Cache {}

/// Flights have high churn. The reverse slot makes removal constant time
/// even for tightly packed salvos. Never observe hash-table or bucket order.
#[derive(Debug, Default)]
struct Grid {
    rows: LookupMap<Bucket, Vec<u64>>,
    slots: LookupMap<u64, (Bucket, usize)>,
}

impl Grid {
    fn refresh(&mut self, id: u64, bullet: Option<&Projectile>) {
        let new = bullet.map(key);
        if let Some(&(old, slot)) = self.slots.get(&id) {
            if new == Some(old) {
                return;
            }
            let row = self.rows.get_mut(&old).expect("bullet bucket");
            let removed = row.swap_remove(slot);
            debug_assert_eq!(removed, id);
            if let Some(moved) = row.get(slot) {
                self.slots.get_mut(moved).expect("swapped bullet").1 = slot;
            }
            if row.is_empty() {
                self.rows.remove(&old);
            }
            if new.is_none() {
                self.slots.remove(&id);
            }
        }
        if let Some(bucket) = new {
            let row = self.rows.entry(bucket).or_default();
            self.slots.insert(id, (bucket, row.len()));
            row.push(id);
        }
    }

    fn read(&self, area: BucketRange, limit: usize) -> Option<Vec<u64>> {
        let mut found = Vec::new();
        for bucket in area.keys() {
            if let Some(row) = self.rows.get(&bucket) {
                if row.len() > limit - found.len() {
                    return None;
                }
                found.extend_from_slice(row);
            }
        }
        found.sort_unstable();
        Some(found)
    }
}

impl ProjectileStore {
    /// Do not allocate a grid until a localized read can use it. None
    /// always requests an ordinary scan, never an empty result.
    pub(crate) fn local_projectiles(&mut self, at: [i32; 2], range: i32) -> Option<Vec<u64>> {
        if self.len() < 64 {
            return None;
        }
        let area = BucketRange::swept(at, at, range, 256.min(self.len() / 4))?;
        // A first request in the middle of a mass launch can otherwise
        // build the whole grid only to immediately decline it. Sample both
        // ends of the committed sequence. A false positive merely chooses
        // the ordinary traversal. Never use nth_key here: sparse storage
        // can require a walk through the entire live sequence.
        if !self.spatial.active() && !self.spatial.deferred {
            let sample = self
                .projectiles
                .values()
                .take(6)
                .chain(self.projectiles.values().rev().take(6));
            if sample.filter(|p| !area.contains(key(p))).take(3).count() < 3 {
                // Defer at most once. The ends could be entirely
                // unrepresentative of repeated searches in the middle.
                self.spatial.deferred = true;
                return None;
            }
        }
        // A concentrated salvo is cheaper to read sequentially than to
        // sort most ids and look them up again. Both paths keep the same
        // exact predicates and stable visitation order.
        self.read_projectiles(area, self.len() / 3)
    }

    #[cfg(test)]
    fn projectiles_in(&mut self, area: BucketRange) -> Vec<u64> {
        self.read_projectiles(area, usize::MAX).unwrap()
    }

    fn read_projectiles(&mut self, area: BucketRange, limit: usize) -> Option<Vec<u64>> {
        let grid = match (self.spatial.grid.take(), self.touched.take(SPATIAL)) {
            (Some(mut grid), Touched::Ids(ids)) => {
                for id in ids {
                    grid.refresh(id, self.get(id));
                }
                grid
            }
            _ => {
                let mut grid = Box::<Grid>::default();
                grid.slots.reserve(self.len());
                for (&id, bullet) in self.iter() {
                    grid.refresh(id, Some(bullet));
                }
                grid
            }
        };
        let found = self.spatial.grid.insert(grid).read(area, limit)?;
        debug_assert!(
            !live_read_check_enabled()
                || found.iter().copied().eq(self
                    .iter()
                    .filter_map(|(&id, bullet)| { area.contains(key(bullet)).then_some(id) })),
            "bullet buckets differ from committed positions"
        );
        Some(found)
    }

    /// The slice, if present, must contain a frozen stable-id ordered set.
    /// Revalidate each id on access. The fallback traverses the original
    /// iterator directly, without collecting the whole map first.
    pub(crate) fn projectile_candidates<'a>(
        &'a self,
        ids: Option<&'a [u64]>,
    ) -> impl Iterator<Item = (u64, &'a Projectile)> + 'a {
        let all = ids.is_none().then(|| self.iter()).into_iter().flatten();
        let local = ids
            .into_iter()
            .flatten()
            .filter_map(move |id| self.get(*id).map(|p| (id, p)));
        all.chain(local).map(|(&id, bullet)| (id, bullet))
    }
}

#[cfg(all(test, tests_sim_p_s))]
#[path = "bucket_tests.rs"]
mod tests;
