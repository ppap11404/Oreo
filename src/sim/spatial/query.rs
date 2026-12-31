//! Query populations keep their own authority and iteration order. A ground
//! list may contain the same building on many cells, and a flight tracker may
//! return the same bucket twice. Only the stored-pose search returns a set.

use crate::map::entities::EntityCategory;
use crate::sim::cell_rect::CellRef;
use crate::sim::entity_store::EntityStore;
use crate::sim::game_entity::GameEntity;
use crate::sim::intern::InternedId;
use crate::sim::movement::locomotor::MovementLayer;
use crate::sim::occupancy::{CellObjectMember, CellOccupancy, CellOccupant, OccupancyGrid};
use crate::sim::projectile::ProjectileStore;
use crate::sim::terrain_object::TerrainObjectStore;

/// Which caller owns the query. Never a rule, an entity filter or a sort key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpatialUse {
    Threat,
    AreaDamage,
    Field,
    Projectile,
    Launch,
}

/// One read, scoped to the action or scan. No state is kept on the world.
/// In ordinary builds this is zero-sized. Only a scoped test can force an
/// independent traversal or collect costs. Default is always unobserved.
#[derive(Default)]
pub(crate) struct SpatialQuery {
    #[cfg(test)]
    recording: Option<super::observation::Recording>,
}

impl SpatialQuery {
    #[inline]
    pub(crate) fn new(_usage: SpatialUse) -> Self {
        Self {
            #[cfg(test)]
            recording: super::observation::Recording::begin(_usage),
        }
    }

    #[inline]
    pub(crate) fn reference(&self) -> bool {
        #[cfg(test)]
        if let Some(recording) = &self.recording {
            return recording.reference;
        }
        false
    }

    /// Count only members actually consumed by a caller, including legitimate
    /// repetitions. Do not force a walk to its end for instrumentation.
    #[inline]
    pub(crate) fn candidate(&self) {
        #[cfg(test)]
        if let Some(recording) = &self.recording {
            recording.candidate();
        }
    }

    #[inline]
    pub(crate) fn updated(&self, _count: usize) {
        #[cfg(test)]
        if let Some(recording) = &self.recording {
            recording.updated(_count);
        }
    }

    #[inline]
    pub(crate) fn fallback(&self) {
        #[cfg(test)]
        if let Some(recording) = &self.recording {
            recording.fallback();
        }
    }

