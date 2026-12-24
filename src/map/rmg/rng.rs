//! The map-generation RNG: the native generator's state and raw draw
//! (`util::native_random`, shared with the scenario stream) with this
//! generator's caller-side range reduction.
//!
//! Verified against golden vectors in `tools/rmg_oracle/vectors/rng.json`,
//! which were produced by running the original routines under emulation.

use super::x87::TruncF64;
use crate::rng_continuation::{MAPGEN_RNG_STATE_WORDS, MapGenRngContinuation};
use crate::util::native_random::{self, LAG};
use crate::util::native_x87::X87Chop53;

/// Number of state words in the generator buffer.
const STATE_LEN: usize = MAPGEN_RNG_STATE_WORDS;
/// Multiplier that converts a raw draw to `[0, 1)`.
///
/// This is NOT bit-exact `2^-32`: the stored constant carries one extra
/// mantissa bit. Writing `1.0 / 4294967296.0` here silently diverges from the
/// original on values that land near a rounding boundary.
pub const RANGE_K_BITS: u64 = 0x3DF0_0000_0010_0000;

/// The map generator's random number generator.
#[derive(Debug, Clone)]
pub struct RmgRng {
    state: [u32; STATE_LEN],
    idx_a: usize,
    idx_b: usize,
}

impl RmgRng {
    /// Seed the generator ([`native_random::seeded_words`]).
    pub fn new(seed: u16) -> Self {
        Self {
            state: native_random::seeded_words(u32::from(seed)),
            idx_a: 0,
            idx_b: LAG,
        }
    }

    /// Seal the exact current native cursor into the move-only handoff DTO.
    pub fn into_continuation(self) -> MapGenRngContinuation {
        MapGenRngContinuation::from_native_parts(0, self.state, self.idx_a, self.idx_b)
    }

    /// Draw one raw word: XOR the lagged pair into the leading slot, return it,
    /// then advance both cursors with wraparound.
    pub fn next_u32(&mut self) -> u32 {
        native_random::draw(&mut self.state, &mut self.idx_a, &mut self.idx_b)
    }

    /// Convert a draw to `[0, 1)` using the original's exact constant.
    ///
    /// The multiply truncates: the original loads the draw as an integer and
    /// multiplies under round-toward-zero, so an ordinary `f64` product rounds
    /// the wrong way and drifts by an ulp on some draws.
    ///
    /// Native: `RandomMapGenerator::NextUniform01 @ 0x00598000`.
    pub fn next_unit(&mut self) -> f64 {
        let draw = TruncF64::from_f64(f64::from(self.next_u32()));
        draw.mul(TruncF64::from_f64(f64::from_bits(RANGE_K_BITS)))
            .to_f64()
    }

    /// Inclusive uniform integer in `[min, max]`.
    ///
    /// Operand order matters and is not the obvious one: the original computes
    /// `draw * span * K + min`, scaling by the span *before* converting to a
    /// unit interval. Doing `next_unit() * span` instead rounds differently.
    ///
    /// The rejection loop is part of the behaviour, not a safety net: when the
    /// scaled value lands above `max` the original re-draws, consuming another
    /// word. Anything that reproduces the draw *stream* has to re-draw too.
    pub fn uniform(&mut self, min: i32, max: i32) -> i32 {
        debug_assert!(min <= max, "uniform range must be non-empty");
        let span = TruncF64::from_f64(f64::from(max - min + 1));
        let scale = TruncF64::from_f64(f64::from_bits(RANGE_K_BITS));
        let floor = TruncF64::from_f64(f64::from(min));
        loop {
            let draw = TruncF64::from_f64(f64::from(self.next_u32()));
            let scaled = draw.mul(span).mul(scale).add(floor);
            let value = X87Chop53::ftol_f64_low_masked(scaled.to_f64());
            if value <= max {
                return value;
            }
        }
    }

    /// Import an original-executable control through the existing opaque
    /// continuation boundary. Production generation always starts via `new`;
    /// this hook lets numerical controls supply native-observed full states
    /// without exposing mutable RNG words to phase modules.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn from_native_control(continuation: MapGenRngContinuation) -> Self {
        let (disabled, state, idx_a, idx_b) = continuation.into_native_parts();
        assert_eq!(
            disabled, 0,
            "generation controls require an unlocked MapGen stream"
        );
        assert!(idx_a < STATE_LEN && idx_b < STATE_LEN);
        Self {
            state,
            idx_a,
            idx_b,
        }
    }

    /// Cursor positions, for tests that assert the seeded starting state.
    #[cfg(any(test, feature = "test-support"))]
    fn cursors(&self) -> (usize, usize) {
        (self.idx_a, self.idx_b)
    }

    /// State word, for tests that compare against the golden vectors.
    #[cfg(any(test, feature = "test-support"))]
    fn state_word(&self, index: usize) -> u32 {
        self.state[index]
    }
}

#[cfg(all(test, tests_map))]
mod tests {
    use super::*;

    #[test]
    fn range_constant_is_not_two_pow_minus_32() {
        assert_eq!(RANGE_K_BITS, 0x3DF0_0000_0010_0000);
        assert_ne!(
            RANGE_K_BITS,
            (1.0f64 / 4294967296.0).to_bits(),
            "the original constant carries an extra mantissa bit"
        );
    }

    #[test]
    fn uniform_reaches_both_endpoints() {
        let mut rng = RmgRng::new(4321);
        let mut low = false;
        let mut high = false;
        for _ in 0..4000 {
            match rng.uniform(0, 3) {
                0 => low = true,
                3 => high = true,
                _ => {}
            }
        }
        assert!(low && high, "inclusive range must reach 0 and 3");
    }

    #[test]
    fn cursors_wrap_without_desync() {
        // Run well past one full lap of the 250-word buffer.
        let mut rng = RmgRng::new(99);
        for _ in 0..1000 {
            rng.next_u32();
        }
        let (a, b) = rng.cursors();
        assert!(a < STATE_LEN && b < STATE_LEN, "cursors left the buffer");
        assert_eq!(
            (b + STATE_LEN - a) % STATE_LEN,
            LAG,
            "cursors must stay exactly LAG apart"
        );
    }
}
