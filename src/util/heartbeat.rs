//! Non-authoritative work-in-progress counters. Producers only publish
//! entering, leaving and making progress. The native client samples them on a
//! separate thread and owns every clock, threshold and logging decision.
//! No thread needs a lock or an allocation to publish a heartbeat.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// An idle event loop, an empty worker queue and a paused sound player have
/// no active scope and do not owe the observer a heartbeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Phase {
    Main,
    Loading,
    Simulation,
    SimulationWait,
    GpuQueue,
    GpuSubmit,
    GpuPresent,
    GpuAcquire,
    GpuWait,
    Audio,
    UserModal,
}

pub const COUNT: usize = Phase::UserModal as usize + 1;

impl Phase {
    #[inline]
    pub fn enter(self) -> Scope<'static> {
        PROCESS.enter(self)
    }

    /// A long-running job crossed an internal boundary.
    #[inline]
    pub fn progress(self) {
        PROCESS.progress(self);
    }
}

// One coherent word per phase. The low half counts active scopes (including
// a re-entrant service or a nested tick). The high half advances even if a
// scope finished and another began entirely between observations. Only
// equality matters, so generation wrap is harmless.
const STEP: u64 = 1 << 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp(u64);

impl Stamp {
    pub fn active(self) -> bool {
        self.0 as u32 != 0
    }
}

pub type Sample = [Stamp; COUNT];

pub static PROCESS: Heartbeats = Heartbeats::new();

pub struct Heartbeats {
    recording: AtomicBool,
    slots: [AtomicU64; COUNT],
}

impl Default for Heartbeats {
    fn default() -> Self {
        Self::new()
    }
}

impl Heartbeats {
    pub const fn new() -> Self {
        Self {
            recording: AtomicBool::new(false),
            slots: [const { AtomicU64::new(0) }; COUNT],
        }
    }

    /// The observer's lifetime switches off all writes when it ends, even
    /// if its thread failed to start. There is only one observer per board.
    pub fn subscribe(&self) -> Option<Subscription<'_>> {
        self.recording
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .ok()
            .map(|_| Subscription(self))
    }

    #[inline]
    pub fn enter(&self, phase: Phase) -> Scope<'_> {
        if !self.recording.load(Ordering::Relaxed) {
            return Scope(None);
        }
        let slot = &self.slots[phase as usize];
        slot.fetch_add(STEP + 1, Ordering::Relaxed);
        Scope(Some(slot))
    }

    #[inline]
    pub fn progress(&self, phase: Phase) {
        if self.recording.load(Ordering::Relaxed) {
            self.slots[phase as usize].fetch_add(STEP, Ordering::Relaxed);
        }
    }
}

#[must_use = "keep the subscription for the observer's lifetime"]
pub struct Subscription<'a>(&'a Heartbeats);

impl Subscription<'_> {
    pub fn sample(&self) -> Sample {
        std::array::from_fn(|i| Stamp(self.0.slots[i].load(Ordering::Relaxed)))
    }
}

impl Drop for Subscription<'_> {
    fn drop(&mut self) {
        self.0.recording.store(false, Ordering::Release);
    }
}

#[must_use = "keep the scope until the observed work is finished"]
pub struct Scope<'a>(Option<&'a AtomicU64>);

impl Drop for Scope<'_> {
    #[inline]
    fn drop(&mut self) {
        if let Some(slot) = self.0 {
            slot.fetch_add(STEP - 1, Ordering::Relaxed);
        }
    }
}

#[cfg(all(test, tests_util))]
mod tests {
    use super::*;

    #[test]
    fn nested_audio_and_repeated_jobs_have_distinct_generations() {
        let board = Heartbeats::new();
        let watch = board.subscribe().unwrap();
        assert!(board.subscribe().is_none());
        let sample = || watch.sample()[Phase::Audio as usize];
        let first = board.enter(Phase::Audio);
        let entered = sample();
        drop(board.enter(Phase::Audio));
        assert!(sample().active());
        assert_ne!(sample(), entered);
        let resumed = sample();
        board.progress(Phase::Audio);
        assert_ne!(sample(), resumed);
        drop(first);
        assert!(!sample().active());
        let _other = board.enter(Phase::Audio);
        assert_ne!(sample(), entered);
    }

    #[test]
    fn no_observer_means_no_writes_and_no_late_unbalanced_exit() {
        let board = Heartbeats::new();
        let ignored = board.enter(Phase::Main);
        board.progress(Phase::Main);
        let watch = board.subscribe().unwrap();
        drop(ignored);
        assert_eq!(watch.sample(), Sample::default());
        let held = board.enter(Phase::Main);
        drop(watch);
        drop(held);
        let watch = board.subscribe().unwrap();
        assert!(!watch.sample()[Phase::Main as usize].active());
    }

    #[test]
    fn unwinding_a_worker_closes_its_scope() {
        let board = Heartbeats::new();
        let watch = board.subscribe().unwrap();
        let failed = std::panic::catch_unwind(|| {
            let _stage = board.enter(Phase::GpuSubmit);
            panic!("driver failure");
        });
        assert!(failed.is_err());
        assert!(watch.sample().iter().all(|s| !s.active()));
    }
}
