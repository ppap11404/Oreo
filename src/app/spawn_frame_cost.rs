//! Spawn-only test switch `VERA20K_SPAWN_FRAME_COST=<frame>`
//! (tools/spawn/README.md): from that simulation frame on, a `-SPAWN` launch
//! records what its match costs the main thread, and its
//! `spawn_result.json` reports it as `frame_cost`. `tools.scale_bench` times
//! the client with it. Read only for `-SPAWN` launches; ordinary play never
//! consults it, and nothing here reaches the simulation.
//!
//! What it counts is the main thread's own CPU time (`thread_load`), so a
//! wait for the display, the frame hand-off or a tick on the simulation
//! thread costs nothing:
//!
//! - **a picture**: from the draw's start to its hand-off, the part of
//!   `render_frame` after the match service;
//! - **a simulation frame's service**: every `service_match_runtime` pass,
//!   which runs a finished tick's tail and prepares and lends the next (the
//!   frame the draw reads and the world copy, docs/en/sim-thread.md), less the
//!   ticks it ran inline. Passes that draw nothing count too.
//!
//! The two add up to what one picture of one simulation frame costs, whatever
//! the picture rate and the tick rate happened to be.

use crate::app::diagnostics::thread_load::calling_thread_cpu;
use crate::util::time::{Duration, Instant};
mod resources;
use crate::util::quantiles::{Samples, Stats, nanos};

/// Clock samples only exist for an explicit benchmark. A storage failure
/// invalidates the entire report, never the match or a partial sample window.
#[derive(Debug, Default)]
struct Durations {
    samples: Samples<1>,
    failed: bool,
}

impl Durations {
    fn push(&mut self, duration: Duration) {
        if !self.failed {
            if let Err(err) = self.samples.prepare() {
                self.failed = true;
                log::error!("Frame-cost sample storage failed: {err}");
                return;
            }
            self.samples.push([nanos(duration)]);
        }
    }

    fn stats(&self) -> Option<Stats<3>> {
        if self.failed {
            return None;
        }
        self.samples
            .stats(0, 0, [0.5, 0.95, 0.99])
            .map_err(|err| log::error!("Reading frame-cost samples failed: {err}"))
            .ok()
    }
}

/// A launch's record. Empty until the match reaches its first frame to count.
#[derive(Debug, Default)]
pub(crate) struct FrameCost {
    /// The first simulation frame to count from.
    from_frame: u32,
    resources: resources::Sampler,
    /// The simulation frame the last service pass saw, once counting.
    frames: Option<(u32, u32)>,
    /// Each drawn picture's main-thread time.
    pictures: Durations,
    /// Wall time from draw entry to handoff. Unlike Windows thread CPU
    /// accounting this has sub-frame resolution on fast clients.
    draw_wall: Durations,
    last_present: Option<Instant>,
    last_draw_size: Option<[u32; 2]>,
    size_changes: u64,
    present_intervals: Durations,
    intermediate_pictures: usize,
    infantry_pictures: usize,
    jumpjet_pictures: usize,
    fly_pictures: usize,
    shp_drive_pictures: usize,
    hover_pictures: usize,
    ship_pictures: usize,
    buffered_voxels: crate::render::unit_pose_cache::BufferedDraws,
    last_population_bucket: Option<u32>,
    fewest_mobile: Option<usize>,
    /// The service passes' main-thread time, inline ticks included.
    service: Duration,
    /// The inline ticks' main-thread time inside `service`.
    inline_ticks: Duration,
    /// Each simulation frame's own time, on whichever thread ran it.
    ticks: Durations,
    /// CPU spent spilling full tick blocks during a service pass.
    storage_cpu: Duration,
    /// How many of `ticks` ran on the simulation thread.
    lent: u32,
}

/// The calling thread's CPU time at the start of a counted span; `None`
/// while nothing counts, so an ordinary launch reads no clock.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Span {
    cpu: Option<Duration>,
    wall: Option<Instant>,
    storage_cpu: Duration,
}

impl Span {
    fn elapsed(self, storage_cpu: Duration) -> Option<Duration> {
        let start = self.cpu?;
        Some(self.accounted(calling_thread_cpu()?.saturating_sub(start), storage_cpu))
    }

    fn accounted(self, elapsed: Duration, storage_cpu: Duration) -> Duration {
        elapsed.saturating_sub(storage_cpu.saturating_sub(self.storage_cpu))
    }
}

impl FrameCost {
    /// The record a launch keeps, from `VERA20K_SPAWN_FRAME_COST`.
    pub(crate) fn requested() -> Option<Self> {
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        {
            Self::from_value(std::env::var("VERA20K_SPAWN_FRAME_COST").ok().as_deref())
        }
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        {
            None
        }
    }

