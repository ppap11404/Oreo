//! Derived views of current targets. There is only one writer of the
//! underlying field and one reader of its dirty log. Archive, suspended
//! and source references belong to expiry, never to a stop-fire sweep.

use super::{BTreeSet, EntityStore, ExpiryListeners, LookupMap, ProjectileStore, SpawnManagerStore};
use crate::map::cell_index::{CellGrid, NativeCellIdentity};
use crate::map::resolved_terrain::ResolvedTerrainGrid;
use crate::sim::combat::TargetKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Aim {
    Entity(u64),
    Cell(Option<(u16, u16)>),
}

impl Aim {
    fn of(target: TargetKind, grid: Option<CellGrid>) -> Self {
        match target {
            TargetKind::Entity(id) => Self::Entity(id),
            TargetKind::Cell(x, y) => Self::Cell(match grid {
                Some(grid) => grid.canonical_coord(i32::from(x), i32::from(y)),
                None => Some((x, y)),
            }),
        }
    }
}

/// Only live TarComs. Keep the raw coordinates so that installing terrain
/// or changing the packed row stride does not require a world rescan.
#[derive(Debug, Clone, Default)]
pub(super) struct ActiveTargets {
    by_owner: LookupMap<u64, TargetKind>,
    rows: BTreeSet<(Aim, u64)>,
    cell_ids: BTreeSet<u64>,
    grid: Option<CellGrid>,
}

impl ActiveTargets {
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.by_owner.is_empty() && self.rows.is_empty() && self.cell_ids.is_empty()
    }

    /// A full reread contains only live ids. Evict missing owners even
    /// when the only thing they held was a Cell, absent from broad expiry.
    pub(super) fn forget_missing(&mut self, live: &[u64]) {
        let mut gone: Vec<_> = self
            .by_owner
            .keys()
            .copied()
            .filter(|id| live.binary_search(id).is_err())
            .collect();
        gone.sort_unstable();
        for id in gone {
            self.replace(id, None);
        }
    }

    pub(super) fn held(&self, id: u64) -> Option<TargetKind> {
        self.by_owner.get(&id).copied()
    }

    pub(super) fn replace(&mut self, id: u64, next: Option<TargetKind>) {
        let old = self.held(id);
        if old == next {
            return;
        }
        if let Some(old) = old {
            self.rows.remove(&(Aim::of(old, self.grid), id));
            if matches!(old, TargetKind::Cell(..)) {
                self.cell_ids.remove(&id);
            }
            self.by_owner.remove(&id);
        }
        if let Some(next) = next {
            self.by_owner.insert(id, next);
            self.rows.insert((Aim::of(next, self.grid), id));
            if matches!(next, TargetKind::Cell(..)) {
                self.cell_ids.insert(id);
            }
        }
    }

    fn select_grid(&mut self, grid: Option<CellGrid>) {
        if self.grid != grid {
            for &id in &self.cell_ids {
                let held = self.by_owner[&id];
                self.rows.remove(&(Aim::of(held, self.grid), id));
                self.rows.insert((Aim::of(held, grid), id));
            }
            self.grid = grid;
        }
    }

    fn next_below(
        &mut self,
        target: TargetKind,
        terrain: Option<&ResolvedTerrainGrid>,
        below: Option<u64>,
    ) -> Option<u64> {
        let max = match below {
            Some(bound) => bound.checked_sub(1)?,
            None => u64::MAX,
        };
        if let TargetKind::Cell(..) = target {
            // A hole in the allocation mask and an off-map coordinate both
            // refer to the same dummy. Only this rare case needs to test
            // the current allocation of other held cells. Read the existing
            // identity without restamping the dummy. The descending cursor
            // visits each cell holder at most once in the whole sweep.
            if let Some(terrain) = terrain
                && target.cell_identity(terrain) == Some(NativeCellIdentity::Dummy)
            {
                return self.cell_ids.range(..=max).rev().copied().find(|id| {
                    self.by_owner[id].cell_identity(terrain) == Some(NativeCellIdentity::Dummy)
                });
            }
            self.select_grid(terrain.map(ResolvedTerrainGrid::cell_grid));
        }
        let aim = Aim::of(target, self.grid);
        self.rows
            .range((aim, 0)..=(aim, max))
            .next_back()
            .map(|&(_, id)| id)
    }
}

impl ExpiryListeners {
    /// Cloak takes a snapshot in construction order before detaching.
    pub(in crate::sim::world) fn targeters(
        &mut self,
        entities: &mut EntityStore,
        spawn_managers: &SpawnManagerStore,
        target_id: u64,
    ) -> Vec<u64> {
        self.check_attached();
        self.refresh_entities(entities, spawn_managers);
        let aim = Aim::Entity(target_id);
        self.targets
            .rows
            .range((aim, 0)..=(aim, u64::MAX))
            .map(|&(_, id)| id)
            .collect()
    }

    /// Stop-fire reads a live descending cursor. Callbacks can switch a
    /// lower id's target, take a nested snapshot, or remove the next id.
    /// Never hold a position into the tree across those callbacks.
    pub(in crate::sim::world) fn next_targeter(
        &mut self,
        entities: &mut EntityStore,
        spawn_managers: &SpawnManagerStore,
        target: TargetKind,
        terrain: Option<&ResolvedTerrainGrid>,
        below: Option<u64>,
    ) -> Option<u64> {
        self.check_attached();
        self.refresh_entities(entities, spawn_managers);
        self.targets.next_below(target, terrain, below)
    }

    /// Projectile expiry already indexes all held ids including the source
    /// and awaited animation. Only a matching current target loses lock.
    pub(in crate::sim) fn projectiles_targeting(
        &mut self,
        projectiles: &mut ProjectileStore,
        target: u64,
    ) -> Vec<u64> {
        let mut ids = self.projectiles_reached_by(projectiles, target);
        ids.retain(|&id| {
            projectiles
                .get(id)
                .is_some_and(|p| p.target().object_id() == Some(target))
        });
        ids.reverse();
        #[cfg(test)]
        {
            let mut slow: Vec<_> = projectiles
                .iter()
                .filter_map(|(&id, p)| (p.target().object_id() == Some(target)).then_some(id))
                .collect();
            slow.reverse();
            assert_eq!(
                ids, slow,
                "lost lock must visit exactly the targeting bullets"
            );
        }
        ids
    }
}
