//! Per-export broad phase for local gameplay queries. Only stable references
//! are cached. Reader still validates life, position, relation and visibility.
//! No snapshot outlives a host borrow or is saved into simulation state.
use super::{Area, EntityStore, Query, Ref, SCOPE_OBJECTS, decode_ref};
use std::collections::BTreeMap;

const SIDE: i64 = 8;
const MIN_OBJECTS: usize = 128;
const MAX_BUCKETS: i64 = 256;
const MAX_REBUILDS: u8 = 4;
type Key = (i64, i64);
type Grid = BTreeMap<Key, Vec<u64>>;

#[derive(Default)]
pub(super) struct Spatial {
    enabled: bool,
    builds: u8,
    grid: Option<Grid>,
}

fn bucket(x: i64, y: i64) -> Key {
    (x.div_euclid(SIDE), y.div_euclid(SIDE))
}

fn bounds(area: Area) -> Option<(Key, Key)> {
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
            bucket(x, y),
            bucket(x + i64::from(width) - 1, y + i64::from(height) - 1),
        ),
        Area::Circle { radius, .. } if radius >= 0 => {
            let r = i64::from(radius);
            let (x, y) = (x * 256 + 128, y * 256 + 128);
            let at = |x: i64, y: i64| bucket(x.div_euclid(256), y.div_euclid(256));
            (at(x - r, y - r), at(x + r, y + r))
        }
        _ => return None,
    };
    ((hi.0 - lo.0 + 1) * (hi.1 - lo.1 + 1) <= MAX_BUCKETS).then_some((lo, hi))
}

fn candidates(grid: &Grid, (lo, hi): (Key, Key), after: u64) -> Vec<u64> {
    let mut ids = Vec::new();
    for x in lo.0..=hi.0 {
        for y in lo.1..=hi.1 {
            if let Some(bucket) = grid.get(&(x, y)) {
                ids.extend_from_slice(&bucket[bucket.partition_point(|&id| id < after)..]);
            }
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

impl Spatial {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Default::default()
        }
    }
    pub(super) fn invalidate(&mut self) {
        self.grid = None;
    }

    pub(super) fn select(&mut self, store: &EntityStore, q: &Query) -> Option<(Vec<u64>, u64)> {
        // Owner-specific queries already have a native owner index.
        if !self.enabled || q.scope != SCOPE_OBJECTS || q.owner != 0 || store.len() < MIN_OBJECTS {
            return None;
        }
        let area = bounds(q.area)?;
        let mut inspected = 0;
        if self.grid.is_none() {
            // Mutating scripts cannot request unlimited full rebuilds in a
            // single call. Fall back to the ordinary metered scan.
            if self.builds >= MAX_REBUILDS {
                return None;
            }
            self.builds += 1;
            let mut grid = Grid::new();
            for (id, entity) in store.iter_sorted() {
                let p = &entity.position;
                let cell = bucket(i64::from(p.rx()), i64::from(p.ry()));
                grid.entry(cell).or_default().push(id);
                // Circles test exact ground poses. On a boundary the logical
                // cell and subcell world position may be in different buckets.
                let [x, y] = crate::sim::movement::ground_pose::position_world_xy(p);
                let pose = bucket(i64::from(x).div_euclid(256), i64::from(y).div_euclid(256));
                if pose != cell {
                    grid.entry(pose).or_default().push(id);
                }
            }
            inspected = store.len() as u64;
            self.grid = Some(grid);
        }
        let ids = candidates(self.grid.as_ref()?, area, q.after.max(0) as u64);
        Some((ids, inspected))
    }
}
