//! Observer owned by one private, offline Studio match. The simulation has no
//! read path from the probe, its file system or GPU. Only the staged gameplay
//! harness publishes measurements; missing frames never count as success.
mod visual;
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Seek, Write},
    path::PathBuf,
};
pub(crate) use visual::Visual;

#[derive(Default)]
pub(super) struct Recorder(Option<Run>);
struct Run {
    dir: PathBuf,
    output: File,
    // The app's normal Main stream is shared with asynchronous audio and UI.
    // Give offline picture tests their own tactical stream. This never seeds
    // the simulation, changes a match request or affects normal Studio play.
    tactical: Option<crate::sim::rng::MainRng>,
    prefix: Option<String>,
    captures: BTreeSet<u32>,
    visual: bool,
    pending: Option<Box<Visual>>,
    visual_remaining: usize,
    end: u32,
    last: Option<u32>,
    failed: usize,
}

impl Recorder {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn begin(&mut self, dir: PathBuf, seed: u32) -> Result<()> {
        let path = dir.join("studio-probe.json");
        ensure!(path.metadata()?.len() <= 4096, "invalid trial file");
        let data: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        let end = data["frames"].as_u64().context("trial frames")?;
        ensure!(
            data["protocol"] == 1 && (1..=3600).contains(&end),
            "unknown trial protocol"
        );
        let prefix = data["plugin"].as_str().map(|s| format!("{s}:trial."));
        let mut captures = BTreeSet::new();
        for value in data["captures"].as_array().context("trial captures")? {
            let frame = value.as_u64().context("trial capture frame")?;
            ensure!(
                prefix.is_some()
                    && (1..=end).contains(&frame)
                    && captures.insert(frame as u32)
                    && captures.len() <= 12,
                "invalid trial capture"
            );
        }
        let visual = match data.get("visual") {
            Some(v) => v.as_bool().context("visual must be boolean")?,
            None => false,
        };
        ensure!(
            !visual || (1..=4).contains(&captures.len()),
            "expected 1..4 visual frames"
        );
        self.0 = Some(Run {
            visual,
            pending: None,
            visual_remaining: 128 << 20,
            output: File::create_new(dir.join("studio-result.json"))?,
            dir,
            tactical: (!captures.is_empty()).then(|| crate::sim::rng::MainRng::new(seed.into())),
            prefix,
            captures,
            end: end as u32,
            last: None,
            failed: 0,
        });
        Ok(())
    }

    /// Active only during rendering of one requested diagnostic frame.
    pub(super) fn visual(&mut self) -> Option<&mut Visual> {
        self.0.as_mut()?.pending.as_deref_mut()
    }

    pub(super) fn finish_visual(
        &mut self,
        tick: u32,
        device: &wgpu::Device,
        submission: wgpu::SubmissionIndex,
    ) -> Result<()> {
        if let Some(run) = self.0.as_mut()
            && let Some(probe) = run.pending.take()
        {
            probe.finish(
                &run.dir,
                tick,
                device,
                submission,
                &mut run.visual_remaining,
            )?;
        }
        Ok(())
    }

    pub(super) fn tactical_draws(&self) -> Option<crate::sim::rng::MainRngDraws> {
        Some(self.0.as_ref()?.tactical.as_ref()?.draws())
    }

