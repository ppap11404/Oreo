//! Spatial antialiasing of the composed tactical rectangle. The original
//! color is copied to a tight texture so samples clamp at the battlefield edge.

use super::gpu::GpuContext;
use crate::ui::main_menu_dialogs::options::Antialiasing;

#[derive(Default)]
pub(crate) struct BattlefieldAa {
    prepared: Option<Prepared>,
    failed: Option<(wgpu::TextureFormat, Antialiasing)>,
}

struct Prepared {
    mode: Antialiasing,
    format: wgpu::TextureFormat,
    linear: wgpu::Sampler,
    finish: wgpu::RenderPipeline,
    smaa: Option<Smaa>,
    images: Option<Images>,
}

struct Smaa {
    edges: wgpu::RenderPipeline,
    weights: wgpu::RenderPipeline,
    point: wgpu::Sampler,
    area: wgpu::TextureView,
    search: wgpu::TextureView,
}

struct Images {
    source: wgpu::Texture,
    finish: wgpu::BindGroup,
    smaa: Option<SmaaImages>,
}

struct SmaaImages {
    edges: wgpu::TextureView,
    weights: wgpu::TextureView,
    edges_group: wgpu::BindGroup,
    weights_group: wgpu::BindGroup,
}

const INTERMEDIATE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl BattlefieldAa {
    pub(crate) fn encode(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        view: &wgpu::TextureView,
        rect: [u32; 4],
        mode: Antialiasing,
    ) {
        let [x, y, width, height] = rect;
        if mode == Antialiasing::Off || width == 0 || height == 0 {
            return;
        }
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let device = gpu.device();
        let format = target.format();
        if self
            .prepared
            .as_ref()
            .is_none_or(|p| p.format != format || p.mode != mode)
        {
            if self.failed == Some((format, mode)) {
                return;
            }
            let Some(prepared) = super::display_pipeline(device, "Antialiasing", || {
                Prepared::new(device, gpu.queue(), format, mode)
            }) else {
                self.failed = Some((format, mode));
                return;
            };
            self.prepared = Some(prepared);
        }
        let prepared = self.prepared.as_mut().unwrap();
        if prepared
            .images
            .as_ref()
            .is_none_or(|p| p.source.size() != size)
        {
            prepared.images = Some(prepared.make_images(device, size));
        }
        let images = prepared.images.as_ref().unwrap();
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x, y, z: 0 },
                ..target.as_image_copy()
            },
            images.source.as_image_copy(),
            size,
        );

        if let Some((smaa, images)) = prepared.smaa.as_ref().zip(images.smaa.as_ref()) {
            draw(
                encoder,
                &images.edges,
                &smaa.edges,
                &images.edges_group,
                None,
            );
            draw(
                encoder,
                &images.weights,
                &smaa.weights,
                &images.weights_group,
                None,
            );
        }
        draw(encoder, view, &prepared.finish, &images.finish, Some(rect));
    }
}

