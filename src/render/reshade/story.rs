//! Presentation-only overrides for short story shots. Keep the player's
//! pipeline, preset and slider history intact even if loading a shot fails.
use super::*;
use crate::sim::gameplay_sdk::scene::{Lighting, Scene};

#[derive(Default)]
pub(super) struct StoryFx {
    pub(super) grade: Option<wgpu::RenderPipeline>,
    pub(super) active: bool,
    filter: Option<CustomFilter>,
    attempted: bool,
    light: Option<Lighting>,
}

impl Effects {
    pub(super) fn effective_snow(&self) -> Tuning {
        let mut t = self.tuning;
        if self.weather_active() {
            t.snow_density = 0.;
        } else if t.weather.mode != crate::render::climate::Mode::Off
            && let Some(look) = self.story.light
            && let Some(amount) = look.snow
        {
            t.snow_density = amount;
            t.snow_direction = look.wind;
            t.snow_size = look.size;
            t.snow_speed = look.speed;
            t.snow_transparency = 0.;
            t.snow_color = Default::default();
        }
        t.snow_density = self.quality.snow(t.snow_density);
        t
    }

    pub(super) fn selected(&self) -> Option<&CustomFilter> {
        let selected = if self.story.active {
            self.story.filter.as_ref()
        } else {
            self.custom.as_ref()
        };
        selected.filter(|f| {
            self.quality.allow_filter(f.options.live_lighting)
                && !(self.weather_active() && weather::managed_filter(f))
        })
    }
    pub(super) fn selected_mut(&mut self) -> Option<&mut CustomFilter> {
        self.selected()?;
        if self.story.active {
            self.story.filter.as_mut()
        } else {
            self.custom.as_mut()
        }
    }

    /// Resolve shader names once on entering a scene. No file from a mod is
    /// compiled here: only the player's existing filter library is addressable.
    pub(crate) fn set_scene(
        &mut self,
        gpu: &GpuContext,
        batch: &BatchRenderer,
        dir: Option<&Path>,
        shot: Option<(&Scene, f32, Lighting)>,
    ) {
        self.story.active = false;
        self.story.light = None;
        let Some((s, t, light)) = shot else { return };
        self.story.light = Some(light);
        if !self.story.attempted {
            self.story.attempted = true;
            let files = ShaderFiles::new(dir);
            if self.snow.is_none() {
                self.snow = Snow::new(gpu, batch, self.water_mask.layout(), &files)
                    .inspect_err(|e| log::warn!("Story snow unavailable: {e:#}"))
                    .ok();
            }
            self.story.grade = create_pipeline(
                gpu.device(),
                gpu.surface_format(),
                &self.quad_layout,
                &self.custom_vertex,
                include_str!("../story_grade.wgsl"),
                "StoryGrade",
            )
            .inspect_err(|e| log::warn!("Story grade unavailable: {e:#}"))
            .ok();
        }
        if s.filter.is_empty() {
            return;
        }
        if self
            .story
            .filter
            .as_ref()
            .and_then(|f| f.library_name.as_ref())
            != Some(&s.filter)
        {
            let path = dir
                .and_then(|d| filter_path(d, &s.filter))
                .or_else(|| filter_sources::packaged().map(|p| p.join(&s.filter)));
            let Some(path) = path else { return };
            let mut f = CustomFilter::new(path, Some(s.filter.clone()));
            if let Err(e) = f.reload(
                gpu.device(),
                gpu.surface_format(),
                &self.custom_layout,
                &self.custom_vertex,
            ) {
                log::warn!("Optional story filter unavailable: {e:#}");
            }
            self.story.filter = Some(f);
        }
        if let Some(f) = self.story.filter.as_mut().filter(|f| f.pipeline.is_some()) {
            self.story.active = true;
            for p in &mut f.options.parameters {
                let [lo, hi] = p.range;
                let fraction = s.parameter(t, &p.id, (p.default - lo) / (hi - lo));
                p.value = (lo + (hi - lo) * fraction).clamp(lo, hi);
            }
        }
    }

    pub(super) fn grade_light(&self) -> Option<Lighting> {
        self.story.grade.as_ref()?;
        self.story
            .light
            .filter(|v| v.ambient != 1.0 || v.tint != 0.0 || v.fade != 0.0)
    }

    pub(super) fn encode_grade(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        viewport: [u32; 4],
        batch: &BatchRenderer,
        seconds: f32,
    ) {
        let Some(v) = self.grade_light() else { return };
        let mut quad = custom_quad(viewport);
        quad.args = [v.ambient, v.tint, v.fade, 0.0];
        self.encode(
            Stage::Grade,
            gpu,
            encoder,
            target,
            viewport,
            batch.camera_uniform(),
            seconds,
            &[quad],
            None,
        );
    }
}
