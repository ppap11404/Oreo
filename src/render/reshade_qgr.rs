//! The two QGR stages that need resources beyond the battlefield color.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::batch::{CameraUniform, SpriteInstance};
use super::gpu::GpuContext;
use super::reshade::{Quad, Tuning, create_pipeline, custom_quad, pixel_corner, quad_buffer};
use super::sprite_atlas::SpriteAtlas;
use crate::rules::ini_parser::IniFile;

const BLOOM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[derive(Clone, Copy)]
pub(crate) struct Emission {
    strength: u8,
    filter: u8,
}

pub(crate) struct Emitter {
    page: usize,
    quad: Quad,
}

impl Emitter {
    pub(crate) fn new(
        page: usize,
        sprite: &SpriteInstance,
        camera: CameraUniform,
        emission: Emission,
    ) -> Self {
        let [x, y] = sprite.position;
        let [cx, cy] = camera.camera_pos;
        Self {
            page,
            quad: Quad {
                bounds: [
                    pixel_corner(x, cx, camera.zoom),
                    pixel_corner(y, cy, camera.zoom),
                    sprite.size[0] * camera.zoom,
                    sprite.size[1] * camera.zoom,
                ],
                args: [
                    sprite.uv_origin[0],
                    sprite.uv_origin[1],
                    sprite.uv_size[0],
                    sprite.uv_size[1],
                ],
                params: [emission.strength.into(), emission.filter.into(), 0.0, 0.0],
            },
        }
    }
}

struct Cloud {
    pipeline: wgpu::RenderPipeline,
    source: wgpu::BindGroup,
}

struct BloomTargets {
    extent: wgpu::Extent3d,
    extracted: wgpu::TextureView,
    horizontal: wgpu::TextureView,
}

struct Bloom {
    art: HashMap<String, Emission>,
    extract: wgpu::RenderPipeline,
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    targets: RefCell<Option<BloomTargets>>,
}

pub(super) struct QgrEffects {
    aux_layout: wgpu::BindGroupLayout,
    atlas_layout: wgpu::BindGroupLayout,
    repeat: wgpu::Sampler,
    cloud: Option<Cloud>,
    bloom: Option<Bloom>,
}

