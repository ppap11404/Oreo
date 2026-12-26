//! Synchronous offline Studio probes. Created only for an explicitly
//! requested frame. No change to the actual scene or its attachment usage.
//! In particular, lighting targets remain sample-only outside the passes
//! producing them. A probe samples mip 0 to a private COPY_SRC texture.
use super::batch::{self, BatchRenderer, SpriteInstance};
use super::tactical_draw_plan::RenderZPolicy;
use super::tactical_shader;
use wgpu::util::DeviceExt;

pub(crate) fn target(
    device: &wgpu::Device,
    size: wgpu::Extent3d,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Studio private observation"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn color(view: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            store: wgpu::StoreOp::Store,
        },
    })
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod lights;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) use lights::{beam_response, building_receivers, project_normals, sample, water};

// ID is a small index, never a truncated stable handle. The same atlas page,
// vertex shader, reprojection and coverage test are used for the visible sprite
// mask. This is a diagnostic replay against the *final* world depth. An admitted
// writing body may equal that depth. Unlike it, ordinary read-only sprites
// still need to be strictly nearer. No writes ever touch the world's Z buffer.
pub(crate) struct Piece<'a> {
    pub index: u32,
    pub owner: u32,
    pub voxel: bool,
    pub shadow: bool,
    pub body: bool,
    pub z: RenderZPolicy,
    pub instances: &'a wgpu::Buffer,
    pub source: &'a wgpu::BindGroup,
    pub material: &'a wgpu::BindGroup,
}

fn ids(
    device: &wgpu::Device,
    batch: &BatchRenderer,
    key: &wgpu::BindGroupLayout,
    voxel: bool,
) -> [wgpu::RenderPipeline; 3] {
    let (mut shader, texture, material) = if voxel {
        (
            tactical_shader::world_source(batch::VOXEL_SPRITE_SHADER),
            batch.unit_atlas_bind_group_layout(),
            batch.voxel_palette_bind_group_layout(),
        )
    } else {
        (
            tactical_shader::sprite_source(batch::ZSPRITE_SHADER),
            batch.texture_bind_group_layout(),
            batch.zshape_bind_group_layout(),
        )
    };
    let source = if voxel {
        include_str!("visual_probe/voxel.wgsl")
    } else {
        include_str!("visual_probe/shp.wgsl")
    };
    shader.push('\n');
    shader.push_str(source);
    shader.push('\n');
    shader.push_str(include_str!("visual_probe/owner.wgsl"));
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Studio visual owner"),
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Studio sprite masks"),
        bind_group_layouts: &[
            Some(batch.camera_bind_group_layout()),
            Some(texture),
            Some(material),
            Some(key),
        ],
        immediate_size: 0,
    });
    use wgpu::CompareFunction::{Always, Less, LessEqual};
    [Always, Less, LessEqual].map(|cmp| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Studio source replay"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<SpriteInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &batch::SPRITE_INSTANCE_ATTRIBUTES,
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if cmp == Always {
                    "owner_free"
                } else {
                    "owner_at_z"
                }),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::R32Uint,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(cmp),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    })
}

pub(crate) fn ownership(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    batch: &BatchRenderer,
    depth: &wgpu::TextureView,
    viewport: [u32; 4],
    pieces: &[Piece<'_>],
) -> [wgpu::Texture; 3] {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Studio owner key"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(16),
            },
            count: None,
        }],
    });
    let n = pieces.iter().map(|p| p.owner).max().unwrap_or(0);
    let stride = device.limits().min_uniform_buffer_offset_alignment.max(16);
    let mut keys = vec![0u32; (n as usize + 1) * (stride / 4) as usize];
    for id in 1..=n {
        keys[(id * (stride / 4)) as usize] = id;
    }
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Studio owner keys"),
        contents: bytemuck::cast_slice(&keys),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Studio sprite owner index"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer,
                offset: 0,
                size: wgpu::BufferSize::new(16),
            }),
        }],
    });
    let sets = [false, true].map(|voxel| {
        pieces
            .iter()
            .any(|p| p.voxel == voxel)
            .then(|| ids(device, batch, &layout, voxel))
    });
    let [x, y, w, h] = viewport;
    // Repeating the non-shadow pass for bodies alone lets the caller
    // distinguish the animation in front from the unit it covers. The
    // display's depth test stays in effect in all three passes.
    [(false, false), (false, true), (true, false)].map(|(shadow, body_only)| {
        let out = target(device, depth.texture().size(), wgpu::TextureFormat::R32Uint);
        let view = out.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Studio diagnostic sprite coverage"),
            color_attachments: &[color(&view)],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: None,
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_scissor_rect(x, y, w, h);
        for p in pieces
            .iter()
            .filter(|p| p.shadow == shadow && (!body_only || p.body))
        {
            let pipeline = match p.z {
                RenderZPolicy::None => 0,
                RenderZPolicy::ReadOnly => 1,
                _ => 2,
            };
            pass.set_pipeline(&sets[usize::from(p.voxel)].as_ref().unwrap()[pipeline]);
            pass.set_bind_group(0, batch.camera_bind_group(), &[]);
            pass.set_bind_group(1, p.source, &[]);
            pass.set_bind_group(2, p.material, &[]);
            pass.set_bind_group(3, &binding, &[p.owner * stride]);
            pass.set_vertex_buffer(0, p.instances.slice(..));
            pass.draw(0..6, p.index..p.index + 1);
        }
        drop(pass);
        out
    })
}
