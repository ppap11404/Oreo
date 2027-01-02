//! Fixed-width benchmark records. Keep a short run in memory. For a long
//! run, write full blocks between measured frames and read them back only
//! for reports. No allocation depends on the requested run length.

use crate::util::sync::Mutex;
use crate::util::time::Duration;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};

const BLOCK: usize = 32_768;

#[derive(Debug, Default)]
pub struct Samples<const N: usize> {
    len: u64,
    file: Option<Mutex<File>>,
    tail: Vec<u8>,
}

pub fn percentile_rank(count: u64, fraction: f64) -> u64 {
    (count.saturating_sub(1) as f64 * fraction).round() as u64
}

pub fn nanos(time: Duration) -> u64 {
    // A single interval would need to exceed 584 years to overflow.
    time.as_nanos().min(u128::from(u64::MAX - 1)) as u64
}

pub struct Stats<const P: usize> {
    pub count: u64,
    pub total: Duration,
    pub mean_ms: f64,
    pub max_ms: f64,
    pub percentiles_ms: [f64; P],
}

impl<const N: usize> Samples<N> {
    const BYTES: usize = N * 8;

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    /// The next prepare will touch the anonymous file. Callers with
    /// enclosing CPU spans can exclude storage work just at these boundaries.
    pub fn will_flush(&self) -> bool {
        N != 0 && self.tail.len() == Self::BYTES * BLOCK
    }

    /// Flush before advancing so even a failed write leaves every completed
    /// frame available. Only complete blocks are read from the file.
    pub fn prepare(&mut self) -> io::Result<()> {
        if N == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "zero sample width",
            ));
        }
        if self.will_flush() {
            let file = match &mut self.file {
                Some(file) => file,
                slot => slot.insert(Mutex::new(crate::util::file_system::sample_file()?)),
            }
            .get_mut()
            .map_err(|_| io::Error::other("sample file lock poisoned"))?;
            // Reports rewind this handle and an interrupted write can leave
            // a partial block. Always resume at the last committed boundary.
            let offset = (self.len - BLOCK as u64)
                .checked_mul(Self::BYTES as u64)
                .ok_or_else(|| io::Error::other("sample file exceeds 64-bit offsets"))?;
            file.seek(SeekFrom::Start(offset))?;
            file.write_all(&self.tail)?;
            self.tail.clear();
        }
        Ok(())
    }

    /// Append one row after a successful prepare. Splitting the two operations
    /// keeps file writes outside timed spans, even at a block boundary.
    pub fn push(&mut self, row: [u64; N]) {
        assert!(
            self.tail.len() < Self::BYTES * BLOCK,
            "call prepare before appending samples"
        );
        if self.tail.capacity() == 0 {
            // 24-byte records need a non-power-of-two block.
            self.tail.reserve_exact(Self::BYTES * BLOCK);
        }
        for word in row {
            self.tail.extend_from_slice(&word.to_ne_bytes());
        }
        self.len += 1;
    }

    /// Visit rows in frame order, with a zero-based index. A report uses
    /// one read buffer regardless of how many blocks have spilled.
    pub fn visit(&self, mut emit: impl FnMut(u64, [u64; N]) -> io::Result<()>) -> io::Result<()> {
        if N == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "zero sample width",
            ));
        }
        let mut index = 0;
        let mut block = |bytes: &[u8]| -> io::Result<()> {
            for row in bytes.chunks_exact(Self::BYTES) {
                let words = std::array::from_fn(|i| {
                    u64::from_ne_bytes(row[i * 8..][..8].try_into().unwrap())
                });
                emit(index, words)?;
                index += 1;
            }
            Ok(())
        };
        if let Some(file) = self.file.as_ref() {
            // All ranks share one cursor. A nested visitor must fail instead of
            // rewinding it underneath another pass or deadlocking the caller.
            let mut file = file
                .try_lock()
                .map_err(|_| io::Error::other("sample stream busy"))?;
            file.rewind()?;
            let mut buffer = vec![0; Self::BYTES * BLOCK];
            let spilled = self.len - (self.tail.len() / Self::BYTES) as u64;
            for _ in 0..spilled / BLOCK as u64 {
                file.read_exact(&mut buffer)?;
                block(&buffer)?;
            }
        }
        block(&self.tail)
    }

    /// Columns of timings hold nanoseconds, with u64::MAX for unavailable
    /// CPU time. Rank only the included frames, retaining nanosecond precision.
    pub fn stats<const P: usize>(
        &self,
        column: usize,
        skip: u64,
        fractions: [f64; P],
    ) -> io::Result<Stats<P>> {
        if column >= N || fractions.iter().any(|p| !(0.0..=1.0).contains(p)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid sample column or rank",
            ));
        }
        let scan = |consume: &mut dyn FnMut(u64)| {
            self.visit(|i, row| {
                if i >= skip && row[column] != u64::MAX {
                    consume(row[column]);
                }
                Ok(())
            })
        };
        let mut total = Duration::ZERO;
        let mut count = 0;
        let mut max = 0;
        scan(&mut |ns| {
            total += Duration::from_nanos(ns);
            count += 1;
            max = max.max(ns);
        })?;
        let mut ranks = fractions.map(|p| percentile_rank(count, p));
        let mut values = [0u64; P];
        // Select the requested ranks one byte at a time, most significant
        // first. After each pass a rank is relative to its selected prefix.
        // All percentiles share the pass. Equal samples retain their weight.
        let mut mask = 0;
        let bytes = (u64::BITS - max.leading_zeros()).div_ceil(8);
        for byte in (0..bytes).rev() {
            let shift = byte * 8;
            let mut bins = [[0u64; 256]; P];
            scan(&mut |ns| {
                let bin = ((ns >> shift) & 255) as usize;
                for i in 0..P {
                    if ns & mask == values[i] {
                        bins[i][bin] += 1;
                    }
                }
            })?;
            for i in 0..P {
                for (bin, n) in bins[i].iter().copied().enumerate() {
                    if ranks[i] < n {
                        values[i] |= (bin as u64) << shift;
                        break;
                    }
                    ranks[i] -= n;
                }
            }
            mask |= 255u64 << shift;
        }
        let ms = |ns| Duration::from_nanos(ns).as_secs_f64() * 1000.0;
        Ok(Stats {
            count,
            total,
            mean_ms: total.as_secs_f64() * 1000.0 / count.max(1) as f64,
            max_ms: ms(max),
            percentiles_ms: values.map(ms),
        })
    }
}

