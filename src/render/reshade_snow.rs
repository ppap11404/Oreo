//! Alpha-blended snowfall using the battlefield camera and shroud plane.

use std::cell::Cell;

use anyhow::Result;
use wgpu::util::DeviceExt;

use super::batch::BatchRenderer;
use super::gpu::{GpuContext, block_on};
use super::reshade::Tuning;

const SNOW_LOOP_SECONDS: f32 = 36.0;
fn snow_shader(files: &super::filter_sources::ShaderFiles) -> Result<String> {
    let world = concat!(
        include_str!("tactical_a_source.wgsl"), "\n",
        include_str!("tactical_a.wgsl"), "\n",
        include_str!("reshade_color.wgsl"),
    );
    Ok(format!("{world}\n{}", files.read("reshade_snow.wgsl")?))
}

#[derive(Clone, Copy, Default)]
struct SnowClock {
    last_seconds: Option<f32>,
    travel: [f32; 2],
    sway: f32,
    landing_phase: f32,
    last_moving_speed: Option<f32>,
}

impl SnowClock {
    fn advance(&mut self, seconds: f32, speed: f32, [x, y]: [f32; 2]) {
        let previous = self.last_seconds.replace(seconds).unwrap_or(seconds);
        if speed > 0.0 {
            self.last_moving_speed = Some(speed);
            let elapsed = (seconds - previous).max(0.0) / SNOW_LOOP_SECONDS;
            let distance = elapsed * speed;
            self.travel[0] = (self.travel[0] + x * distance).rem_euclid(1.0);
            self.travel[1] = (self.travel[1] + y * distance).rem_euclid(1.0);
            self.sway = (self.sway + distance).fract();
            // Landing fade is timed in seconds at every nonzero fall speed.
            self.landing_phase = (self.landing_phase + elapsed).fract();
        }
    }
}

pub(super) struct Snow {
    pipeline: wgpu::RenderPipeline,
    clock: Cell<SnowClock>,
}

impl Snow {
    pub(super) fn new(
        gpu: &GpuContext,
        batch: &BatchRenderer,
        water_mask_layout: &wgpu::BindGroupLayout,
        files: &super::filter_sources::ShaderFiles,
    ) -> Result<Self> {
        let source = snow_shader(files)?;
        let device = gpu.device();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ProceduralSnow"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ProceduralSnow"),
            bind_group_layouts: &[Some(batch.camera_bind_group_layout()), Some(water_mask_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ProceduralSnow"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("snow_triangle"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<[[f32; 4]; 4]>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4],
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("ProceduralSnow"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: gpu.surface_format(),
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        if let Some(error) = block_on(scope.pop()) {
            return Err(error.into());
        }
        Ok(Self { pipeline, clock: Cell::default() })
    }

    pub(super) fn encode(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        [x, y, width, height]: [u32; 4],
        batch: &BatchRenderer,
        water_mask: &wgpu::BindGroup,
        seconds: f32,
        tuning: Tuning,
    ) {
        let mut clock = self.clock.get();
        let (x_direction, y_direction) = tuning.snow_direction.to_radians().sin_cos();
        clock.advance(seconds, tuning.snow_speed, [x_direction, y_direction]);
        self.clock.set(clock);
        if !tuning.snow_visible() || width == 0 || height == 0 {
            return;
        }
        let [saturation, hue, brightness] = tuning.snow_color.lanes();
        let params = [
            [tuning.snow_density, clock.travel[0], clock.travel[1], clock.sway],
            [tuning.snow_size, 1.0 - tuning.snow_transparency, x_direction, y_direction],
            [clock.landing_phase, tuning.snow_fade_seconds, clock.last_moving_speed.unwrap_or(1.0), SNOW_LOOP_SECONDS],
            [saturation, hue, brightness, 0.0],
        ];
        let instance = gpu.device().create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Snow parameters"),
            contents: bytemuck::bytes_of(&params),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Procedural snow"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0.0, 1.0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, batch.camera_bind_group(), &[]);
        pass.set_bind_group(1, water_mask, &[]);
        pass.set_vertex_buffer(0, instance.slice(..));
        pass.draw(0..3, 0..1);
    }
}

#[cfg(all(test, tests_render_a_r))]
mod tests {
    use super::{snow_shader, SNOW_LOOP_SECONDS, SnowClock};

    #[test]
    fn snow_travel_wraps_without_resetting_when_direction_changes() {
        let mut clock = SnowClock::default();
        clock.advance(72.0, 1.0, [0.0, 1.0]);
        clock.advance(72.0 + SNOW_LOOP_SECONDS / 2.0, 1.0, [0.0, 1.0]);
        assert_eq!(clock.travel, [0.0, 0.5]);
        clock.advance(100.0, 0.0, [1.0, 0.0]);
        assert_eq!(clock.travel, [0.0, 0.5]);
        clock.advance(109.0, 2.0, [-1.0, 0.0]);
        assert_eq!(clock.travel, [0.5, 0.5]);
        clock.advance(127.0, 1.0, [0.0, 1.0]);
        assert_eq!(clock.travel, [0.5, 0.0]);
    }

    #[test]
    fn landing_clock_uses_seconds_and_freezes_at_zero_speed() {
        let mut slow = SnowClock::default();
        let mut fast = SnowClock::default();
        for time in [1.0, 1.5, 2.0] {
            slow.advance(time, 0.5, [0.0, 1.0]);
            fast.advance(time, 3.0, [0.0, 1.0]);
        }
        assert_eq!(slow.landing_phase, fast.landing_phase);
        assert_ne!(slow.travel, fast.travel);
        let phase = fast.landing_phase;
        fast.advance(3.0, 0.0, [0.0, 1.0]);
        assert_eq!(phase, fast.landing_phase);
        assert_eq!(fast.last_moving_speed, Some(3.0));
    }

    #[test]
    fn snowfall_shader_validates_with_the_tactical_camera_and_shroud() {
        let source = snow_shader(&crate::render::filter_sources::ShaderFiles::new(None)).unwrap();
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
    }
}
