//! An exact texel-load round trip on targets with no COPY_SRC usage.
//! Render passes, unlike storage buffers, work on downlevel desktop devices.
use super::{BatchRenderer, DeviceExt, color, target};
use crate::render::{
    live_light::LivePlane,
    reshade_qgr::{SurfaceDraw, surfaces::Surfaces},
};

const QUAD: &str = r#"
@vertex
fn quad(@builtin(vertex_index) i:u32) -> @builtin(position) vec4f {
    var v = array<vec2f,3>(vec2f(-1.,-1.),vec2f(3.,-1.),vec2f(-1.,3.));
    return vec4f(v[i],0.,1.);
}
"#;

fn project(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    source: &str,
    format: wgpu::TextureFormat,
    size: wgpu::Extent3d,
    [x, y, w, h]: [u32; 4],
    groups: &[(&wgpu::BindGroupLayout, &wgpu::BindGroup)],
) -> wgpu::Texture {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Studio lighting sample"),
        source: wgpu::ShaderSource::Wgsl(format!("{QUAD}\n{source}").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Studio lighting input"),
        bind_group_layouts: &groups.iter().map(|(l, _)| Some(*l)).collect::<Vec<_>>(),
        immediate_size: 0,
    });
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Studio lighting projection"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("quad"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("probe"),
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
    let out = target(device, size, format);
    let view = out.create_view(&Default::default());
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Studio private view"),
        color_attachments: &[color(&view)],
        ..Default::default()
    });
    pass.set_scissor_rect(x, y, w, h);
    pass.set_pipeline(&pipe);
    for (i, &(_, b)) in groups.iter().enumerate() {
        pass.set_bind_group(i as u32, b, &[]);
    }
    pass.draw(0..3, 0..1);
    drop(pass);
    out
}

pub(crate) fn sample(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
) -> wgpu::Texture {
    let size = view.texture().size();
    let format = view.texture().format();
    let (sample_type, src) = if format == wgpu::TextureFormat::Rgba8Uint {
        (
            wgpu::TextureSampleType::Uint,
            r#"
        @group(0) @binding(0) var t: texture_2d<u32>;
        @fragment fn probe(@builtin(position) p:vec4f) -> @location(0) vec4u {
            return textureLoad(t,vec2i(p.xy),0);
        }"#,
        )
    } else {
        (
            wgpu::TextureSampleType::Float { filterable: false },
            r#"
        @group(0) @binding(0) var t: texture_2d<f32>;
        @fragment fn probe(@builtin(position) p:vec4f) -> @location(0) vec4f {
            return textureLoad(t,vec2i(p.xy),0);
        }"#,
        )
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Studio sampled layer"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    let source = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Studio lighting layer input"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(view),
        }],
    });
    project(
        device,
        encoder,
        src,
        format,
        size,
        [0, 0, size.width, size.height],
        &[(&layout, &source)],
    )
}

pub(crate) fn project_normals(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    batch: &BatchRenderer,
    depth: &wgpu::TextureView,
    viewport: [u32; 4],
    draws: &[SurfaceDraw<'_>],
) -> wgpu::Texture {
    let raw = target(
        device,
        depth.texture().size(),
        wgpu::TextureFormat::Rgba8Uint,
    );
    let view = raw.create_view(&Default::default());
    Surfaces::new(device, batch).encode(device, encoder, batch, &view, depth, viewport, draws);
    raw
}

fn camera_group(
    device: &wgpu::Device,
    batch: &BatchRenderer,
) -> (wgpu::BindGroupLayout, wgpu::BindGroup) {
    let camera = batch.camera_uniform();
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Studio receiver camera"),
        contents: bytemuck::cast_slice(&[
            camera.camera_pos[0],
            camera.camera_pos[1],
            camera.zoom,
            0.0,
        ]),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Studio receiver camera"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(16),
            },
            count: None,
        }],
    });
    let view = device.create_bind_group(&wgpu::BindGroupDescriptor {
        layout: &layout,
        label: Some("Studio receiver camera"),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    });
    (layout, view)
}

