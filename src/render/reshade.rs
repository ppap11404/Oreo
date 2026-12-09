//! Native battlefield effects inspired by ReShade for Yuri's Revenge.
//! wgpu validates the WGSL and creates the battlefield pipelines at startup.

use std::cell::RefCell;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use super::batch::CameraUniform;
use super::gpu::{GpuContext, block_on};
use super::laser::LaserDraw;
use super::reshade_qgr::{Emission, Emitter, QgrEffects};
use super::reshade_water::WaterRipples;

const COMMON_SHADER: &str = include_str!("reshade_common.wgsl");

fn shader_source(body: &str) -> String {
    format!("{COMMON_SHADER}\n{body}")
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Quad {
    pub(super) bounds: [f32; 4],
    pub(super) args: [f32; 4],
    pub(super) params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Frame {
    target_time: [f32; 4],
    viewport: [f32; 4],
    camera: [f32; 4],
}

pub(crate) struct Effects {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    scratch: RefCell<Option<wgpu::Texture>>,
    water: Option<WaterRipples>,
    laser: Option<wgpu::RenderPipeline>,
    custom: Option<wgpu::RenderPipeline>,
    qgr: Option<QgrEffects>,
}

#[derive(Clone, Copy)]
pub(crate) enum Stage {
    Laser,
    Custom,
}

impl Effects {
    pub(crate) fn load(gpu: &GpuContext) -> Option<Self> {
        let preset = std::env::var_os("VERA20K_RESHADE").is_some_and(|value| value == "1");
        let custom = std::env::var_os("VERA20K_RESHADE_WGSL").filter(|value| !value.is_empty());
        let qgr = QgrEffects::requested();
        if !preset && custom.is_none() && !qgr {
            return None;
        }
        match Self::new(gpu, preset, custom.as_deref().map(Path::new), qgr) {
            Ok(effects) => Some(effects),
            Err(error) => {
                log::warn!("ReShade effects disabled: {error:#}");
                None
            }
        }
    }

    fn new(gpu: &GpuContext, preset: bool, custom: Option<&Path>, qgr: bool) -> Result<Self> {
        let device = gpu.device();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ReShade"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<Frame>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ReShade"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let vertex = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ReShade quad"),
            source: wgpu::ShaderSource::Wgsl(
                shader_source(include_str!("reshade_quad.wgsl")).into(),
            ),
        });
        let load = |source: &str, entry| {
            create_pipeline(
                device,
                gpu.surface_format(),
                &pipeline_layout,
                &vertex,
                source,
                entry,
            )
        };
        let water = preset
            .then(|| {
                WaterRipples::load(gpu, &layout, &vertex)
                    .inspect_err(|error| log::warn!("ReShade water ripples disabled: {error:#}"))
                    .ok()
            })
            .flatten();
        let laser = preset
            .then(|| {
                load(include_str!("reshade_preset.wgsl"), "BlitLaser")
                    .inspect(|_| log::info!("ReShade WGSL: loaded BlitLaser"))
                    .inspect_err(|error| log::warn!("ReShade WGSL BlitLaser: {error:#}"))
                    .ok()
            })
            .flatten();
        let custom = custom.and_then(|path| {
            std::fs::read_to_string(path)
                .context("read WGSL source")
                .and_then(|source| load(&source, "main"))
                .inspect(|_| log::info!("ReShade WGSL: loaded {} (main)", path.display()))
                .inspect_err(|error| log::warn!("ReShade WGSL: {}: {error:#}", path.display()))
                .ok()
        });
        let qgr = qgr
            .then(|| QgrEffects::load(gpu, &layout, &vertex))
            .flatten();
        ensure!(
            water.is_some() || laser.is_some() || custom.is_some() || qgr.is_some(),
            "no shader loaded"
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ReShade linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Ok(Self {
            layout,
            sampler,
            scratch: RefCell::new(None),
            water,
            laser,
            custom,
            qgr,
        })
    }

    pub(crate) fn water(&self) -> Option<&WaterRipples> {
        self.water.as_ref()
    }

    pub(crate) fn bloom_emission(&self, name: &str) -> Option<Emission> {
        self.qgr.as_ref()?.emission(name)
    }

    pub(crate) fn indexed_bloom_enabled(&self) -> bool {
        self.qgr.as_ref().is_some_and(QgrEffects::bloom_enabled)
    }

    pub(crate) fn encode_qgr(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        viewport: [u32; 4],
        camera: CameraUniform,
        seconds: f32,
        atlas: Option<&super::sprite_atlas::SpriteAtlas>,
        emitters: &[Emitter],
    ) {
        let Some(qgr) = &self.qgr else { return };
        if viewport[2] == 0 || viewport[3] == 0 {
            return;
        }
        let device = gpu.device();
        let scratch = self.scratch(device, target);
        let group = self.frame_group(device, &scratch, viewport, camera, seconds);
        qgr.encode(
            gpu, encoder, target, &scratch, &group, viewport, atlas, emitters,
        );
    }

    fn pipeline(&self, stage: Stage) -> Option<&wgpu::RenderPipeline> {
        match stage {
            Stage::Laser => self.laser.as_ref(),
            Stage::Custom => self.custom.as_ref(),
        }
    }

    pub(crate) fn enabled(&self, stage: Stage) -> bool {
        self.pipeline(stage).is_some()
    }

    pub(crate) fn encode(
        &self,
        stage: Stage,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        viewport: [u32; 4],
        camera: CameraUniform,
        seconds: f32,
        quads: &[Quad],
    ) {
        let [x, y, width, height] = viewport;
        if width == 0 || height == 0 || quads.is_empty() {
            return;
        }
        let Some(pipeline) = self.pipeline(stage) else {
            return;
        };
        let device = gpu.device();
        let scratch = self.scratch(device, target);
        let group = self.frame_group(device, &scratch, viewport, camera, seconds);
        let instances = quad_buffer(device, quads);
        encoder.copy_texture_to_texture(
            target.as_image_copy(),
            scratch.as_image_copy(),
            target.size(),
        );
        let output = target.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ReShade battlefield"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_scissor_rect(x, y, width, height);
        pass.set_bind_group(0, &group, &[]);
        pass.set_vertex_buffer(0, instances.slice(..));
        pass.draw(0..6, 0..quads.len() as u32);
    }

    fn scratch(&self, device: &wgpu::Device, target: &wgpu::Texture) -> wgpu::Texture {
        let extent = target.size();
        let mut scratch = self.scratch.borrow_mut();
        if scratch
            .as_ref()
            .is_none_or(|texture| texture.size() != extent || texture.format() != target.format())
        {
            *scratch = Some(device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ReShade color snapshot"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: target.format(),
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            }));
        }
        scratch.as_ref().expect("allocated for this extent").clone()
    }

    pub(super) fn frame_group(
        &self,
        device: &wgpu::Device,
        scratch: &wgpu::Texture,
        viewport: [u32; 4],
        camera: CameraUniform,
        seconds: f32,
    ) -> wgpu::BindGroup {
        let extent = scratch.size();
        let frame = Frame {
            target_time: [extent.width as f32, extent.height as f32, seconds, 0.0],
            viewport: viewport.map(|value| value as f32),
            camera: [camera.camera_pos[0], camera.camera_pos[1], camera.zoom, 0.0],
        };
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ReShade frame"),
            contents: bytemuck::bytes_of(&frame),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let input = scratch.create_view(&Default::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ReShade"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&input),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }
}

pub(super) fn quad_buffer(device: &wgpu::Device, quads: &[Quad]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("ReShade quads"),
        contents: bytemuck::cast_slice(quads),
        usage: wgpu::BufferUsages::VERTEX,
    })
}

