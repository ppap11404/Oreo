//! Shared, conservative XY broad phase. A bucket is never evidence of
//! occupancy, visibility, elevation, allegiance or even a live object.
//! Callers re-read those facts from their owners and apply their exact test.
//! A rejected (empty/huge/unbounded) box means use the ordinary scan.

use crate::sim::game_entity::GameEntity;
use crate::sim::movement::ground_pose::position_world_xy;
pub(crate) use vera20k_wasm_ext::geometry::{Point, Shape};

mod query;
pub(crate) use query::{SpatialQuery, SpatialUse};

const SIDE: i64 = 8;
const WORLD_PER_CELL: i64 = 256;

/// The same geometry can describe different things. Script rectangles and
/// ability shapes test cell coordinates; a range in world units observes
/// fractional movement as soon as it has been committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Region {
    Cells(Shape),
    World(Shape),
}

impl Region {
    pub(crate) fn buckets(self, max: usize) -> Option<BucketRange> {
        let (shape, to_bucket): (Shape, fn(i64, i64) -> Bucket) = match self {
            Self::Cells(shape) => (shape, cell_bucket),
            Self::World(shape) => (shape, world_bucket),
        };
        let ([x, y], [u, v]) = shape.bounds()?;
        BucketRange::bounded(to_bucket(x, y), to_bucket(u, v), max)
    }

    pub(crate) fn point_hit(self, entity: &GameEntity) -> Option<u128> {
        match self {
            Self::Cells(shape) => shape.hit([
                i32::from(entity.position.rx()),
                i32::from(entity.position.ry()),
            ]),
            Self::World(shape) => shape.hit(position_world_xy(&entity.position)),
        }
    }
}

/// Orders by business priority (smaller first), the owner's distance
/// measure, then stable entity ID. No hash or worker iteration order leaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RankedHit {
    pub priority: i32,
    pub distance: u128,
    pub id: u64,
}

/// One comparison policy for nearest or ordered queries. Callers that
/// already hold a visibility-filtered view must pass only those candidates,
/// never re-open the world to find a closer unseen object. A nearest
/// selection is a single pass; sorting is only needed for multiple hits.
pub(crate) fn ranked<T>(
    shape: Shape,
    candidates: impl IntoIterator<Item = (u64, Point, T)>,
    mut priority: impl FnMut(&T) -> Option<i32>,
) -> impl Iterator<Item = (RankedHit, T)> {
    candidates
        .into_iter()
        .filter_map(move |(id, point, value)| {
            let distance = shape.hit(point)?;
            let priority = priority(&value)?;
            Some((
                RankedHit {
                    priority,
                    distance,
                    id,
                },
                value,
            ))
        })
}

pub(crate) type Bucket = (i64, i64);

pub(crate) fn cell_bucket(x: i64, y: i64) -> Bucket {
    (x.div_euclid(SIDE), y.div_euclid(SIDE))
}

pub(crate) fn world_bucket(x: i64, y: i64) -> Bucket {
    cell_bucket(x.div_euclid(WORLD_PER_CELL), y.div_euclid(WORLD_PER_CELL))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BucketRange {
    lo: Bucket,
    hi: Bucket,
}

impl BucketRange {
    /// Inclusive at both ends. Reject overflow before starting any loop,
    /// including a very thin rectangle supplied by an untrusted query.
    pub(crate) fn bounded(lo: Bucket, hi: Bucket, max: usize) -> Option<Self> {
        let span = |a: i64, b: i64| {
            b.checked_sub(a)
                .and_then(|d| usize::try_from(d).ok())?
                .checked_add(1)
        };
        let count = span(lo.0, hi.0)?.checked_mul(span(lo.1, hi.1)?)?;
        (count <= max).then_some(Self { lo, hi })
    }

    /// Both endpoints are full world coordinates. A point query is the
    /// degenerate segment. Do not infer the start from the packed cell at
    /// the previous flight tail, which can already contain the endpoint.
    pub(crate) fn swept(start: [i32; 2], end: [i32; 2], radius: i32, max: usize) -> Option<Self> {
        if radius < 0 {
            return None;
        }
        let r = i64::from(radius);
        let a = start.map(i64::from);
        let b = end.map(i64::from);
        Self::bounded(
            world_bucket(a[0].min(b[0]) - r, a[1].min(b[1]) - r),
            world_bucket(a[0].max(b[0]) + r, a[1].max(b[1]) + r),
            max,
        )
    }

    pub(crate) fn contains(self, key: Bucket) -> bool {
        (self.lo.0..=self.hi.0).contains(&key.0) && (self.lo.1..=self.hi.1).contains(&key.1)
    }

    pub(crate) fn keys(self) -> impl Iterator<Item = Bucket> {
        (self.lo.0..=self.hi.0).flat_map(move |x| (self.lo.1..=self.hi.1).map(move |y| (x, y)))
    }
}

#[cfg(test)] // shared by test groups
pub(crate) mod observation;

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;

    #[test]
    fn bucket_limits_do_not_clip_sweeps_or_wrap_negative_coordinates() {
        assert_eq!(world_bucket(-1, 2048), (-1, 1));
        assert_eq!(cell_bucket(-9, 7), (-2, 0));
        let a = [-4096, 0];
        let b = [2048, 0];
        let both = BucketRange::swept(a, b, 1, 10).unwrap();
        assert_eq!(BucketRange::swept(b, a, 1, 10), Some(both));
        assert!(BucketRange::swept(a, b, 1, 9).is_none());
        assert_eq!(both.keys().count(), 10);
        for x in -4097..=2049 {
            assert!(both.contains(world_bucket(x, -1)));
        }
        assert!(!both.contains(world_bucket(4096, 0)));
        assert!(BucketRange::swept(a, a, -1, 10).is_none());
        assert!(BucketRange::swept([i32::MIN; 2], [i32::MAX; 2], i32::MAX, 256).is_none());
        assert!(BucketRange::bounded((i64::MIN, 0), (i64::MAX, 0), usize::MAX).is_none());
        assert!(BucketRange::bounded((0, 1), (0, 0), usize::MAX).is_none());
        assert!(BucketRange::bounded((0, 0), (i64::MAX, i64::MAX), usize::MAX).is_none());
    }
}

#[cfg(all(test, tests_sim_p_s))]
#[path = "spatial/query_tests.rs"]
mod query_tests;