pub(crate) fn building_receivers(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    batch: &BatchRenderer,
    live: &LivePlane,
    size: wgpu::Extent3d,
    viewport: [u32; 4],
) -> wgpu::Texture {
    let (layout, view) = camera_group(device, batch);
    let mut source = include_str!("../building_receiver.wgsl").replace("@group(3)", "@group(1)");
    source.push_str(
        r#"
        @group(0) @binding(0) var<uniform> camera: vec4f;
        @fragment fn probe(@builtin(position) pixel:vec4f) -> @location(0) vec4f {
            let offset = select(0.015625, 0.0, camera.z == 1.0);
            let world = camera.xy + (pixel.xy - vec2f(offset)) / camera.z;
            let rec=receiver(world);
            if dot(rec.xyz,rec.xyz) < 0.5 { discard; }
            // Alpha is an approximate 4-unit height band, not the terrain Z.
            return vec4f(rec.xyz*0.5+0.5, clamp(1.+floor(rec.w/4.),1.,255.)/255.);
        }"#,
    );
    project(
        device,
        encoder,
        &source,
        wgpu::TextureFormat::Rgba8Unorm,
        size,
        viewport,
        &[(&layout, &view), (&live.layout, &live.data.group)],
    )
}

/// Sample a private mask when the display does not need water. Never bind a
/// diagnostic mask into the scene or seed the normal water cache with it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn water(
    gpu: &crate::render::gpu::GpuContext,
    encoder: &mut wgpu::CommandEncoder,
    size: wgpu::Extent3d,
    viewport: [u32; 4],
    batch: &BatchRenderer,
    atlas: &crate::render::tile_atlas::TileAtlas,
    tiles: (&wgpu::Buffer, u32),
    threshold: f32,
) -> Option<wgpu::Texture> {
    let mut mask = crate::render::reshade_water::WaterMask::new(gpu);
    mask.encode(
        gpu.device(),
        encoder,
        size,
        viewport,
        batch,
        atlas,
        tiles,
        0,
        0,
        threshold,
    )?;
    Some(sample(gpu.device(), encoder, mask.visual_mask()?))
}

/// Evaluate the game's line light model at the current surface. The layer
/// captures incident RGB before scene tint, overall bloom, visibility and
/// display transfer. It is independent of the beam sprite's screen halo.
pub(crate) fn beam_response(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    batch: &BatchRenderer,
    live: &LivePlane,
    beams: &wgpu::TextureView,
    viewport: [u32; 4],
) -> wgpu::Texture {
    let (camera_layout, camera) = camera_group(device, batch);
    let entry = |binding, sample_type| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Studio 3D beam diagnostics"),
        entries: &[
            entry(2, wgpu::TextureSampleType::Uint),
            entry(3, wgpu::TextureSampleType::Float { filterable: false }),
        ],
    });
    let normals = &live.data.normals;
    let input = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Studio 3D beam inputs"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(normals),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(beams),
            },
        ],
    });
    let mut source = include_str!("../building_receiver.wgsl").replace("@group(3)", "@group(2)");
    source.push_str(include_str!("../beam_illumination.wgsl"));
    source.push_str(
        r#"
struct StudioFrame { camera: vec4f };
@group(0) @binding(0) var<uniform> frame: StudioFrame;

@fragment fn probe(@builtin(position) pixel:vec4f) -> @location(0) vec4f {
    let bin=beam_bin(pixel.xy);
    if bin.y==0u { discard; }
    let surface=textureLoad(surface_codes,vec2i(pixel.xy),0);
    var n=surface_normal(surface.r);
    var height=(f32(surface.g | (surface.b << 8u)) - 32768.) / .8660254;
    if surface.r==0u {
        let offset=select(0.015625,0.,frame.camera.z==1.);
        let rec=receiver(frame.camera.xy + (pixel.xy-vec2f(offset))/frame.camera.z);
        n=rec.xyz;
        height=rec.w;
    }
    if dot(n,n)<=0.5 { discard; }
    let power=beam_light(bin,pixel.xy,height,n);
    if all(power<=vec3f(0.)) { discard; }
    return vec4f(power,1.);
}"#,
    );
    project(
        device,
        encoder,
        &source,
        wgpu::TextureFormat::Rgba16Float,
        normals.texture().size(),
        viewport,
        &[
            (&camera_layout, &camera),
            (&layout, &input),
            (&live.layout, &live.data.group),
        ],
    )
}
