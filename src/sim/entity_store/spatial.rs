//! Broad phase over *stored* entities. This population includes passengers,
//! garrisons, airborne objects, dead and limbo records until physical removal.
//! It is independent of Foundation/OCC membership and AircraftTracker order.
//! Consumers read the current record for height, bridge layer, life, visibility
//! and their exact shape. A query freezes only ids, never entity references.

use super::{EntityStore, GameEntity, LookupMap, TouchReader, Touched};
use crate::sim::movement::ground_pose::position_world_xy;
use crate::sim::spatial::{Bucket, BucketRange, SpatialQuery, cell_bucket, world_bucket};
use crate::sim::touch_log::live_read_check_enabled;

/// A Walk step may put the subcell offset across a bucket boundary before
/// changing the logical cell. Rectangles and circles must both be complete.
fn keys(entity: &GameEntity) -> [Bucket; 2] {
    let p = &entity.position;
    let [x, y] = position_world_xy(p);
    [
        cell_bucket(i64::from(p.rx()), i64::from(p.ry())),
        world_bucket(i64::from(x), i64::from(y)),
    ]
}

fn distinct([cell, pose]: [Bucket; 2]) -> impl Iterator<Item = Bucket> {
    std::iter::once(cell).chain((pose != cell).then_some(pose))
}

/// One membership change. An id occurs at most once per bucket in a batch.
#[derive(Clone, Copy)]
struct Edit {
    key: Bucket,
    id: u64,
    insert: bool,
}

impl Edit {
    fn apply(self, row: &mut Vec<u64>) {
        let at = row.partition_point(|&other| other < self.id);
        if self.insert {
            debug_assert_ne!(row.get(at), Some(&self.id));
            row.insert(at, self.id);
        } else {
            let removed = row.remove(at);
            debug_assert_eq!(removed, self.id);
        }
    }
}

/// Merge sorted edits with the existing sorted run. A mass departure near
/// the front of one crowded bucket must not shift its whole tail per object.
fn merge(row: &mut Vec<u64>, edits: &[Edit]) {
    if let [one] = edits {
        one.apply(row);
        return;
    }
    let added = edits.iter().filter(|edit| edit.insert).count();
    let removed = edits.len() - added;
    let mut next = Vec::with_capacity(row.len() - removed + added);
    let mut old = row.as_slice();
    for &edit in edits {
        if old.first().is_some_and(|&id| id < edit.id) {
            let keep = old.partition_point(|&id| id < edit.id);
            next.extend_from_slice(&old[..keep]);
            old = &old[keep..];
        }
        if edit.insert {
            debug_assert_ne!(old.first(), Some(&edit.id));
            next.push(edit.id);
        } else {
            debug_assert_eq!(old.first(), Some(&edit.id));
            old = &old[1..];
        }
    }
    next.extend_from_slice(old);
    *row = next;
}

#[derive(Debug, Default)]
pub(super) struct StoredPoseIndex {
    /// Sorted stable ids per bucket. Hash table iteration never selects a target.
    buckets: LookupMap<Bucket, Vec<u64>>,
    /// Previous memberships by stable id, independent of slot moves and reuse.
    previous: LookupMap<u64, [Bucket; 2]>,
}

impl StoredPoseIndex {
    fn build(store: &EntityStore) -> Self {
        let mut index = Self::default();
        index.previous.reserve(store.len());
        for (id, entity) in store.iter_sorted() {
            let pair = keys(entity);
            for key in distinct(pair) {
                index.buckets.entry(key).or_default().push(id);
            }
            index.previous.insert(id, pair);
        }
        index
    }

    fn update(&mut self, store: &EntityStore, mut ids: Vec<u64>, query: &SpatialQuery) {
        ids.sort_unstable();
        ids.dedup();
        let batch = ids.len() > 1;
        let mut pending = Vec::new();
        for id in ids {
            // Only the final state matters, even after removal/replacement in
            // the same batch. Most hand-outs change neither membership.
            let old = self.previous.get(&id).copied();
            let new = store.get(id).map(keys);
            if old == new {
                continue;
            }
            query.updated(1);
            let mut edit = |key, insert| {
                let row = self.buckets.entry(key).or_default();
                if insert && row.last().is_none_or(|&last| last < id) {
                    // Ids arrive ascending, so appends can also precede the
                    // merge of any pending edits to smaller ids.
                    row.push(id);
                } else if batch && row.len() > 1 {
                    pending.push(Edit { key, id, insert });
                } else {
                    Edit { key, id, insert }.apply(row);
                    if row.is_empty() {
                        self.buckets.remove(&key);
                    }
                }
            };
            if let Some(pair) = old {
                for key in distinct(pair) {
                    if !new.is_some_and(|next| next.contains(&key)) {
                        edit(key, false);
                    }
                }
            }
            if let Some(pair) = new {
                for key in distinct(pair) {
                    if !old.is_some_and(|prior| prior.contains(&key)) {
                        edit(key, true);
                    }
                }
                self.previous.insert(id, pair);
            } else {
                self.previous.remove(&id);
            }
        }
        pending.sort_unstable_by_key(|edit| (edit.key, edit.id));
        for edits in pending.chunk_by(|a, b| a.key == b.key) {
            let key = edits[0].key;
            let row = self.buckets.get_mut(&key).expect("registered pose bucket");
            merge(row, edits);
            if row.is_empty() {
                self.buckets.remove(&key);
            }
        }
    }