    /// The class pass precedes the global owner pass. Its admitted aircraft
    /// can also appear in the second pass. Never deduplicate across passes.
    #[inline]
    pub(crate) fn class<'a>(
        &'a self,
        store: &'a EntityStore,
        class: EntityCategory,
    ) -> impl Iterator<Item = &'a GameEntity> + 'a {
        let live = || store.values_of_category(class);
        #[cfg(test)]
        let values = super::observation::walk(
            (!self.reference()).then(live),
            self.reference()
                .then(|| store.values().filter(|e| e.category() == class).collect()),
        );
        #[cfg(not(test))]
        let values = live();
        values.inspect(move |_| self.candidate())
    }

    /// Apply the caller's decision on the same ordered population, loading
    /// full objects only for admitted rows. The reference reads each owner
    /// from its record and also finishes all gates before the first score.
    #[inline]
    pub(crate) fn by_owner<'s>(
        &self,
        store: &'s EntityStore,
        mut keep: impl FnMut(u64, InternedId) -> bool,
    ) -> impl Iterator<Item = &'s GameEntity> {
        #[cfg(test)]
        let full = self.reference().then(|| {
            store
                .iter_sorted()
                .filter_map(|(id, entity)| {
                    self.candidate();
                    keep(id, entity.owner()).then_some(entity)
                })
                .collect()
        });
        let live = || {
            store.values_of_owners(move |id, owner| {
                self.candidate();
                keep(id, owner)
            })
        };
        #[cfg(test)]
        {
            super::observation::walk((!self.reference()).then(live), full)
        }
        #[cfg(not(test))]
        live()
    }

    /// The first-hostile fast path is allowed to visit only occupants and to
    /// stop at the first offer. The caller proves the terrain gate is inert.
    #[inline]
    pub(crate) fn residents<'a>(
        &'a self,
        row: &'a CellOccupancy,
        layer: MovementLayer,
    ) -> impl Iterator<Item = &'a CellOccupant> + 'a {
        row.iter_layer(layer).inspect(move |_| self.candidate())
    }

    /// Retain the resolved center, the flight tracker's bucket traversal and
    /// each bucket's entry order. Height and class gates differ per caller.
    #[inline]
    pub(crate) fn airborne<'a>(
        &'a self,
        entities: &'a EntityStore,
        center: &CellRef<'_>,
        radius_cells: i32,
        extent: (u16, u16),
    ) -> impl Iterator<Item = u64> + use<'a> {
        let live = || entities.airborne_in_query_order(center, radius_cells, extent);
        #[cfg(test)]
        let ids = super::observation::walk(
            (!self.reference()).then(live),
            self.reference()
                .then(|| entities.reference_airborne(center, radius_cells, extent)),
        );
        #[cfg(not(test))]
        let ids = live();
        ids.inspect(move |_| self.candidate())
    }

    /// Obtain each list only when the caller reaches the cell. In particular,
    /// a wall or ore callback may change it after the previous cell. Ground
    /// terrain can be the sole resident of a cell without an occupancy row.
    #[inline]
    pub(crate) fn cell<'a>(
        &'a self,
        grid: &'a OccupancyGrid,
        cell: (u16, u16),
        layer: MovementLayer,
        terrain: Option<&'a TerrainObjectStore>,
    ) -> impl Iterator<Item = CellObjectMember> + 'a {
        let live = || {
            let terrain_ids = terrain
                .filter(|_| layer == MovementLayer::Ground)
                .into_iter()
                .flat_map(move |objects| objects.members_at(cell));
            grid.cell_objects(cell.0, cell.1, layer, terrain_ids)
        };
        #[cfg(test)]
        let members = super::observation::walk(
            (!self.reference()).then(live),
            self.reference()
                .then(|| super::observation::reference_cell(grid, cell, layer, terrain)),
        );
        #[cfg(not(test))]
        let members = live();
        members.inspect(move |_| self.candidate())
    }

    /// Freeze only candidate IDs before taking any read-only world views.
    /// None chooses the original full traversal. A finite range bounds XY,
    /// but comparing an exact circle would reject integer-sqrt boundary hits.
    pub(crate) fn pose_ids(
        &self,
        store: &mut EntityStore,
        origin: [i32; 2],
        radius: i32,
    ) -> Option<Vec<u64>> {
        let ids = if self.reference() || store.len() < 128 {
            None
        } else {
            super::BucketRange::swept(origin, origin, radius, 256.min(store.len() / 4))
                .and_then(|area| store.local_pose_candidates(area, self))
        };
        if ids.is_none() {
            self.fallback();
        }
        ids
    }

    #[inline]
    pub(crate) fn poses<'a>(
        &'a self,
        store: &'a EntityStore,
        ids: Option<&'a [u64]>,
    ) -> impl Iterator<Item = (u64, &'a GameEntity)> + 'a {
        let all = ids
            .is_none()
            .then(|| store.iter_sorted())
            .into_iter()
            .flatten();
        let local = ids
            .into_iter()
            .flatten()
            .filter_map(move |&id| store.get(id).map(|entity| (id, entity)));
        all.chain(local).inspect(move |_| self.candidate())
    }

    pub(crate) fn projectile_ids(
        &self,
        store: &mut ProjectileStore,
        origin: [i32; 2],
        radius: i32,
    ) -> Option<Vec<u64>> {
        let ids = if self.reference() {
            None
        } else {
            store.projectiles_near(origin, radius, self)
        };
        if ids.is_none() {
            self.fallback();
        }
        ids
    }

    /// Before firing, retain just the same-source ids already present in the
    /// allocation suffix. Ordinarily that suffix is empty. An isolated scene
    /// may have injected rounds without advancing the world's cursor.
    pub(crate) fn before_launch(
        &self,
        store: &ProjectileStore,
        first: u64,
        source: u64,
    ) -> LaunchWindow<'_> {
        let previous = store
            .launch_candidates(first, self)
            .filter_map(|(id, p)| (p.source_id() == source).then_some(id))
            .collect();
        LaunchWindow {
            query: self,
            first,
            source,
            previous,
        }
    }
}

/// No projectile borrow crosses the synchronous fire callback. The stable ID
/// allocator can also issue ids for animations, fragments, and other actors.
pub(crate) struct LaunchWindow<'a> {
    query: &'a SpatialQuery,
    first: u64,
    source: u64,
    previous: Vec<u64>,
}

impl LaunchWindow<'_> {
    pub(crate) fn first_match(
        self,
        store: &ProjectileStore,
        mut accepts: impl FnMut(&crate::sim::projectile::Projectile) -> bool,
    ) -> Option<u64> {
        let mut matches =
            store
                .launch_candidates(self.first, self.query)
                .filter_map(|(id, shot)| {
                    (shot.source_id() == self.source
                        && self.previous.binary_search(&id).is_err()
                        && accepts(shot))
                    .then_some(id)
                });
        // The production iterator is ascending. The comparison deliberately
        // retains the old whole-sequence minimum and counts every visit.
        #[cfg(test)]
        if self.query.reference() {
            return matches.min();
        }
        matches.next()
    }
}