    /// An unset or unparsable value keeps no record.
    #[cfg_attr(
        all(target_arch = "wasm32", target_os = "unknown"),
        expect(dead_code, reason = "the browser build reads no test switch")
    )]
    fn from_value(value: Option<&str>) -> Option<Self> {
        let from_frame = value?.trim().parse().ok()?;
        log::info!("Spawn test switch: counting frame cost from frame {from_frame}");
        Some(Self {
            from_frame,
            ..Self::default()
        })
    }

    /// The match is at simulation frame `frame`.
    pub(crate) fn observe_frame(&mut self, frame: u32) {
        if frame >= self.from_frame {
            let first = self.frames.map_or(frame, |(first, _)| first);
            self.frames = Some((first, frame));
        }
    }

    /// What a frame pass measured, once the record counts.
    pub(crate) fn count(&mut self, sample: Sample<'_>) {
        if !self.counting() {
            return;
        }
        match sample {
            Sample::Service(span) => {
                if let Some(spent) = span.elapsed(self.storage_cpu) {
                    self.service += spent;
                }
            }
            Sample::InlineTick(span) => {
                if let Some(spent) = span.elapsed(self.storage_cpu) {
                    self.inline_ticks += spent;
                }
            }
            Sample::Picture(span) => {
                // Close both spans before either series can spill to disk.
                let wall = span
                    .wall
                    .map(|start| Instant::now().saturating_duration_since(start));
                let cpu = span.elapsed(self.storage_cpu);
                if let Some(spent) = wall {
                    self.draw_wall.push(spent);
                }
                if let Some(spent) = cpu {
                    self.pictures.push(spent);
                }
            }
            Sample::Tick { took, lent } => {
                // Tick time is already final. The enclosing service sample
                // still runs, so exclude the spill from its CPU accounting.
                let spill = (!self.ticks.failed && self.ticks.samples.will_flush())
                    .then(calling_thread_cpu)
                    .flatten();
                self.ticks.push(took);
                if let Some(start) = spill
                    && let Some(end) = calling_thread_cpu()
                {
                    self.storage_cpu += end.saturating_sub(start);
                }
                self.lent += u32::from(lent);
            }
            Sample::Battlefield {
                size,
                at,
                motion,
                buffered,
                population,
            } => {
                self.observe_size(size);
                self.battlefield_presented(at, motion, buffered, population);
            }
        }
    }

    fn observe_size(&mut self, size: [u32; 2]) {
        if self
            .last_draw_size
            .replace(size)
            .is_some_and(|old| old != size)
        {
            self.size_changes += 1;
        }
    }

    /// Cost probe for an actual battlefield hand-off. Count the population
    /// at most once per hundred logic frames, beside the per-picture timer.
    fn battlefield_presented(
        &mut self,
        at: Instant,
        motion: &crate::app::presentation::unit_motion::UnitMotion,
        buffered: crate::render::unit_pose_cache::BufferedDraws,
        population: impl FnOnce() -> Option<usize>,
    ) {
        let Some((_, frame)) = self.frames else {
            return;
        };
        self.resources.observe(at);
        self.buffered_voxels.atlas += buffered.atlas;
        self.buffered_voxels.gpu += buffered.gpu;
        self.buffered_voxels.cpu += buffered.cpu;
        if let Some(last) = self.last_present.replace(at) {
            self.present_intervals
                .push(at.saturating_duration_since(last));
        }
        if motion.intermediate_units() > 0 {
            self.intermediate_pictures += 1;
            let kinds = motion.intermediate_kinds();
            self.jumpjet_pictures += usize::from(kinds.jumpjet);
            self.fly_pictures += usize::from(kinds.fly);
            self.infantry_pictures += usize::from(kinds.infantry);
            self.shp_drive_pictures += usize::from(kinds.shp_drive);
            self.hover_pictures += usize::from(kinds.hover);
            self.ship_pictures += usize::from(kinds.ship);
        }
        let bucket = frame / 100;
        if self.last_population_bucket != Some(bucket)
            && let Some(n) = population()
        {
            self.fewest_mobile = Some(self.fewest_mobile.map_or(n, |last| last.min(n)));
            self.last_population_bucket = Some(bucket);
        }
    }

    fn counting(&self) -> bool {
        self.frames.is_some()
    }

    /// What `spawn_result.json` carries; `None` before the first counted
    /// picture and simulation frame.
    pub(crate) fn report(&self) -> Option<FrameCostReport> {
        let (first_frame, last_frame) = self.frames?;
        let pictures = self.pictures.stats()?;
        let ticks = self.ticks.stats()?;
        if pictures.count == 0 || ticks.count == 0 {
            return None;
        }
        let wall = self.draw_wall.stats()?;
        let present_intervals = self.present_intervals.stats()?;
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        let draw_ms = pictures.mean_ms;
        // A simulation frame's service: the passes' time, less the ticks
        // they ran themselves, over the frames they served.
        let service_ms = ms(self.service.saturating_sub(self.inline_ticks)) / ticks.count as f64;
        Some(FrameCostReport {
            first_frame,
            last_frame,
            resources: self.resources.report(),
            draw_size: self.last_draw_size,
            size_changes: self.size_changes,
            present_mean_ms: (present_intervals.count > 0).then_some(present_intervals.mean_ms),
            present_p50_ms: (present_intervals.count > 0)
                .then_some(present_intervals.percentiles_ms[0]),
            present_p95_ms: (present_intervals.count > 0)
                .then_some(present_intervals.percentiles_ms[1]),
            frame_ms: draw_ms + service_ms,
            draw_ms,
            draw_p50_ms: pictures.percentiles_ms[0],
            draw_p95_ms: pictures.percentiles_ms[1],
            draw_p99_ms: pictures.percentiles_ms[2],
            draw_wall_p50_ms: (wall.count > 0).then_some(wall.percentiles_ms[0]),
            draw_wall_p95_ms: (wall.count > 0).then_some(wall.percentiles_ms[1]),
            draw_wall_p99_ms: (wall.count > 0).then_some(wall.percentiles_ms[2]),
            service_ms,
            pictures: usize::try_from(pictures.count).ok()?,
            present_p99_ms: (present_intervals.count > 0)
                .then_some(present_intervals.percentiles_ms[2]),
            intermediate_pictures: self.intermediate_pictures,
            infantry_pictures: self.infantry_pictures,
            jumpjet_pictures: self.jumpjet_pictures,
            fly_pictures: self.fly_pictures,
            shp_drive_pictures: self.shp_drive_pictures,
            hover_pictures: self.hover_pictures,
            ship_pictures: self.ship_pictures,
            buffered_voxels: self.buffered_voxels,
            fewest_mobile: self.fewest_mobile,
            tick_ms: ticks.mean_ms,
            tick_p95_ms: ticks.percentiles_ms[1],
            tick_p99_ms: ticks.percentiles_ms[2],
            ticks: usize::try_from(ticks.count).ok()?,
            lent_ticks: self.lent,
        })
    }
}

