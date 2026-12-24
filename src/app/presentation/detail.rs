//! Process-lived presentation detail state from active-retail gamemd.exe.
//!
//! Logic55AFB0 counts visits; Throttle55E33B publishes them every 60 wall-clock
//! buckets (timeGetTime >> 4). GameGetMinFrameRate55AF60 owns the hysteresis
//! shared by Anim and LaserDraw. Its published rate also supplies WOL's
//! transport pacing without directly mutating deterministic simulation state.
//! Executed controls: tools/spatial_oracle/building_prism.{py,json,meta.json},
//! `laser_fps` and `laser_detail_selection`; gamemd binary.

use crate::rules::ruleset::DetailRules;
use crate::sim::timer::CdTimer;

/// One owner for the native process globals, retained across scenario loads.
#[derive(Debug)]
pub(crate) struct DetailState {
    logic_visits: u32,
    frame_rate: u32,
    total_logic_visits: u32,
    sample_count: u32,
    sample_timer: CdTimer,
    initialized: bool,
    reduced: bool,
    minimum: u32,
    buffer: u32,
}

/// Immutable diagnostics; `minimum` is the selected global, not a query of
/// the mutative hysteresis function.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub(crate) struct DetailObservation {
    frame_rate: u32,
    minimum: u32,
    buffer: u32,
    reduced: bool,
    logic_visits: u32,
    sample_start: i32,
    sample_duration: i32,
    initialized: bool,
}

impl Default for DetailState {
    fn default() -> Self {
        let rules = DetailRules::default();
        Self {
            // ABCD40..ABCD50 and ABCD88..ABCD94 are loader-zero BSS.
            logic_visits: 0,
            frame_rate: 0,
            total_logic_visits: 0,
            sample_count: 0,
            sample_timer: CdTimer::from_raw(0, 0),
            initialized: false,
            reduced: false,
            // File-backed 829FF4/829FF8 are 15/5, matching Rules defaults.
            minimum: rules.min_frame_rate_normal as u32,
            buffer: rules.buffer_zone_width as u32,
        }
    }
}

impl DetailState {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Fill_In_Data6850F5..685110 calls 55AF40/55AF50 with retained Rules
    /// values. These setters preserve the counter, sample timer and latch.
    pub(crate) fn configure_normal(&mut self, rules: &DetailRules) {
        self.set_min_frame_rate(rules.min_frame_rate_normal);
        self.buffer = rules.buffer_zone_width as u32;
    }

    /// `Game__SetMinFrameRate @ 0x0055AF40` stores 829FF4 alone; the
    /// counter, sample timer and reduced latch stay as they are.
    pub(crate) fn set_min_frame_rate(&mut self, minimum: i32) {
        self.minimum = minimum as u32;
    }

    /// Logic55AFB3..55AFD3 increments ABCD40 before the Logic body runs.
    /// A visit counts even when that body exits without committing a frame.
    pub(crate) fn record_logic_visit(&mut self) {
        self.logic_visits = self.logic_visits.wrapping_add(1);
    }

    /// Throttle55E33B..55E403 publishes at most one sample per service pass.
    /// The caller supplies its existing app clock at this boundary, including
    /// passes that did not admit Logic. Native 6C8C40 wraps milliseconds before
    /// shifting; its signed timer consequently retains the clock-wrap delay.
    pub(crate) fn throttle_tail(&mut self, wall_ms: u64) {
        let bucket = ((wall_ms as u32) >> 4) as i32;
        if !self.initialized {
            self.initialized = true;
            self.sample_timer.start(bucket, 0);
        }
        if !self.sample_timer.expired(bucket) {
            return;
        }

        self.frame_rate = self.logic_visits;
        self.logic_visits = 0;
        self.total_logic_visits = self.total_logic_visits.wrapping_add(self.frame_rate);
        self.sample_count = self.sample_count.wrapping_add(1);
        if self.total_logic_visits > i32::MAX as u32 {
            self.total_logic_visits = 0;
            self.sample_count = 0;
        }
        self.sample_timer.start(bucket, 60);
    }

    /// The last published Logic count (ABCD44), without averaging or catch-up.
    pub(crate) fn frame_rate(&self) -> u32 {
        self.frame_rate
    }

    /// YRpp `FPSCounter::GetAverageFrameRate`, as Ares' counter line
    /// computes it (Ares.dll `1006BF2B..1006BF6E`): the published total
    /// (ABCD48) over the sample count (ABCD4C), both unsigned, or 0 before
    /// the first sample.
    pub(crate) fn average_frame_rate(&self) -> f64 {
        if self.sample_count == 0 {
            0.0
        } else {
            f64::from(self.total_logic_visits) / f64::from(self.sample_count)
        }
    }

    /// Whether minimum + buffer wraps (signed INI values). Each
    /// [`Self::minimum_frame_rate`] query can then flip the latch, so two
    /// draws with the same inputs need not agree.
    pub(crate) fn threshold_wraps(&self) -> bool {
        self.minimum.checked_add(self.buffer).is_none()
    }

    pub(crate) fn observation(&self) -> DetailObservation {
        DetailObservation {
            frame_rate: self.frame_rate,
            minimum: self.minimum,
            buffer: self.buffer,
            reduced: self.reduced,
            logic_visits: self.logic_visits,
            sample_start: self.sample_timer.start_frame(),
            sample_duration: self.sample_timer.duration(),
            initialized: self.initialized,
        }
    }

    /// GameGetMinFrameRate55AF60: each consumer query can update ABCD50.
    /// Signed INI values retain their bits; comparisons and addition here are
    /// unsigned. In particular, overflowing min+buffer is not a stable query
    /// to cache across consumers.
    pub(crate) fn minimum_frame_rate(&mut self) -> u32 {
        if self.reduced {
            let threshold = self.minimum.wrapping_add(self.buffer);
            if self.frame_rate < threshold {
                return threshold;
            }
            self.reduced = false;
            return self.minimum;
        }
        if self.frame_rate >= self.minimum {
            return self.minimum;
        }
        self.reduced = true;
        self.minimum.wrapping_add(self.buffer)
    }
}