impl Prepared {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        mode: Antialiasing,
    ) -> anyhow::Result<Self> {
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let (finish, smaa) = match mode {
            Antialiasing::Off => unreachable!("off bypasses the antialiasing pass"),
            Antialiasing::Fxaa => (
                pipeline(device, "FXAA", &display_shader!("fxaa.wgsl"), format, 1),
                None,
            ),
            Antialiasing::Smaa1x => (
                pipeline(
                    device,
                    "SMAA blend",
                    &display_shader!("smaa_blend.wgsl"),
                    format,
                    2,
                ),
                Some(Smaa {
                    edges: pipeline(
                        device,
                        "SMAA edges",
                        &display_shader!("smaa_edges.wgsl"),
                        INTERMEDIATE,
                        1,
                    ),
                    weights: pipeline(
                        device,
                        "SMAA weights",
                        &display_shader!("smaa_weights.wgsl"),
                        INTERMEDIATE,
                        3,
                    ),
                    point: device.create_sampler(&Default::default()),
                    area: lookup(
                        device,
                        queue,
                        "SMAA area table",
                        include_bytes!("smaa/area.png"),
                    ),
                    search: lookup(
                        device,
                        queue,
                        "SMAA search table",
                        include_bytes!("smaa/search.png"),
                    ),
                }),
            ),
        };
        Ok(Self {
            mode,
            format,
            linear,
            finish,
            smaa,
            images: None,
        })
    }

    fn make_images(&self, device: &wgpu::Device, size: wgpu::Extent3d) -> Images {
        let source = texture(
            device,
            "Battlefield color for antialiasing",
            size,
            self.format,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let color = source.create_view(&Default::default());
        let smaa = self.smaa.as_ref().map(|smaa| {
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let edges = texture(device, "SMAA edges", size, INTERMEDIATE, usage)
                .create_view(&Default::default());
            let weights = texture(device, "SMAA weights", size, INTERMEDIATE, usage)
                .create_view(&Default::default());
            let edges_group = bind(device, &smaa.edges, &smaa.point, &[&color]);
            let weights_group = bind(
                device,
                &smaa.weights,
                &self.linear,
                &[&edges, &smaa.area, &smaa.search],
            );
            SmaaImages {
                edges,
                weights,
                edges_group,
                weights_group,
            }
        });
        let finish = if let Some(smaa) = &smaa {
            bind(device, &self.finish, &self.linear, &[&color, &smaa.weights])
        } else {
            bind(device, &self.finish, &self.linear, &[&color])
        };
        Images {
            source,
            finish,
            smaa,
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

fn lookup(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    bytes: &[u8],
) -> wgpu::TextureView {
    let data = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .expect("embedded SMAA lookup table is a PNG")
        .into_rgba8();
    let size = wgpu::Extent3d {
        width: data.width(),
        height: data.height(),
        depth_or_array_layers: 1,
    };
    let texture = texture(
        device,
        label,
        size,
        INTERMEDIATE,
        wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    queue.write_texture(
        texture.as_image_copy(),
        data.as_raw(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * 4),
            rows_per_image: None,
        },
        size,
    );
    texture.create_view(&Default::default())
}

fn bind(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    sampler: &wgpu::Sampler,
    textures: &[&wgpu::TextureView],
) -> wgpu::BindGroup {
    let entries: Vec<_> = std::iter::once(wgpu::BindingResource::Sampler(sampler))
        .chain(
            textures
                .iter()
                .map(|view| wgpu::BindingResource::TextureView(view)),
        )
        .enumerate()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: binding as u32,
            resource,
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    })
}

fn pipeline(
    device: &wgpu::Device,
    label: &str,
    source: &str,
    format: wgpu::TextureFormat,
    texture_count: u32,
) -> wgpu::RenderPipeline {
    // Keep the host's complete binding contract even if an edited shader
    // optimizes a texture away. Reject incompatible additions at creation.
    let entries: Vec<_> = (0..=texture_count)
        .map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: if binding == 0 {
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)
            } else {
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                }
            },
            count: None,
        })
        .collect();
    let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&group)],
        immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertexMain"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragmentMain"),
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
    })
}

fn draw(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
    destination: Option<[u32; 4]>,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Battlefield antialiasing"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: if destination.is_some() {
                    wgpu::LoadOp::Load
                } else {
                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                },
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    if let Some([x, y, width, height]) = destination {
        pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0.0, 1.0);
        pass.set_scissor_rect(x, y, width, height);
    }
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(all(test, tests_render_a_r))]
#[path = "antialiasing_tests.rs"]
mod tests;

#[cfg(all(test, tests_render_a_r))]
#[test]
#[ignore = "requires a wgpu adapter; run explicitly"]
fn desktop_aa_pipelines_validate() {
    let gpu = GpuContext::new_offscreen((80, 64), wgpu::Backends::PRIMARY).unwrap();
    for mode in [Antialiasing::Fxaa, Antialiasing::Smaa1x] {
        let device = gpu.device();
        let prepared = super::display_pipeline(device, "Antialiasing", || {
            Prepared::new(device, gpu.queue(), gpu.surface_format(), mode)
        });
        let mut prepared = prepared.unwrap();
        let size = wgpu::Extent3d { width: 80, height: 64, depth_or_array_layers: 1 };
        let _images = prepared.make_images(device, size);
        if mode == Antialiasing::Fxaa {
            let shader = include_str!("../../RenderFilters/Core/fxaa.wgsl");
            let (vertex, _) = shader.split_once("@fragment").unwrap();
            let edited = format!("{vertex}@fragment fn fragmentMain(input: VertexOutput) -> @location(0) vec4f {{ return vec4f(input.uv, 0., 1.); }}");
            let result = super::display_pipeline(device, "Edited FXAA", || {
                prepared.finish = pipeline(device, "Edited FXAA", &edited, gpu.surface_format(), 1);
                Ok(prepared.make_images(device, size))
            });
            assert!(result.is_some());
        }
    }
}