fn path_flag(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

impl QgrEffects {
    pub(super) fn requested() -> bool {
        Self::cloud_requested() || path_flag("VERA20K_QGR_BLOOM_ART").is_some()
    }

    pub(super) fn cloud_requested() -> bool {
        path_flag("VERA20K_QGR_CLOUD").is_some()
    }

    pub(super) fn load(
        gpu: &GpuContext,
        frame_layout: &wgpu::BindGroupLayout,
        vertex: &wgpu::ShaderModule,
        local_cloud: Option<&Path>,
    ) -> Option<Self> {
        let device = gpu.device();
        let texture_binding = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let aux_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("QGR effect texture"),
            entries: &[
                texture_binding(0, wgpu::TextureSampleType::Float { filterable: true }),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let atlas_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("QGR emission SHP index page"),
            entries: &[texture_binding(2, wgpu::TextureSampleType::Uint)],
        });
        let make_layout = |second: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("QGR battlefield effect"),
                bind_group_layouts: &[Some(frame_layout), Some(second)],
                immediate_size: 0,
            })
        };
        let aux_pipeline = make_layout(&aux_layout);
        let atlas_pipeline = make_layout(&atlas_layout);
        let pipeline = |layout: &wgpu::PipelineLayout, format, entry| {
            create_pipeline(
                device,
                format,
                layout,
                vertex,
                include_str!("reshade_qgr.wgsl"),
                entry,
            )
        };
        let mut effects = Self {
            aux_layout,
            atlas_layout,
            repeat: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("QGR repeat"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            cloud: None,
            bloom: None,
        };
        let cloud_override = path_flag("VERA20K_QGR_CLOUD");
        if let Some(path) = cloud_override.as_deref().or(local_cloud) {
            let load = || -> Result<Cloud> {
                let image = image::open(path)
                    .context("decode QGR cloud image")?
                    .into_rgba8();
                let size = wgpu::Extent3d {
                    width: image.width(),
                    height: image.height(),
                    depth_or_array_layers: 1,
                };
                let max = device.limits().max_texture_dimension_2d;
                anyhow::ensure!(
                    size.width != 0 && size.height != 0 && size.width <= max && size.height <= max,
                    "cloud image exceeds the texture limits"
                );
                let texture = texture(
                    device,
                    "QGR cloud map",
                    size,
                    wgpu::TextureFormat::Rgba8Unorm,
                    wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                );
                gpu.queue().write_texture(
                    texture.as_image_copy(),
                    &image,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(size.width * 4),
                        rows_per_image: Some(size.height),
                    },
                    size,
                );
                Ok(Cloud {
                    pipeline: pipeline(&aux_pipeline, gpu.surface_format(), "CloudMapMag")?,
                    source: effects.aux_group(device, &texture.create_view(&Default::default())),
                })
            };
            effects.cloud = loaded("CloudMapMag", path, load());
        }
        if let Some(path) = path_flag("VERA20K_QGR_BLOOM_ART") {
            let load = || -> Result<Bloom> {
                let art = IniFile::from_bytes(&std::fs::read(&path)?)?;
                let art: HashMap<_, _> = art
                    .section_names()
                    .into_iter()
                    .filter_map(|name| {
                        let section = art.section(name)?;
                        if !section.read_bool("FXLightEnable", false) {
                            return None;
                        }
                        let strength = section.read_int("FXLightMaskValue", 94).clamp(0, 255) as u8;
                        let filter =
                            section.read_int("FXLightMaskValueHigh", 0).clamp(0, 255) as u8;
                        (strength != 0)
                            .then(|| (name.to_ascii_uppercase(), Emission { strength, filter }))
                    })
                    .collect();
                log::info!("QGR IndexedNeoBloom: {} emissive ART sections", art.len());
                Ok(Bloom {
                    art,
                    extract: pipeline(&atlas_pipeline, BLOOM_FORMAT, "IndexedEmit")?,
                    horizontal: pipeline(&aux_pipeline, BLOOM_FORMAT, "BloomHorizontal")?,
                    vertical: pipeline(&aux_pipeline, BLOOM_FORMAT, "BloomVertical")?,
                    composite: pipeline(&aux_pipeline, gpu.surface_format(), "IndexedNeoBloom")?,
                    targets: RefCell::new(None),
                })
            };
            effects.bloom = loaded("IndexedNeoBloom", &path, load());
        }
        (effects.cloud.is_some() || effects.bloom.is_some()).then_some(effects)
    }

    pub(super) fn cloud_enabled(&self) -> bool {
        self.cloud.is_some()
    }

    pub(super) fn active(&self, tuning: Tuning) -> bool {
        (tuning.cloud > 0.0 && self.cloud_enabled()) || (tuning.bloom > 0.0 && self.bloom_enabled())
    }

    pub(super) fn bloom_enabled(&self) -> bool {
        self.bloom.is_some()
    }

    pub(super) fn emission(&self, name: &str) -> Option<Emission> {
        let art = &self.bloom.as_ref()?.art;
        if name.bytes().any(|byte| byte.is_ascii_lowercase()) {
            art.get(&name.to_ascii_uppercase()).copied()
        } else {
            art.get(name).copied()
        }
    }

    fn aux_group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("QGR effect texture"),
            layout: &self.aux_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.repeat),
                },
            ],
        })
    }

    pub(super) fn encode(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        scene: &wgpu::Texture,
        frame: &wgpu::BindGroup,
        viewport: [u32; 4],
        atlas: Option<&SpriteAtlas>,
        emitters: &[Emitter],
        tuning: Tuning,
    ) {
        let size = target.size();
        let device = gpu.device();
        let target_view = target.create_view(&Default::default());
        let mut quad = custom_quad(viewport);
        quad.params = [tuning.cloud, tuning.cloud_speed, tuning.bloom, 0.0];
        let battlefield = quad_buffer(device, &[quad]);
        if let Some(cloud) = self.cloud.as_ref().filter(|_| tuning.cloud > 0.0) {
            encoder.copy_texture_to_texture(target.as_image_copy(), scene.as_image_copy(), size);
            screen_pass(
                encoder,
                &target_view,
                wgpu::LoadOp::Load,
                &cloud.pipeline,
                frame,
                &cloud.source,
                &battlefield,
            );
        }
        let Some(bloom) = self.bloom.as_ref().filter(|_| tuning.bloom > 0.0) else { return };
        let half = wgpu::Extent3d {
            width: size.width.div_ceil(2),
            height: size.height.div_ceil(2),
            depth_or_array_layers: 1,
        };
        let mut targets = bloom.targets.borrow_mut();
        if targets
            .as_ref()
            .is_none_or(|targets| targets.extent != half)
        {
            let make = || {
                texture(
                    device,
                    "QGR half-resolution bloom",
                    half,
                    BLOOM_FORMAT,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                )
                .create_view(&Default::default())
            };
            *targets = Some(BloomTargets {
                extent: half,
                extracted: make(),
                horizontal: make(),
            });
        }
        let targets = targets.as_ref().expect("allocated for this extent");
        encoder.copy_texture_to_texture(target.as_image_copy(), scene.as_image_copy(), size);
        {
            let mut pass = color_pass(
                encoder,
                &targets.extracted,
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            );
            if let Some(atlas) = atlas
                && !emitters.is_empty()
            {
                let quads: Vec<_> = emitters.iter().map(|emitter| emitter.quad).collect();
                let instances = quad_buffer(device, &quads);
                let mut groups = HashMap::new();
                pass.set_pipeline(&bloom.extract);
                pass.set_bind_group(0, frame, &[]);
                pass.set_vertex_buffer(0, instances.slice(..));
                for (i, emitter) in emitters.iter().enumerate() {
                    let Some(page) = atlas.page(emitter.page) else {
                        continue;
                    };
                    let group = groups.entry(emitter.page).or_insert_with(|| {
                        device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("QGR indexed animation"),
                            layout: &self.atlas_layout,
                            entries: &[wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::TextureView(&page.texture.view),
                            }],
                        })
                    });
                    pass.set_bind_group(1, &*group, &[]);
                    pass.draw(0..6, i as u32..i as u32 + 1);
                }
            }
        }
        let extracted = self.aux_group(device, &targets.extracted);
        if !emitters.is_empty() {
            let whole = quad_buffer(device, &[custom_quad([0, 0, size.width, size.height])]);
            let horizontal = self.aux_group(device, &targets.horizontal);
            screen_pass(
                encoder,
                &targets.horizontal,
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                &bloom.horizontal,
                frame,
                &extracted,
                &whole,
            );
            screen_pass(
                encoder,
                &targets.extracted,
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                &bloom.vertical,
                frame,
                &horizontal,
                &whole,
            );
        }
        screen_pass(
            encoder,
            &target_view,
            wgpu::LoadOp::Load,
            &bloom.composite,
            frame,
            &extracted,
            &battlefield,
        );
    }
}

fn loaded<T>(name: &str, path: &Path, result: Result<T>) -> Option<T> {
    match result {
        Ok(effect) => {
            log::info!("QGR WGSL: loaded {name} ({})", path.display());
            Some(effect)
        }
        Err(error) => {
            log::warn!("QGR {name}: {}: {error:#}", path.display());
            None
        }
    }
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    size: wgpu::Extent3d,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

fn color_pass<'encoder>(
    encoder: &'encoder mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'encoder> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("QGR battlefield"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

fn screen_pass(
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    pipeline: &wgpu::RenderPipeline,
    frame: &wgpu::BindGroup,
    data: &wgpu::BindGroup,
    vertices: &wgpu::Buffer,
) {
    let mut pass = color_pass(encoder, target, load);
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, frame, &[]);
    pass.set_bind_group(1, data, &[]);
    pass.set_vertex_buffer(0, vertices.slice(..));
    pass.draw(0..6, 0..1);
}
