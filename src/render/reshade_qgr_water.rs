use std::path::Path;

use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use super::gpu::GpuContext;
use super::reshade::{compile, create_pipeline};
use crate::rules::ini_parser::IniFile;

pub(super) const INTERMEDIATE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

pub(super) struct QgrWater {
    pub(super) horizontal: wgpu::RenderPipeline,
    pub(super) vertical: wgpu::RenderPipeline,
    pub(super) assets: wgpu::BindGroup,
    pub(super) shore_reflection: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Preset {
    wave: [f32; 4],
    land: [f32; 4],
    deep: [f32; 4],
    spec: [f32; 4],
}

impl Preset {
    fn read(path: &Path, format: wgpu::TextureFormat) -> Result<Self> {
        let ini = IniFile::from_bytes(&std::fs::read(path)?)?;
        let section = ini
            .section("show_water_depth.fx")
            .context("missing [show_water_depth.fx] in QGR DefaultPreset.ini")?;
        let scalar = |key: &str, min: f32, max: f32| {
            let value = section.read_float(key, f32::NAN);
            ensure!(
                value.is_finite() && (min..=max).contains(&value),
                "invalid {key}"
            );
            Ok::<_, anyhow::Error>(value)
        };
        let rgb_gain = |key, gain| {
            let channels = section
                .read_list(key, 128)
                .with_context(|| format!("missing {key}"))?;
            ensure!(channels.len() == 3, "expected three channels in {key}");
            let mut color = [0.0; 4];
            for (channel, value) in color.iter_mut().zip(channels) {
                *channel = value.trim().parse::<f32>()?;
                ensure!((0.0..=1.0).contains(channel), "invalid {key}");
            }
            color[3] = gain;
            Ok::<_, anyhow::Error>(color)
        };
        let preset = Self {
            wave: [
                scalar("water_magnification", 0.001, 5.0)?,
                scalar("wave_speed_ratio", 1.0, 200_000.0)?,
                scalar("sigma", 0.001, 50.0)?,
                if format.is_srgb() { 1.0 } else { 0.0 },
            ],
            land: rgb_gain("land_color", scalar("maximum_land_coeff", 0.0, 1.0)?)?,
            deep: rgb_gain("deep_ocean_color", scalar("water_diffuse_coeff", 0.0, 5.0)?)?,
            spec: [
                scalar("water_reflection_coeff", 0.0, 5.0)?,
                scalar("water_spec_coeff", 0.0, 3.0)?,
                if super::shore_depth::enabled() { 1.0 } else { 0.0 },
                0.0,
            ],
        };
        log::info!(
            "QGR water preset: magnification={}, speed divisor={}, sigma={}, shallow={:?}, deep={:?}, specular={:?}",
            preset.wave[0],
            preset.wave[1],
            preset.wave[2],
            preset.land,
            preset.deep,
            preset.spec
        );
        Ok(preset)
    }
}

impl QgrWater {
    pub(super) fn load(
        gpu: &GpuContext,
        compiler: &Path,
        dir: &Path,
        root: &Path,
        frame: &wgpu::BindGroupLayout,
        mask: &wgpu::BindGroupLayout,
        vertex: &wgpu::ShaderModule,
    ) -> Result<Self> {
        let device = gpu.device();
        let format = gpu.surface_format();
        let mut preset = Preset::read(&root.join("DefaultPreset.ini"), format)?;
        let shore_reflection =
            std::env::var_os("VERA20K_QGR_SHORE_REFLECTION").is_some_and(|value| value == "1");
        if shore_reflection {
            preset.spec[3] = 0.58;
            log::info!("QGR water: blurred upper shore reflections enabled");
        }
        let textures = root.join("reshade-shaders").join("Textures");
        let normal = load_texture(gpu, &textures.join("4141-normal.jpg"), [512, 512])?;
        let sky = load_texture(gpu, &textures.join("sky.png"), [910, 348])?;
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("QGR water repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("QGR water preset"),
            contents: bytemuck::bytes_of(&preset),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("QGR water assets"),
            entries: &[
                texture(0),
                texture(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<Preset>() as u64),
                    },
                    count: None,
                },
            ],
        });
        let assets = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("QGR water textures and preset"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&normal),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&sky),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("QGR water passes"),
            bind_group_layouts: &[Some(frame), Some(mask), Some(&layout)],
            immediate_size: 0,
        });
        let source = dir.join("qgr_water.hlsl");
        std::fs::write(&source, include_str!("reshade_qgr_water.hlsl"))?;
        let load = |entry, target| {
            let code = compile(compiler, dir, &source, entry)?;
            create_pipeline(device, target, &pipeline_layout, vertex, &code, entry)
        };
        let horizontal = load("QgrWaterHorizontal", INTERMEDIATE_FORMAT)?;
        let vertical = load("QgrWaterVertical", format)?;
        log::info!("ReShade HLSL: loaded QgrWaterHorizontal and QgrWaterVertical");
        Ok(Self {
            horizontal,
            vertical,
            assets,
            shore_reflection,
        })
    }
}

fn load_texture(
    gpu: &GpuContext,
    path: &Path,
    [width, height]: [u32; 2],
) -> Result<wgpu::TextureView> {
    let image = image::open(path)
        .with_context(|| format!("decode QGR water texture {}", path.display()))?
        .into_rgba8();
    let image = if image.dimensions() == (width, height) {
        image
    } else {
        image::imageops::resize(&image, width, height, image::imageops::FilterType::Triangle)
    };
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: path.file_name().and_then(|name| name.to_str()),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        // QGR reads its normal and reflection map as encoded bytes.
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    gpu.queue().write_texture(
        texture.as_image_copy(),
        &image,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        size,
    );
    log::info!(
        "QGR water texture: {} ({}x{})",
        path.display(),
        width,
        height
    );
    Ok(texture.create_view(&Default::default()))
}