#[cfg(all(test, tests_util))]
mod tests {
    use super::*;

    #[test]
    fn flush_work_is_announced_only_at_full_block_boundaries() {
        let mut samples = Samples::<1>::default();
        for i in 0..=(BLOCK * 2) {
            assert_eq!(samples.will_flush(), i != 0 && i % BLOCK == 0);
            samples.prepare().unwrap();
            assert!(!samples.will_flush());
            samples.push([i as u64]);
        }
    }

    #[test]
    fn invalid_columns_and_ranks_are_rejected() {
        let samples = Samples::<1>::default();
        assert!(samples.stats(1, 0, [0.5]).is_err());
        assert!(samples.stats(0, 0, [f64::NAN]).is_err());
        assert!(samples.stats(0, 0, [1.001]).is_err());
        assert!(Samples::<0>::default().prepare().is_err());
    }

    #[test]
    fn timing_percentiles_match_sorting_with_warmup_missing_cpu_and_ties() {
        for n in [0, 1, 2, 37, BLOCK, BLOCK + 1, BLOCK * 2 + 19] {
            if cfg!(all(target_arch = "wasm32", target_os = "unknown")) && n > BLOCK {
                continue;
            }
            let mut rows = Samples::default();
            let mut reference = Vec::new();
            for i in 0..n as u64 {
                let ns = match i % 7 {
                    0 => 0,
                    1 => 256,
                    2 => u64::MAX,
                    3 => (1 << 57) + i,
                    _ => (i * 99_991) % 1_000_000,
                };
                rows.prepare().unwrap();
                rows.push([i, ns]);
                reference.push(ns);
            }
            for skip in [0, n / 3, n + 1] {
                let mut sorted: Vec<_> = reference
                    .iter()
                    .skip(skip)
                    .copied()
                    .filter(|&value| value != u64::MAX)
                    .collect();
                sorted.sort_unstable();
                let fractions = [0.0, 0.5, 0.95, 0.99, 1.0];
                let stats = rows.stats(1, skip as u64, fractions).unwrap();
                assert_eq!(stats.count, sorted.len() as u64);
                assert_eq!(
                    stats.total,
                    sorted.iter().copied().map(Duration::from_nanos).sum()
                );
                for (fraction, got) in fractions.into_iter().zip(stats.percentiles_ms) {
                    let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
                    let expected = sorted.get(index).copied().unwrap_or(0);
                    assert_eq!(got, Duration::from_nanos(expected).as_secs_f64() * 1000.0);
                }
            }
        }
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    #[test]
    fn a_million_frames_keep_one_block_and_replay_every_row_in_order() {
        let mut rows = Samples::default();
        for i in 0..1_000_000u64 {
            rows.prepare().unwrap();
            rows.push([i, !i]);
            if i + 1 == BLOCK as u64 {
                assert!(rows.file.is_none());
            }
        }
        assert_eq!(rows.len(), 1_000_000);
        assert!(rows.tail.capacity() <= BLOCK * 16);
        assert!(rows.file.is_some());
        let mut read = 0;
        rows.visit(|i, row| {
            assert_eq!(row, [i, !i]);
            read += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(read, rows.len());
        let stats = rows.stats(0, 0, [0.50, 0.99]).unwrap();
        assert_eq!(
            stats.percentiles_ms,
            [500_000u64, 989_999].map(|ns| Duration::from_nanos(ns).as_secs_f64() * 1000.0)
        );
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    #[test]
    fn failed_report_and_partial_write_do_not_hide_or_duplicate_frames() -> io::Result<()> {
        let mut rows = Samples::default();
        for i in 0..3 * BLOCK as u64 {
            rows.prepare()?;
            rows.push([i, !i, i + 1]);
        }
        let file = rows.file.as_mut().unwrap().get_mut().unwrap();
        // Simulate a failed write of the third block before it is committed.
        file.write_all(&[0x42; 31])?;
        let check = |i: u64, row| {
            assert_eq!(row, [i, !i, i + 1]);
            Ok(())
        };
        rows.visit(check)?;
        let interrupted = rows.visit(|_, _| Err(io::ErrorKind::BrokenPipe.into()));
        assert_eq!(interrupted.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        rows.prepare()?;
        let i = rows.len();
        rows.push([i, !i, i + 1]);
        rows.visit(check)?;
        assert_eq!(rows.len(), 3 * BLOCK as u64 + 1);
        rows.file.as_ref().unwrap().lock().unwrap().set_len(17)?;
        assert_eq!(
            rows.visit(check).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        Ok(())
    }
}
