//! Reuse the world blitters' projection, clip and Z calculation. A pose may
//! be shared, but each instance samples the light at its own screen pixels.
use crate::render::batch::{self, BatchRenderer, SpriteInstance};
use crate::render::tactical_draw_plan::RenderZPolicy;
use crate::render::tactical_shader;

pub(crate) struct SurfaceDraw<'a> {
    pub page: &'a wgpu::TextureView,
    pub buffer: &'a wgpu::Buffer,
    pub range: std::ops::Range<u32>,
    pub model: bool,
    pub z: RenderZPolicy,
}

pub(super) struct Surfaces {
    layout: wgpu::BindGroupLayout,
    voxel: [wgpu::RenderPipeline; 2],
    model: [wgpu::RenderPipeline; 3],
}

impl Surfaces {
    pub fn new(device: &wgpu::Device, batch: &BatchRenderer) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Surface normal page"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Visible surface normals"),
            bind_group_layouts: &[
                Some(batch.camera_bind_group_layout()),
                Some(&layout),
                Some(batch.zshape_bind_group_layout()),
            ],
            immediate_size: 0,
        });
        let shader = |source: String, sample: &str| {
            let source = format!("{source}\n{sample}\n{}", include_str!("surface.wgsl"));
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Surface projection"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        let voxel = shader(
            tactical_shader::world_source(batch::VOXEL_SPRITE_SHADER),
            r#"
            fn surface_rect(v: VertexOutput) -> vec2f { return v.rect_top_height; }
            fn normal_uv(v: VertexOutput) -> vec2f {
                if (v.fx_flags & 128u) != 0u && v.world_pos.y >= v.sinking_row { discard; }
                return v.atlas_uv;
            }
        "#,
        );
        let model = shader(
            tactical_shader::sprite_source(batch::ZSPRITE_SHADER),
            "fn surface_rect(v: VertexOutput) -> vec2f { return v.rect.yw; }
             fn normal_uv(v: VertexOutput) -> vec2f { return v.uv; }",
        );
        use wgpu::CompareFunction::{Always, Less, LessEqual};
        let pipeline = |module: &wgpu::ShaderModule, compare| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Visible surface normals"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<SpriteInstance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &batch::SPRITE_INSTANCE_ATTRIBUTES,
                    })],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(if compare == Always {
                        "fs_surface_free"
                    } else {
                        "fs_surface"
                    }),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Uint,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            voxel: [pipeline(&voxel, Always), pipeline(&voxel, Less)],
            model: [
                pipeline(&model, Always),
                pipeline(&model, Less),
                pipeline(&model, LessEqual),
            ],
            layout,
        }
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        batch: &BatchRenderer,
        target: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        [x, y, w, h]: [u32; 4],
        draws: &[SurfaceDraw<'_>],
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Visible VXL and GLB normals"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: None,
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_scissor_rect(x, y, w, h);
        pass.set_bind_group(0, batch.camera_bind_group(), &[]);
        pass.set_bind_group(2, batch.default_zshape_bind_group(), &[]);
        let mut groups = std::collections::HashMap::new();
        for draw in draws {
            let group = groups.entry(draw.page).or_insert_with(|| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Posed normals"),
                    layout: &self.layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(draw.page),
                    }],
                })
            });
            let pipeline = match (draw.model, draw.z) {
                (false, z) => &self.voxel[usize::from(z != RenderZPolicy::None)],
                (true, RenderZPolicy::None) => &self.model[0],
                (true, RenderZPolicy::ReadOnly) => &self.model[1],
                (true, _) => &self.model[2],
            };
            pass.set_pipeline(pipeline);
            pass.set_bind_group(1, &*group, &[]);
            pass.set_vertex_buffer(0, draw.buffer.slice(..));
            pass.draw(0..6, draw.range.clone());
        }
    }
}

#[cfg(all(test, tests_render_a_r))]
#[path = "normal_tests.rs"]
mod tests;