    pub(super) fn needs_single_step(&self) -> bool {
        self.0.as_ref().is_some_and(|r| !r.captures.is_empty())
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn observe(
        &mut self,
        _runtime: Option<&crate::sim::runtime::SimRuntime>,
        _frame: u32,
    ) -> Result<Option<u32>> {
        Ok(None)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn observe(
        &mut self,
        runtime: Option<&crate::sim::runtime::SimRuntime>,
        frame: u32,
    ) -> Result<Option<u32>> {
        let Some(run) = &mut self.0 else {
            return Ok(None);
        };
        run.pending = None;
        let Some(view) = runtime.and_then(|rt| rt.simulation.ext_modules().gameplay_view()) else {
            return Ok(None);
        };
        let tick = match &run.prefix {
            None => frame,
            Some(prefix) => view
                .get(0, &format!("{prefix}frame"))
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
        };
        let wanted = run.captures.contains(&tick).then_some(tick);
        if run.visual && wanted.is_some() {
            run.pending = Some(Box::default());
        }
        let disabled = view
            .fields(-1)
            .filter(|(k, _)| k.ends_with(":disabled"))
            .count();
        if disabled == run.failed
            && (run.last == Some(tick)
                || (run.last.is_some() && wanted.is_none() && tick % 30 != 0 && tick != run.end))
        {
            return Ok(wanted);
        }
        let metrics: BTreeMap<_, _> = view
            .fields(-1)
            .filter(|(key, _)| !key.contains(":cmd.") && !key.contains(":duration."))
            .collect();
        let faults: BTreeMap<_, _> = view.faults().collect();
        let mut samples = BTreeMap::new();
        if let Some(prefix) = &run.prefix {
            for (name, value) in view.fields(0) {
                if let Some(k) = name.strip_prefix(prefix) {
                    samples.insert(k, value);
                }
            }
        }
        if disabled > run.failed {
            log::error!(target:"gameplay","Gameplay plugin suspended at frame {frame}: {faults:?}");
        }
        let sim = &runtime.context("missing observed simulation")?.simulation;
        let rng = sim.rng_views();
        let data = serde_json::json!({"protocol":1,"tick":tick,"engineFrame":frame,"samples":samples,
            "scenarioCursor":[rng.scenario.index_a,rng.scenario.index_b],"binaryFrame":sim.session().binary_frame(),
            "profile":metrics,"disabled":disabled,"faults":faults,
            "trace":view.trace().rev().take(20).collect::<Vec<_>>()});
        let bytes = serde_json::to_vec(&data)?;
        ensure!(bytes.len() <= 1 << 20, "trial observation exceeded 1 MiB");
        run.output.rewind()?;
        run.output.write_all(&bytes)?;
        run.output.set_len(bytes.len() as u64)?;
        run.output.flush()?;
        run.last = Some(tick);
        run.failed = disabled;
        Ok(wanted)
    }

    pub(super) fn complete(
        &mut self,
        tick: u32,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<()> {
        use image::ImageEncoder;
        let run = self.0.as_mut().context("inactive Studio trial")?;
        ensure!(
            run.captures.contains(&tick)
                && pixels.len() as u64 == u64::from(width) * u64::from(height) * 4,
            "invalid Studio readback"
        );
        let mut rgba = pixels.to_vec();
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        let file = File::create_new(run.dir.join(format!("frame-{tick:04}.png")))?;
        image::codecs::png::PngEncoder::new(file).write_image(
            &rgba,
            width,
            height,
            image::ExtendedColorType::Rgba8,
        )?;
        run.captures.remove(&tick);
        log::info!(target:"gameplay","Studio captured frame {tick} at {width}x{height}");
        Ok(())
    }
}

#[cfg(all(test, tests_app, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    fn probe(captures: &[u32], seed: u32) -> Result<(tempfile::TempDir, Recorder)> {
        let dir = tempfile::tempdir()?;
        let text =
            serde_json::json!({"protocol":1, "frames":9, "plugin":"test", "captures":captures});
        std::fs::write(dir.path().join("studio-probe.json"), text.to_string())?;
        let mut record = Recorder::default();
        record.begin(dir.path().to_owned(), seed)?;
        Ok((dir, record))
    }

    #[test]
    fn gameplay_studio_tactical_stream_is_local_to_picture_tests() -> Result<()> {
        assert!(Recorder::default().tactical_draws().is_none());
        let (_plain_dir, plain) = probe(&[], 15)?;
        assert!(plain.tactical_draws().is_none() && !plain.needs_single_step());
        let (_a_dir, a) = probe(&[2, 3], 15)?;
        let (_b_dir, b) = probe(&[2, 3], 15)?;
        let (_c_dir, c) = probe(&[2, 3], 16)?;
        let draws = |record: &Recorder| {
            (0..32)
                .map(|_| record.tactical_draws().unwrap().next_u32())
                .collect::<Vec<_>>()
        };
        let first = draws(&a);
        let second = draws(&a);
        assert_ne!(first, second);
        assert_eq!(first, draws(&b));
        assert_eq!(second, draws(&b));
        assert_ne!(first, draws(&c));
        Ok(())
    }

    #[test]
    fn gameplay_studio_only_completes_requested_gpu_frames_once() -> Result<()> {
        for bad in [&[0][..], &[10], &[2, 2]] {
            assert!(probe(bad, 1).is_err());
        }
        let (dir, mut rec) = probe(&[2, 3], 7)?;
        assert!(rec.needs_single_step());
        assert!(rec.complete(1, 1, 1, &[1, 2, 3, 4]).is_err());
        assert!(rec.complete(2, 1, 1, &[1, 2, 3]).is_err());
        rec.complete(2, 1, 1, &[1, 2, 3, 4])?;
        assert!(rec.complete(2, 1, 1, &[5, 6, 7, 8]).is_err());
        assert!(rec.needs_single_step());
        rec.complete(3, 1, 1, &[5, 6, 7, 8])?;
        assert!(!rec.needs_single_step());
        for (n, expected) in [(2, [3, 2, 1, 255]), (3, [7, 6, 5, 255])] {
            let file = dir.path().join(format!("frame-{n:04}.png"));
            assert_eq!(image::open(file)?.to_rgba8().get_pixel(0, 0).0, expected);
        }
        Ok(())
    }
}
