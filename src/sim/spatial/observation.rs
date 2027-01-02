//! Test-only, scoped measurement. A probe belongs to one thread. Tests that
//! compare work use synchronous calls, never infer worker totals from TLS.

use super::SpatialUse;
use crate::sim::movement::locomotor::MovementLayer;
use crate::sim::occupancy::{CellObjectMember, OccupancyGrid};
use crate::sim::terrain_object::TerrainObjectStore;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

#[derive(Debug)]
pub(crate) struct Sample {
    pub usage: SpatialUse,
    pub candidates: usize,
    pub updates: usize,
    pub fallback: bool,
    pub ns: u128,
}

thread_local! {
    static LOG: RefCell<Option<(bool, Vec<Sample>)>> = const { RefCell::new(None) };
}

/// Start a scoped full-walk comparison or measure a normal indexed query.
/// Restore the previous scope on unwinding too.
pub(crate) fn measure<T>(reference: bool, run: impl FnOnce() -> T) -> (T, Vec<Sample>) {
    struct Restore(Option<(bool, Vec<Sample>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            LOG.set(self.0.take());
        }
    }
    let _guard = Restore(LOG.replace(Some((reference, Vec::new()))));
    let result = run();
    (result, LOG.take().expect("active query observation").1)
}

/// A read-only target scan can be shared by scoring workers, hence relaxed
/// counters instead of interior mutable state on the simulation or its stores.
pub(super) struct Recording {
    pub reference: bool,
    usage: SpatialUse,
    start: Instant,
    candidates: AtomicUsize,
    updates: AtomicUsize,
    fallback: AtomicBool,
}

impl Recording {
    pub(super) fn begin(usage: SpatialUse) -> Option<Self> {
        LOG.with_borrow(|log| {
            let (reference, _) = log.as_ref()?;
            Some(Self {
                usage,
                reference: *reference,
                start: Instant::now(),
                candidates: AtomicUsize::new(0),
                updates: AtomicUsize::new(0),
                fallback: AtomicBool::new(false),
            })
        })
    }

    pub(super) fn candidate(&self) {
        self.candidates.fetch_add(1, Relaxed);
    }

    pub(super) fn updated(&self, count: usize) {
        self.updates.fetch_add(count, Relaxed);
    }

    pub(super) fn fallback(&self) {
        self.fallback.store(true, Relaxed);
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let ns = self.start.elapsed().as_nanos();
        LOG.with_borrow_mut(|log| {
            if let Some((_, samples)) = log {
                samples.push(Sample {
                    usage: self.usage,
                    candidates: self.candidates.load(Relaxed),
                    updates: self.updates.load(Relaxed),
                    fallback: self.fallback.load(Relaxed),
                    ns,
                });
            }
        });
    }
}

pub(super) fn walk<T, I: Iterator<Item = T>>(
    indexed: Option<I>,
    full: Option<Vec<T>>,
) -> impl Iterator<Item = T> {
    indexed
        .into_iter()
        .flatten()
        .chain(full.into_iter().flatten())
}

/// Independent pre-unification list assembly. A store-wide entity loop is
/// not a reference for this contract: it loses foundation duplicates, list
/// order and the distinction between retained and current positions.
pub(super) fn reference_cell(
    grid: &OccupancyGrid,
    cell: (u16, u16),
    layer: MovementLayer,
    terrain: Option<&TerrainObjectStore>,
) -> Vec<CellObjectMember> {
    let mut members = Vec::new();
    let mut objects = terrain.filter(|_| layer == MovementLayer::Ground);
    if let Some(residents) = grid.get(cell.0, cell.1) {
        for entry in residents.iter_layer(layer) {
            if entry.is_building
                && let Some(store) = objects.take()
            {
                members.extend(store.members_at(cell).map(CellObjectMember::Terrain));
            }
            members.push(CellObjectMember::Entity(entry.entity_id));
        }
    }
    if let Some(store) = objects {
        members.extend(store.members_at(cell).map(CellObjectMember::Terrain));
    }
    members
}

/// Print per-family costs for an explicitly scoped workload. A tick is one
/// iteration of the fixture, not a claim about a full game's frame timing.
pub(crate) fn report(label: &str, samples: &[Sample], ticks: usize) {
    assert!(ticks > 0 && !samples.is_empty());
    for usage in [
        SpatialUse::Threat,
        SpatialUse::AreaDamage,
        SpatialUse::Field,
        SpatialUse::Projectile,
        SpatialUse::Launch,
    ] {
        let family = samples.iter().filter(|s| s.usage == usage);
        let mut candidates: Vec<_> = family.clone().map(|s| s.candidates).collect();
        if candidates.is_empty() {
            continue;
        }
        let mut elapsed: Vec<_> = family.clone().map(|s| s.ns).collect();
        let updates: usize = family.clone().map(|s| s.updates).sum();
        let fallbacks = family.filter(|s| s.fallback).count();
        candidates.sort_unstable();
        elapsed.sort_unstable();
        let count = candidates.len();
        let p99 = (count * 99).div_ceil(100) - 1;
        eprintln!(
            "spatial {label} {usage:?} ticks={ticks} queries={count} queries_per_tick={:.2} candidates_p99={} index_updates={updates} fallback_scans={fallbacks} query_p99_us={:.3}",
            count as f64 / ticks as f64,
            candidates[p99],
            elapsed[p99] as f64 / 1_000.0
        );
    }
}
