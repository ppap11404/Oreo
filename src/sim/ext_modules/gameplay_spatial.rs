//! Per-export query plan for local gameplay reads. EntityStore owns the
//! physical buckets across calls. Reader still validates life, position,
//! relation and visibility. Cache warmth cannot affect script work or paging.
use super::{Area, EntityStore, Query, Ref, SCOPE_OBJECTS, decode_ref};
use crate::sim::spatial::{BucketRange, cell_bucket, world_bucket};

const MIN_OBJECTS: usize = 128;
const MAX_BUCKETS: usize = 256;
const MAX_REBUILDS: u8 = 4;

#[derive(Default)]
pub(super) struct Spatial {
    enabled: bool,
    builds: u8,
    /// Whether this export has paid for its current logical grid.
    valid: bool,
}

fn bounds(area: Area) -> Option<BucketRange> {
    let cell = match area {
        Area::Map => return None,
        Area::Circle { cell, .. } | Area::Rect { cell, .. } => cell,
    };
    let Some(Ref::Cell { x, y }) = decode_ref(cell).ok()? else {
        return None;
    };
    let (x, y) = (i64::from(x), i64::from(y));
    let (lo, hi) = match area {
        Area::Rect { width, height, .. } if width > 0 && height > 0 => (
            cell_bucket(x, y),
            cell_bucket(x + i64::from(width) - 1, y + i64::from(height) - 1),
        ),
        Area::Circle { radius, .. } if radius >= 0 => {
            let r = i64::from(radius);
            let (x, y) = (x * 256 + 128, y * 256 + 128);
            (world_bucket(x - r, y - r), world_bucket(x + r, y + r))
        }
        _ => return None,
    };
    BucketRange::bounded(lo, hi, MAX_BUCKETS)
}

impl Spatial {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Default::default()
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.valid = false;
    }

    pub(super) fn select(&mut self, store: &mut EntityStore, q: &Query) -> Option<(Vec<u64>, u64)> {
        // Owner-specific queries already have a native owner index.
        if !self.enabled || q.scope != SCOPE_OBJECTS || q.owner != 0 || store.len() < MIN_OBJECTS {
            return None;
        }
        let area = bounds(q.area)?;
        let mut inspected = 0;
        if !self.valid {
            // Preserve the per-export full-build charge and fallback even
            // when another export already prepared the physical buckets.
            if self.builds >= MAX_REBUILDS {
                return None;
            }
            self.builds += 1;
            inspected = store.len() as u64;
            self.valid = true;
        }
        let ids = store.stored_pose_candidates(area, q.after.max(0) as u64);
        Some((ids, inspected))
    }
}

#[cfg(all(test, tests_sim_c_g))]
#[path = "gameplay_spatial_tests.rs"]
mod tests;