    fn candidates(&self, area: BucketRange, after: u64, limit: usize) -> Option<Vec<u64>> {
        let mut ids = Vec::new();
        let mut ordered = true;
        for key in area.keys() {
            if let Some(row) = self.buckets.get(&key) {
                let tail = &row[row.partition_point(|&id| id < after)..];
                // A concentrated group costs more to copy, sort and look up
                // than to read directly. Count both bucket memberships here:
                // an overestimate only takes the ordinary traversal.
                if tail.len() > limit - ids.len() {
                    return None;
                }
                if let (Some(last), Some(first)) = (ids.last(), tail.first()) {
                    ordered &= last < first;
                }
                ids.extend_from_slice(tail);
            }
        }
        // A single bucket is already strictly ascending. Overlapping runs may
        // include both memberships of a crossing object.
        if !ordered {
            ids.sort_unstable();
            ids.dedup();
        }
        Some(ids)
    }
}

impl EntityStore {
    /// Ids in the union of logical-cell and actual-XY buckets, in stable order
    /// from `after` (inclusive). Synchronize only while exclusively borrowed.
    /// Each subsequent query observes every completed write, including those
    /// in the current callback. An earlier result remains a snapshot of ids.
    pub(crate) fn stored_pose_candidates(&mut self, area: BucketRange, after: u64) -> Vec<u64> {
        self.read_pose_candidates(area, after, usize::MAX, &SpatialQuery::default())
            .expect("unlimited pose query")
    }

    /// Internal gameplay fields alone may abandon a dense query. The export
    /// reader above retains its original paging and logical work charge.
    pub(crate) fn local_pose_candidates(
        &mut self,
        area: BucketRange,
        query: &SpatialQuery,
    ) -> Option<Vec<u64>> {
        self.read_pose_candidates(area, 0, self.len() / 3, query)
    }

    fn read_pose_candidates(
        &mut self,
        area: BucketRange,
        after: u64,
        limit: usize,
        query: &SpatialQuery,
    ) -> Option<Vec<u64>> {
        if self.is_empty() {
            return Some(Vec::new());
        }
        let touched = self.take_touched(TouchReader::Spatial);
        let index = match (self.spatial.take(), touched) {
            (Some(mut index), Touched::Ids(ids)) => {
                index.update(self, ids, query);
                index
            }
            // First use, clone, restore, bulk mutable walk or log overflow.
            _ => {
                query.updated(self.len());
                Box::new(StoredPoseIndex::build(self))
            }
        };
        let ids = self.spatial.insert(index).candidates(area, after, limit)?;
        debug_assert!(
            !live_read_check_enabled()
                || ids
                    .iter()
                    .copied()
                    .eq(self.iter_sorted_from(after).filter_map(|(id, entity)| {
                        keys(entity)
                            .into_iter()
                            .any(|key| area.contains(key))
                            .then_some(id)
                    })),
            "stored-pose buckets disagree with the live entities in {area:?} from {after}"
        );
        Some(ids)
    }

    /// Rebuild membership from every record instead of the live tracker.
    /// Repeated buckets and entry order are part of the observable result.
    #[cfg(test)]
    pub(crate) fn reference_airborne(
        &self,
        center: &crate::sim::cell_rect::CellRef<'_>,
        radius: i32,
        extent: (u16, u16),
    ) -> Vec<u64> {
        let point = center.center_coordinate().expect("resolved air center");
        let all = self.walk_airborne();
        let mut ids = Vec::new();
        for bucket in crate::sim::occupancy::air_spatial_query_bucket_order(
            crate::util::lepton::lepton_to_cell_packed(point.x) as u16,
            crate::util::lepton::lepton_to_cell_packed(point.y) as u16,
            radius,
            extent.0,
            extent.1,
        ) {
            ids.extend(
                all.iter()
                    .filter_map(|&(at, _, id)| (at == bucket).then_some(id)),
            );
        }
        ids
    }
}

#[cfg(all(test, tests_sim_c_g))]
#[path = "spatial_tests.rs"]
mod tests;
