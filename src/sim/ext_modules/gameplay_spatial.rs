//! Per-export query plan for local gameplay reads. EntityStore owns the
//! physical buckets across calls. Reader still validates life, position,
//! relation and visibility. Cache warmth cannot affect script work or paging.
use super::{Area, EntityStore, Query, Ref, SCOPE_OBJECTS, decode_ref};
use crate::sim::spatial::{BucketRange, Region, Shape};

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

pub(super) fn region(area: Area, cx: u16, cy: u16) -> Option<Region> {
    let [x, y] = [i32::from(cx), i32::from(cy)];
    match area {
        Area::Map => None,
        Area::Rect { width, height, .. } => Some(Region::Cells(Shape::Rect {
            corner: [x, y],
            size: [width, height],
        })),
        Area::Circle { radius, .. } => Some(Region::World(Shape::Circle {
            center: [x * 256 + 128, y * 256 + 128],
            radius,
        })),
    }
}

fn bounds(area: Area) -> Option<BucketRange> {
    let cell = match area {
        Area::Map => return None,
        Area::Circle { cell, .. } | Area::Rect { cell, .. } => cell,
    };
    let Some(Ref::Cell { x, y }) = decode_ref(cell).ok()? else {
        return None;
    };
    region(area, x, y)?.buckets(MAX_BUCKETS)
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