pub(super) fn create_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    layout: &wgpu::PipelineLayout,
    vertex: &wgpu::ShaderModule,
    source: &str,
    entry: &str,
) -> Result<wgpu::RenderPipeline> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let fragment = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(entry),
        source: wgpu::ShaderSource::Wgsl(shader_source(source).into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some("main"),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Quad>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
            })],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &fragment,
            entry_point: Some(entry),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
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
    Ok(pipeline)
}

pub(super) fn pixel_corner(position: f32, camera: f32, zoom: f32) -> f32 {
    (position - camera + 0.5).floor() * zoom + if zoom == 1.0 { 0.0 } else { 0.015625 }
}

pub(crate) fn laser_quad(draw: LaserDraw, camera: CameraUniform) -> Option<Quad> {
    if draw.duration <= 0 || draw.age >= draw.duration {
        return None;
    }
    let project = |p: crate::sim::projectile::ProjectileCoord| {
        let (x, y) = crate::util::lepton::absolute_leptons_to_screen(p.x, p.y, p.z);
        [
            pixel_corner(x, camera.camera_pos[0], camera.zoom),
            pixel_corner(y, camera.camera_pos[1], camera.zoom),
        ]
    };
    let [x1, y1] = project(draw.from);
    let [x2, y2] = project(draw.to);
    if [x1, y1] == [x2, y2] {
        return None;
    }
    let radius = (draw.width as f32 + 5.0).clamp(6.0, 24.0) * camera.zoom;
    Some(Quad {
        bounds: [
            x1.min(x2) - radius,
            y1.min(y2) - radius,
            (x2 - x1).abs() + 2.0 * radius,
            (y2 - y1).abs() + 2.0 * radius,
        ],
        args: [x1, y1, x2, y2],
        params: [
            radius,
            (1.0 - draw.age as f32 / draw.duration as f32).clamp(0.0, 1.0),
            0.0,
            0.0,
        ],
    })
}

pub(crate) fn custom_quad(viewport: [u32; 4]) -> Quad {
    Quad {
        bounds: viewport.map(|value| value as f32),
        args: [0.0; 4],
        params: [0.0; 4],
    }
}

#[cfg(test)]
mod tests {
    use super::shader_source;

    #[test]
    fn wgsl_battlefield_entries_validate() {
        let guide = include_str!("../../docs/zh-CN/reshade-wgsl.md");
        let (_, sample) = guide.split_once("~~~wgsl").expect("WGSL example");
        let (sample, _) = sample.split_once("~~~").expect("end of WGSL example");
        for (body, entries) in [
            (include_str!("reshade_quad.wgsl"), &["main"][..]),
            (include_str!("reshade_preset.wgsl"), &["BlitLaser"][..]),
            (
                concat!(
                    include_str!("reshade_water_mask.wgsl"),
                    include_str!("reshade_water.wgsl")
                ),
                &["WaterRippleHorizontal", "WaterRippleVertical"][..],
            ),
            (
                include_str!("reshade_qgr.wgsl"),
                &[
                    "CloudMapMag",
                    "IndexedEmit",
                    "BloomHorizontal",
                    "BloomVertical",
                    "IndexedNeoBloom",
                ][..],
            ),
            (
                concat!(
                    include_str!("reshade_water_mask.wgsl"),
                    include_str!("reshade_qgr_water.wgsl")
                ),
                &["QgrWaterHorizontal", "QgrWaterVertical"][..],
            ),
            (sample, &["main"][..]),
        ] {
            let source = shader_source(body);
            let module = naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|error| panic!("{}: {error:#}", entries[0]));
            let actual: Vec<_> = module
                .entry_points
                .iter()
                .map(|entry| entry.name.as_str())
                .collect();
            assert_eq!(actual, entries);
        }
    }
}
