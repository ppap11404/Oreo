//! Native battlefield effects inspired by ReShade for Yuri's Revenge.
//! DXC compiles HLSL once at startup. wgpu validates and translates SPIR-V.

use std::cell::RefCell;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use super::batch::{CameraUniform, SpriteInstance};
use super::gpu::{GpuContext, block_on};
use super::laser::LaserDraw;
use crate::map::resolved_terrain::ResolvedTerrainGrid;
use crate::map::terrain::{TILE_HEIGHT, TILE_WIDTH};
use crate::rules::terrain_rules::LandType;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Quad {
    bounds: [f32; 4],
    args: [f32; 4],
    params: [f32; 4],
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
    water: Option<wgpu::RenderPipeline>,
    laser: Option<wgpu::RenderPipeline>,
    custom: Option<wgpu::RenderPipeline>,
}

#[derive(Clone, Copy)]
pub(crate) enum Stage {
    Water,
    Laser,
    Custom,
}

impl Effects {
    pub(crate) fn load(gpu: &GpuContext) -> Option<Self> {
        let preset = std::env::var_os("VERA20K_RESHADE").is_some_and(|value| value == "1");
        let custom = std::env::var_os("VERA20K_RESHADE_HLSL").filter(|value| !value.is_empty());
        if !preset && custom.is_none() {
            return None;
        }
        let compiler = std::env::var_os("VERA20K_DXC").unwrap_or_else(|| "dxc".into());
        match Self::new(
            gpu,
            Path::new(&compiler),
            preset,
            custom.as_deref().map(Path::new),
        ) {
            Ok(effects) => Some(effects),
            Err(error) => {
                log::warn!("ReShade effects disabled: {error:#}");
                None
            }
        }
    }

    fn new(gpu: &GpuContext, compiler: &Path, preset: bool, custom: Option<&Path>) -> Result<Self> {
        let stage_dir = tempfile::tempdir().context("create HLSL compilation directory")?;
        let dir = stage_dir.path();
        std::fs::write(
            dir.join("vera_reshade.hlsli"),
            include_str!("reshade.hlsli"),
        )?;
        let builtin = dir.join("preset.hlsl");
        if preset {
            std::fs::write(&builtin, include_str!("reshade_preset.hlsl"))?;
        }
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
            source: wgpu::ShaderSource::Wgsl(include_str!("reshade_quad.wgsl").into()),
        });
        let load =
            |source: &Path, entry| match compile(compiler, dir, source, entry).and_then(|code| {
                create_pipeline(
                    device,
                    gpu.surface_format(),
                    &pipeline_layout,
                    &vertex,
                    &code,
                    entry,
                )
            }) {
                Ok(pipeline) => {
                    log::info!("ReShade HLSL: loaded {} ({entry})", source.display());
                    Some(pipeline)
                }
                Err(error) => {
                    log::warn!("ReShade HLSL: {} ({entry}): {error:#}", source.display());
                    None
                }
            };
        let water = preset
            .then(|| load(&builtin, "ShowWaterDepthMap"))
            .flatten();
        let laser = preset.then(|| load(&builtin, "BlitLaser")).flatten();
        let custom = custom.and_then(|source| load(source, "main"));
        ensure!(
            water.is_some() || laser.is_some() || custom.is_some(),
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
        })
    }

    fn pipeline(&self, stage: Stage) -> Option<&wgpu::RenderPipeline> {
        match stage {
            Stage::Water => self.water.as_ref(),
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
        let extent = target.size();
        let device = gpu.device();
        let mut scratch = self.scratch.borrow_mut();
        if scratch
            .as_ref()
            .is_none_or(|texture| texture.size() != extent)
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
        let scratch = scratch.as_ref().expect("allocated for this extent");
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
        let instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ReShade quads"),
            contents: bytemuck::cast_slice(quads),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let input = scratch.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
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
        });
        encoder.copy_texture_to_texture(target.as_image_copy(), scratch.as_image_copy(), extent);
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
}

fn compile(compiler: &Path, dir: &Path, source: &Path, entry: &str) -> Result<Vec<u8>> {
    let artifact = dir.join(format!("{entry}.spv"));
    let mut command = Command::new(compiler);
    command
        .args([
            "-spirv",
            "-fspv-target-env=vulkan1.1",
            "-T",
            "ps_6_0",
            "-E",
            entry,
            "-I",
        ])
        .arg(dir)
        .arg("-Fo")
        .arg(&artifact)
        .arg(source);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = command
        .output()
        .with_context(|| format!("start {}", compiler.display()))?;
    ensure!(
        output.status.success(),
        "DXC returned {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let code = std::fs::read(artifact)?;
    ensure!(
        code.len() >= 20
            && code.len().is_multiple_of(4)
            && code.starts_with(&[0x03, 0x02, 0x23, 0x07]),
        "DXC output is not SPIR-V"
    );
    Ok(code)
}

fn create_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    layout: &wgpu::PipelineLayout,
    vertex: &wgpu::ShaderModule,
    code: &[u8],
    entry: &str,
) -> Result<wgpu::RenderPipeline> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let fragment = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(entry),
        source: wgpu::util::make_spirv(code),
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

fn pixel_corner(position: f32, camera: f32, zoom: f32) -> f32 {
    (position - camera + 0.5).floor() * zoom + if zoom == 1.0 { 0.0 } else { 0.015625 }
}

fn is_water(terrain: &ResolvedTerrainGrid, rx: u16, ry: u16) -> bool {
    terrain
        .cell(rx, ry)
        .is_some_and(|cell| cell.land_type == LandType::Water.as_index())
}

pub(crate) fn water_quads(
    terrain: &ResolvedTerrainGrid,
    tiles: &[SpriteInstance],
    walk: &[u32],
    camera: CameraUniform,
) -> Vec<Quad> {
    tiles
        .iter()
        .zip(walk)
        .filter_map(|(tile, &key)| {
            let rx = key as u16;
            let ry = ((key >> 16) as u16).checked_sub(rx)?;
            if tile.size != [TILE_WIDTH, TILE_HEIGHT] || !is_water(terrain, rx, ry) {
                return None;
            }
            // Estimate shore distance from the live terrain's nearest land along
            // the tile axes. Map boundaries count as shore.
            let distance = (1..=4)
                .find(|&step| {
                    ![
                        (rx.checked_sub(step), Some(ry)),
                        (rx.checked_add(step), Some(ry)),
                        (Some(rx), ry.checked_sub(step)),
                        (Some(rx), ry.checked_add(step)),
                    ]
                    .into_iter()
                    .all(|(x, y)| x.zip(y).is_some_and(|(x, y)| is_water(terrain, x, y)))
                })
                .unwrap_or(5);
            let [x, y] = tile.position;
            let [camera_x, camera_y] = camera.camera_pos;
            Some(Quad {
                bounds: [
                    pixel_corner(x, camera_x, camera.zoom),
                    pixel_corner(y, camera_y, camera.zoom),
                    TILE_WIDTH * camera.zoom,
                    TILE_HEIGHT * camera.zoom,
                ],
                args: [0.0; 4],
                params: [f32::from(distance - 1) * 0.25, 0.0, 0.0, 0.0],
            })
        })
        .collect()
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