/// `spawn_result.json`'s `frame_cost` (tools/spawn/README.md): milliseconds
/// of the main thread's CPU time, but for the ticks' own wall time.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub(crate) struct FrameCostReport {
    /// The simulation frames the record spans.
    pub(crate) first_frame: u32,
    /// Actual swapchain pixels at the final battlefield handoff.
    pub(crate) draw_size: Option<[u32; 2]>,
    pub(crate) size_changes: u64,
    pub(crate) last_frame: u32,
    /// One picture and one simulation frame's service: `draw_ms + service_ms`.
    pub(crate) frame_ms: f64,
    /// The mean picture, its median and its 99th percentile.
    pub(crate) draw_ms: f64,
    pub(crate) draw_p50_ms: f64,
    pub(crate) draw_p95_ms: f64,
    pub(crate) draw_p99_ms: f64,
    pub(crate) draw_wall_p50_ms: Option<f64>,
    pub(crate) draw_wall_p95_ms: Option<f64>,
    pub(crate) draw_wall_p99_ms: Option<f64>,
    /// The mean simulation frame's service, without the frame's own tick.
    pub(crate) service_ms: f64,
    pub(crate) pictures: usize,
    /// Wall time between battlefield hand-offs. This ends before display scanout.
    pub(crate) present_mean_ms: Option<f64>,
    pub(crate) present_p50_ms: Option<f64>,
    pub(crate) present_p95_ms: Option<f64>,
    pub(crate) present_p99_ms: Option<f64>,
    pub(crate) resources: resources::Report,
    /// Battlefield pictures with a moving unit sampled between adjacent ticks.
    pub(crate) intermediate_pictures: usize,
    /// Hand-offs with a submitted infantry body origin strictly between its endpoints.
    pub(crate) infantry_pictures: usize,
    /// Intermediate pictures containing motion from each flight locomotor.
    pub(crate) jumpjet_pictures: usize,
    pub(crate) fly_pictures: usize,
    /// Intermediate translations of vessels, hover units and non-voxel Drive units.
    pub(crate) ship_pictures: usize,
    /// Uncached stable voxel draws with live native byte depth, by colour source.
    pub(crate) buffered_voxels: crate::render::unit_pose_cache::BufferedDraws,
    pub(crate) hover_pictures: usize,
    pub(crate) shp_drive_pictures: usize,
    /// Lowest live, on-map mobile population among the sampled pictures.
    pub(crate) fewest_mobile: Option<usize>,
    /// The mean simulation frame's own wall time and its 99th percentile.
    pub(crate) tick_ms: f64,
    pub(crate) tick_p95_ms: f64,
    pub(crate) tick_p99_ms: f64,
    pub(crate) ticks: usize,
    /// The simulation frames that ran on the simulation thread.
    pub(crate) lent_ticks: u32,
}

