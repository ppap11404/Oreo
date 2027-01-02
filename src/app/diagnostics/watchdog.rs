//! Native event-loop liveness. Sample work generations from an independent
//! thread, so a stuck driver, simulation or audio call need not return before
//! there is evidence. Only an outstanding operation can time out. Waiting for
//! input, an empty job queue, a paused match and a silent device are all idle.

use crate::util::heartbeat::{COUNT, Heartbeats, PROCESS, Phase, Sample};
use crate::util::time::{Duration, Instant};
use std::sync::mpsc;
use std::thread;

const POLL: Duration = Duration::from_millis(500);
const NORMAL: Duration = Duration::from_secs(5);
const LOADING: Duration = Duration::from_secs(30);
// An OS suspension or a paused debugger can advance the monotonic clock for
// every thread together. Require fresh observations after such a gap.
const RESET_GAP: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stall {
    phase: Phase,
    since: Duration,
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Change {
    cleared: Option<Stall>,
    started: Option<Stall>,
}

#[derive(Default)]
struct Detector {
    last: Option<Duration>,
    current: Sample,
    since: [Duration; COUNT],
    reported: Option<Stall>,
}

impl Detector {
    /// Ages are lower bounds, starting at the first *observation* of a
    /// generation. The producer's hot path never needs to read a clock.
    fn observe(&mut self, now: Duration, next: Sample) -> Change {
        let reset = self
            .last
            .replace(now)
            .is_none_or(|last| now < last || now - last > RESET_GAP);
        let modal = Phase::UserModal as usize;
        let pause = next[modal].active() || next[modal] != self.current[modal];
        for (i, stamp) in next.iter().enumerate() {
            if reset || pause || self.current[i] != *stamp {
                self.since[i] = now;
            }
        }
        // Do not charge a parent for time spent inside its child. In
        // particular, a long load may return to an ordinary event callback.
        for phase in [
            Phase::Loading,
            Phase::Audio,
            Phase::GpuAcquire,
            Phase::GpuWait,
            Phase::SimulationWait,
            Phase::Simulation,
        ] {
            let i = phase as usize;
            if next[i].active() || next[i] != self.current[i] {
                self.since[Phase::Main as usize] = now;
                // A synchronous submit/present holds a GpuWait scope too.
                // Async hand-off alone cannot reset an unrelated parent.
                if matches!(
                    phase,
                    Phase::GpuWait | Phase::GpuAcquire | Phase::Audio | Phase::SimulationWait
                ) {
                    self.since[Phase::Loading as usize] = now;
                }
            }
        }
        // A worker may have just finished a long job. Only the time
        // *after* its last sign of life belongs to a still-blocked waiter.
        for (worker, waiter) in [
            (Phase::Simulation, Phase::SimulationWait),
            (Phase::GpuQueue, Phase::GpuWait),
            (Phase::GpuSubmit, Phase::GpuWait),
            (Phase::GpuPresent, Phase::GpuWait),
        ] {
            let i = worker as usize;
            if next[i].active() || next[i] != self.current[i] {
                self.since[waiter as usize] = now;
            }
        }
        self.current = next;
        let active = self.classify(now);
        if active == self.reported {
            return Change::default();
        }
        let cleared = self.reported;
        self.reported = active;
        Change {
            cleared,
            started: active,
        }
    }

    fn classify(&self, now: Duration) -> Option<Stall> {
        use Phase::*;
        let busy = |phase: Phase| self.current[phase as usize].active();
        if busy(UserModal) {
            return None;
        }
        let limit = if busy(Loading) { LOADING } else { NORMAL };
        let expired = |phase: Phase| {
            let since = self.since[phase as usize];
            (busy(phase) && now.saturating_sub(since) >= limit).then_some(Stall { phase, since })
        };
        // A dependent wait must never take credit for the worker that
        // blocked it. Inspect running workers even when the UI still pumps.
        let driver_busy = busy(GpuSubmit) || busy(GpuPresent);
        let sim_busy = busy(Simulation);
        let mut cause = [GpuSubmit, GpuPresent, GpuAcquire, Audio, Simulation]
            .into_iter()
            .find_map(expired);
        if cause.is_none() && !driver_busy {
            cause = expired(GpuQueue).or_else(|| expired(GpuWait));
        }
        if cause.is_none() && !sim_busy {
            cause = expired(SimulationWait);
        }
        cause.or_else(|| expired(Loading)).or_else(|| expired(Main))
    }
}

/// Owned by the native event loop. Disconnecting the channel wakes the
/// observer immediately, including during unwinding or early startup failure.
pub(crate) struct Watchdog {
    stop: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Watchdog {
    pub(crate) fn start() -> Option<Self> {
        // File logging has its own writer thread. A fallback terminal can
        // block on the very process being diagnosed, so do not watch it.
        if crate::util::logging::log_file().is_none()
            || std::env::var_os("OREO_WATCHDOG").as_deref() == Some(std::ffi::OsStr::new("0"))
        {
            return None;
        }
        match Self::start_on(&PROCESS) {
            Ok(watchdog) => watchdog,
            Err(error) => {
                log::warn!("Could not start the frame watchdog: {error}");
                None
            }
        }
    }

    fn start_on(board: &'static Heartbeats) -> std::io::Result<Option<Self>> {
        let Some(observer) = board.subscribe() else {
            return Ok(None);
        };
        let (stop, wake) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("frame-watchdog".into())
            .spawn(move || {
                let epoch = Instant::now();
                let mut detector = Detector::default();
                while let Err(mpsc::RecvTimeoutError::Timeout) = wake.recv_timeout(POLL) {
                    let now = epoch.elapsed();
                    let change = detector.observe(now, observer.sample());
                    if let Some(stall) = change.cleared {
                        log::info!(
                            "watchdog cleared phase={:?} observed_ms={}",
                            stall.phase,
                            now.saturating_sub(stall.since).as_millis()
                        );
                    }
                    if let Some(stall) = change.started {
                        log::warn!(
                            "watchdog stall phase={:?} observed_ms={}",
                            stall.phase,
                            now.saturating_sub(stall.since).as_millis()
                        );
                    }
                }
            })?;
        Ok(Some(Self {
            stop: Some(stop),
            worker: Some(worker),
        }))
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(all(test, tests_app))]
mod tests {
    use super::*;
    use Phase::*;

    #[test]
    fn each_scope_has_a_boundary_one_warning_and_a_recovery() {
        for phase in [
            Main,
            Simulation,
            SimulationWait,
            GpuQueue,
            GpuSubmit,
            GpuPresent,
            GpuAcquire,
            GpuWait,
            Audio,
        ] {
            let board = Heartbeats::new();
            let observer = board.subscribe().unwrap();
            let mut detector = Detector::default();
            let task = board.enter(phase);
            let mut at = |t| detector.observe(t, observer.sample());
            assert_eq!(at(Duration::ZERO), Change::default());
            assert_eq!(at(NORMAL - POLL), Change::default());
            let alarm = Stall {
                phase,
                since: Duration::ZERO,
            };
            assert_eq!(at(NORMAL).started, Some(alarm));
            assert_eq!(at(NORMAL + POLL), Change::default());
            drop(task);
            assert_eq!(at(NORMAL + POLL * 2).cleared, Some(alarm));
            let _next = board.enter(phase);
            assert_eq!(at(NORMAL + POLL * 3), Change::default());
            assert_eq!(at(NORMAL * 2 + POLL * 3).started.unwrap().phase, phase);
        }
    }

    #[test]
    fn productive_worker_suppresses_wait_and_unrelated_events_cannot_mask_a_stall() {
        let board = Heartbeats::new();
        let observer = board.subscribe().unwrap();
        let mut detector = Detector::default();
        let _main = board.enter(Main);
        let _wait = board.enter(SimulationWait);
        let task = board.enter(Simulation);
        for i in 0..5 {
            board.progress(Simulation);
            assert_eq!(
                detector.observe(NORMAL * i, observer.sample()),
                Change::default()
            );
        }
        board.progress(Main);
        let stalled = detector.observe(NORMAL * 5, observer.sample());
        assert_eq!(stalled.started.unwrap().phase, Simulation);
        drop(task);
        // The worker returned. Give the wait its own deadline before
        // reporting a missing result or wake.
        let returned = detector.observe(NORMAL * 6, observer.sample());
        assert_eq!(returned.cleared.unwrap().phase, Simulation);
        assert!(returned.started.is_none());
        assert_eq!(
            detector
                .observe(NORMAL * 7, observer.sample())
                .started
                .unwrap()
                .phase,
            SimulationWait
        );
    }

    #[test]
    fn specific_stage_wins_over_its_parent_and_a_blocked_wait() {
        for (parent, phase) in [
            (GpuWait, GpuPresent),
            (GpuQueue, GpuSubmit),
            (Simulation, Audio),
            (Main, GpuAcquire),
        ] {
            let board = Heartbeats::new();
            let observer = board.subscribe().unwrap();
            let mut detector = Detector::default();
            let _outer = board.enter(parent);
            let _inner = board.enter(phase);
            detector.observe(Duration::ZERO, observer.sample());
            assert_eq!(
                detector
                    .observe(NORMAL, observer.sample())
                    .started
                    .unwrap()
                    .phase,
                phase
            );
        }
    }

    #[test]
    fn synchronous_driver_calls_reset_parent_on_entry_and_return_only() {
        for driver in [GpuSubmit, GpuPresent] {
            for (parent, seconds) in [(Main, 5), (Loading, 30)] {
                let board = Heartbeats::new();
                let observer = board.subscribe().unwrap();
                let mut detector = Detector::default();
                let _parent = board.enter(parent);
                let mut at = |t| detector.observe(Duration::from_secs(t), observer.sample());
                assert_eq!(at(0), Change::default());
                let wait = board.enter(GpuWait);
                let child = board.enter(driver);
                for t in 3..3 + seconds {
                    assert_eq!(at(t), Change::default());
                }
                assert_eq!(at(3 + seconds).started.unwrap().phase, driver);
                drop(child);
                drop(wait);
                let returned = at(4 + seconds);
                assert_eq!(returned.cleared.unwrap().phase, driver);
                assert!(returned.started.is_none());
                for t in 5 + seconds..4 + 2 * seconds {
                    assert_eq!(at(t), Change::default());
                }
                assert_eq!(at(4 + 2 * seconds).started.unwrap().phase, parent);
            }
        }
    }

    #[test]
    fn asynchronous_present_does_not_reset_the_event_loop() {
        let board = Heartbeats::new();
        let observer = board.subscribe().unwrap();
        let mut detector = Detector::default();
        let _parent = board.enter(Main);
        detector.observe(Duration::ZERO, observer.sample());
        let _worker = board.enter(GpuPresent);
        detector.observe(Duration::from_secs(3), observer.sample());
        assert_eq!(
            detector
                .observe(NORMAL, observer.sample())
                .started
                .unwrap()
                .phase,
            Main
        );
    }

    #[test]
    fn idle_modal_resume_and_system_sleep_do_not_inherit_age() {
        let board = Heartbeats::new();
        let observer = board.subscribe().unwrap();
        let mut detector = Detector::default();
        let mut at = |t| detector.observe(t, observer.sample());
        assert_eq!(at(Duration::ZERO), Change::default());
        assert_eq!(at(NORMAL), Change::default());
        let _main = board.enter(Main);
        let modal = board.enter(UserModal);
        assert_eq!(at(NORMAL * 2), Change::default());
        drop(board.enter(UserModal));
        assert_eq!(at(NORMAL * 3), Change::default());
        assert_eq!(at(NORMAL * 4), Change::default());
        drop(modal);
        assert_eq!(at(NORMAL * 5), Change::default());
        assert_eq!(at(NORMAL * 6 - POLL), Change::default());
        assert_eq!(at(NORMAL * 6 + RESET_GAP), Change::default());
        assert_eq!(at(NORMAL * 7 + RESET_GAP).started.unwrap().phase, Main);
    }

    #[test]
    fn loading_has_its_own_threshold_and_does_not_age_the_outer_callback() {
        let board = Heartbeats::new();
        let observer = board.subscribe().unwrap();
        let mut detector = Detector::default();
        let _outer = board.enter(Main);
        let loading = board.enter(Loading);
        let mut at = |n| detector.observe(Duration::from_secs(n), observer.sample());
        for t in 0..LOADING.as_secs() {
            assert_eq!(at(t), Change::default());
        }
        assert_eq!(at(LOADING.as_secs()).started.unwrap().phase, Loading);
        drop(loading);
        let returned = at(LOADING.as_secs() + 1);
        assert_eq!(returned.cleared.unwrap().phase, Loading);
        assert!(returned.started.is_none());
    }

    #[test]
    fn recording_master_frame_progress_does_not_change_simulation_digests() {
        use crate::sim::{runtime::SimRuntime, world::Simulation as World};
        let run = || {
            let mut runtime = SimRuntime::from_simulation(World::with_seed(12345));
            (0..8)
                .map(|_| {
                    let _work = Simulation.enter();
                    let checksum = runtime.advance_frame_for_tooling(&[], 67).unwrap();
                    (runtime.simulation.state_hash(), checksum)
                })
                .collect::<Vec<_>>()
        };
        let baseline = run();
        let observer = PROCESS.subscribe().unwrap();
        let initial = observer.sample();
        assert_eq!(run(), baseline);
        assert_ne!(
            initial[Simulation as usize],
            observer.sample()[Simulation as usize]
        );
    }

    #[test]
    fn dropping_the_loop_joins_the_only_watcher_and_releases_its_subscription() {
        static BOARD: Heartbeats = Heartbeats::new();
        for _ in 0..2 {
            let watch = Watchdog::start_on(&BOARD).unwrap().unwrap();
            assert!(Watchdog::start_on(&BOARD).unwrap().is_none());
            drop(watch);
            assert!(BOARD.subscribe().is_some());
        }
    }
}