/// What a frame pass measured, for [`FrameCost::count`].
pub(crate) enum Sample<'a> {
    /// A `service_match_runtime` pass ended.
    Service(Span),
    /// A tick run inline by the service ended.
    InlineTick(Span),
    /// A picture was handed off.
    Picture(Span),
    /// A simulation frame took `took` on its thread: the simulation thread
    /// when `lent`.
    Tick { took: Duration, lent: bool },
    /// A battlefield picture was handed off `at`, with the unit motion it
    /// drew, its buffered voxel draws and the live mobile population.
    Battlefield {
        size: [u32; 2],
        at: Instant,
        motion: &'a crate::app::presentation::unit_motion::UnitMotion,
        buffered: crate::render::unit_pose_cache::BufferedDraws,
        population: &'a dyn Fn() -> Option<usize>,
    },
}

/// Start a span on the calling thread; it counts only while `cost` does.
pub(crate) fn begin(cost: Option<&FrameCost>) -> Span {
    let counting = cost.is_some_and(FrameCost::counting);
    Span {
        cpu: counting.then(calling_thread_cpu).flatten(),
        wall: counting.then(Instant::now),
        storage_cpu: cost.map_or(Duration::ZERO, |c| c.storage_cpu),
    }
}

#[cfg(all(test, tests_app))]
mod tests {
    use super::*;

    #[test]
    fn exclude_only_spills_inside_this_span_and_keep_real_service_work() {
        let ms = Duration::from_millis;
        let span = Span {
            cpu: Some(ms(8)),
            wall: None,
            storage_cpu: ms(3),
        };
        assert_eq!(span.accounted(ms(11), ms(3)), ms(11));
        assert_eq!(span.accounted(ms(11), ms(7)), ms(7));
        assert_eq!(span.accounted(ms(0), ms(7)), ms(0));
        assert!(begin(None).elapsed(ms(0)).is_none());
    }

    #[test]
    fn the_switch_reads_a_frame_and_counts_from_it() {
        assert!(FrameCost::from_value(None).is_none());
        assert!(FrameCost::from_value(Some("soon")).is_none());
        let mut cost = FrameCost::from_value(Some(" 300 ")).expect("a frame");
        cost.observe_frame(299);
        assert!(!cost.counting());
        cost.observe_frame(300);
        cost.observe_frame(450);
        assert_eq!(cost.frames, Some((300, 450)));
    }

    #[test]
    fn a_frame_costs_its_picture_and_its_service_without_inline_ticks() {
        let ms = Duration::from_millis;
        let mut cost = FrameCost {
            frames: Some((300, 302)),
            // Two simulation frames' passes, one of which ran its 20 ms tick.
            service: ms(32),
            inline_ticks: ms(20),
            lent: 1,
            ..FrameCost::default()
        };
        for x in [4, 6, 8, 6] {
            cost.pictures.push(ms(x));
        }
        for x in [20, 30] {
            cost.ticks.push(ms(x));
        }
        cost.observe_size([1920, 1080]);
        cost.observe_size([1920, 1080]);
        cost.observe_size([3840, 2160]);
        let report = cost.report().expect("pictures and ticks were counted");
        assert_eq!(report.draw_size, Some([3840, 2160]));
        assert_eq!(report.size_changes, 1);
        assert_eq!((report.draw_ms, report.service_ms), (6.0, 6.0));
        assert_eq!(report.frame_ms, 12.0);
        assert_eq!((report.draw_p50_ms, report.draw_p99_ms), (6.0, 8.0));
        assert_eq!((report.tick_ms, report.tick_p99_ms), (25.0, 30.0));
        assert_eq!(
            (report.pictures, report.ticks, report.lent_ticks),
            (4, 2, 1)
        );
        // Nothing to report before a picture is counted.
        assert_eq!((report.tick_p95_ms, report.draw_p95_ms), (30.0, 8.0));
        cost.draw_wall.failed = true;
        assert_eq!(cost.report(), None);
        cost.draw_wall.failed = false;
        cost.pictures = Durations::default();
        assert_eq!(cost.report(), None);
    }
}
