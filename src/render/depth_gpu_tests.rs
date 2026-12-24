//! Offscreen regression coverage for the actual tactical depth shaders.
//!
//! These tests upload production `SpriteInstance`/`CameraUniform` data and
//! execute the checked-in WGSL. They do not replace shader math with a CPU
//! implementation. Synthetic texels isolate depth admission, transparent holes,
//! BUILDNGZ seed handling, indexed VXL palettes, and tint preservation. A stock
//! cliff case also exercises the production asset decoder and terrain instance
//! builder. These are Rust regressions, not gamemd pixel-parity goldens.
//! Pipeline setup is a minimal offscreen harness, so production draw-list
//! routing still needs its own tests/comparison.
//!
//! Run explicitly on a machine with a wgpu adapter:
//! `cargo test -p vera20k --lib render::depth_gpu_tests:: -- --ignored`

use std::mem::size_of;
use std::time::Duration;

use wgpu::util::DeviceExt;

use super::batch::{CameraUniform, SpriteInstance};
use super::draw_state::DrawState;
use super::frame_readback::PendingTextureReadback;
use super::gpu::block_on;
use super::native_z::ZGradient;

const SIDE: u32 = 8;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[derive(Clone, Copy, Debug)]
enum Shader {
    Batch,
    Terrain,
    SpriteRead,
    SpriteWrite,
    Voxel,
}

impl Shader {
    fn source(self) -> String {
        use super::tactical_shader::{sprite_source, world_source};
        match self {
            Self::Batch => sprite_source(include_str!("batch_shader.wgsl")),
            Self::Terrain => world_source(include_str!("zdepth_shader.wgsl")),
            Self::SpriteRead | Self::SpriteWrite => {
                sprite_source(include_str!("zsprite_shader.wgsl"))
            }
            Self::Voxel => world_source(include_str!("sprite_voxel_shader.wgsl")),
        }
    }

    fn writes_depth(self) -> bool {
        matches!(self, Self::Terrain | Self::SpriteWrite)
    }
}

#[derive(Clone)]
struct Layer {
    shader: Shader,
    instance: SpriteInstance,
    rgba: Vec<u8>,
    z_bytes: Vec<u8>,
    source_size: [u32; 2],
    indices: Vec<u8>,
    /// The skip table's one slot for this layer (`render::zshape_skips`): a
    /// byte per frame row, read when `fx_params.w` is 1. Empty binds no rows.
    skip_rows: Vec<u8>,
    palette_override: Option<Vec<u8>>,
    vxl_surface: Option<(Vec<u8>, Vec<u8>)>,
    /// A palette-indexed SHP page: these palette rows take the colour binding
    /// in place of `rgba`, and the instance's `source_palette` picks the row.
    palette_rows: Option<Vec<u8>>,
}

impl Layer {
    fn solid(shader: Shader, rgba: [u8; 4], z_adjust: f32) -> Self {
        Self {
            shader,
            instance: SpriteInstance {
                position: [0.0, 0.0],
                size: [SIDE as f32; 2],
                uv_size: [1.0; 2],
                tint: [1.0; 3],
                alpha: 1.0,
                depth: 0.5,
                z_adjust,
                z_gradient: ZGradient::Flat as u32,
                ..Default::default()
            },
            rgba: rgba.repeat((SIDE * SIDE) as usize),
            z_bytes: vec![0; (SIDE * SIDE) as usize],
            source_size: [SIDE; 2],
            indices: vec![33; (SIDE * SIDE) as usize],
            skip_rows: Vec::new(),
            palette_override: None,
            vxl_surface: None,
            palette_rows: None,
        }
    }

    fn hole(&mut self, x: u32, y: u32) {
        let pixel = (y * self.source_size[0] + x) as usize;
        self.rgba[pixel * 4 + 3] = 0;
        self.indices[pixel] = 0;
    }
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Gpu {
    fn new() -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: None,
            ..Default::default()
        }))
        .expect("explicit GPU regression test requires a wgpu adapter");
        eprintln!("Depth shader test adapter: {:?}", adapter.get_info());
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("Depth shader regression device"),
            ..Default::default()
        }))
        .expect("request offscreen test device");
        Self { device, queue }
    }

    fn texture(
        &self,
        format: wgpu::TextureFormat,
        bytes: &[u8],
        size: [u32; 2],
    ) -> wgpu::TextureView {
        self.device
            .create_texture_with_data(
                &self.queue,
                &wgpu::TextureDescriptor {
                    label: Some("Depth test source"),
                    size: extent(size),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                bytes,
            )
            .create_view(&Default::default())
    }

    fn render(&self, layers: &[Layer]) -> Vec<[u8; 4]> {
        self.render_sized(layers, [SIDE; 2])
    }

    fn render_sized(&self, layers: &[Layer], size: [u32; 2]) -> Vec<[u8; 4]> {
        self.render_sized_zoom(layers, size, 1.0)
    }

    fn render_sized_zoom(&self, layers: &[Layer], size: [u32; 2], zoom: f32) -> Vec<[u8; 4]> {
        let camera = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Depth test camera"),
                contents: bytemuck::bytes_of(&CameraUniform {
                    screen_size: [size[0] as f32, size[1] as f32],
                    camera_pos: [0.0; 2],
                    zoom,
                    world_origin_y: -100.0,
                    world_height: 256.0,
                    _pad: 0.0,

                    native_z_origin_y: 0.0,
                    native_z_pan: 0.0,
                }),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let (neutral_a, neutral_a_uniform) =
            super::shroud_buffer::neutral_gpu_source(&self.device, &self.queue);
        let sampler = self
            .device
            .create_sampler(&wgpu::SamplerDescriptor::default());
        let color = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Depth test output"),
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Depth test shared Z"),
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            ..color_descriptor(size)
        });
        let color_view = color.create_view(&Default::default());
        let depth_view = depth.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());

        for (index, layer) in layers.iter().enumerate() {
            let module = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("Production tactical shader under test"),
                    source: wgpu::ShaderSource::Wgsl(layer.shader.source().into()),
                });
            let pipeline = self
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("Offscreen tactical shader harness"),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some(if matches!(layer.shader, Shader::Batch) {
                            "vs_depth"
                        } else {
                            "vs_main"
                        }),
                        buffers: &[Some(wgpu::VertexBufferLayout {
                            array_stride: size_of::<SpriteInstance>() as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &crate::render::batch::SPRITE_INSTANCE_ATTRIBUTES,
                        })],
                        compilation_options: Default::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some(if matches!(layer.shader, Shader::SpriteWrite) {
                            "fs_write"
                        } else {
                            "fs_main"
                        }),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: FORMAT,
                            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: Default::default(),
                    }),
                    primitive: Default::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(layer.shader.writes_depth()),
                        // TMP leaf 0x547CF0 admits equality. Ordinary SHP leaves
                        // 0x494B60/0x497FD0 and building leaves 0x4958D0/0x4990E0
                        // use strict less-than. This exercises those contracts,
                        // not production BatchRenderer's pipeline selection.
                        depth_compare: Some(if matches!(layer.shader, Shader::Terrain) {
                            wgpu::CompareFunction::LessEqual
                        } else {
                            wgpu::CompareFunction::Less
                        }),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                });
            let camera_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Depth test camera group"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: camera.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&neutral_a),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: neutral_a_uniform.as_entire_binding(),
                    },
                ],
            });
            let voxel = matches!(layer.shader, Shader::Voxel);
            let color_source = if voxel {
                self.texture(
                    wgpu::TextureFormat::R8Uint,
                    &layer.indices,
                    layer.source_size,
                )
            } else if let Some(rows) = &layer.palette_rows {
                self.texture(
                    wgpu::TextureFormat::Rgba8Unorm,
                    rows,
                    [256, (rows.len() / 1024) as u32],
                )
            } else {
                // Tile pages are encoded, like production's; RGBA pages are sRGB.
                self.texture(
                    if matches!(layer.shader, Shader::Terrain) {
                        wgpu::TextureFormat::Rgba8Unorm
                    } else {
                        wgpu::TextureFormat::Rgba8UnormSrgb
                    },
                    &layer.rgba,
                    layer.source_size,
                )
            };
            let z_source = self.texture(
                wgpu::TextureFormat::R8Unorm,
                &layer.z_bytes,
                layer.source_size,
            );
            // A voxel page's HD indices (`sprite_voxel_shader.wgsl`): none,
            // the 1x1 placeholder production binds where a page has no HD.
            let (voxel_hd, normals) = match &layer.vxl_surface {
                Some((hd, surface)) => (
                    self.texture(wgpu::TextureFormat::R8Uint, hd, layer.source_size.map(|n| n * 2)),
                    self.texture(wgpu::TextureFormat::R8Uint, surface, layer.source_size),
                ),
                None => {
                    let empty = self.texture(wgpu::TextureFormat::R8Uint, &[0], [1, 1]);
                    (empty.clone(), empty)
                }
            };
            let mut texture_entries = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&color_source),
            }];
            texture_entries.push(if voxel {
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&voxel_hd),
                }
            } else {
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                }
            });
            let settings = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("VXL test mode"),
                contents: bytemuck::cast_slice(&[u32::from(layer.vxl_surface.is_some()), 0, 0, 0]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            if voxel {
                texture_entries.push(wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&normals),
                });
                texture_entries.push(wgpu::BindGroupEntry {
                    binding: 3,
                    resource: settings.as_entire_binding(),
                });
            }
            if matches!(layer.shader, Shader::Terrain) {
                texture_entries.push(wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&z_source),
                });
            }
            // The actual indexed shader takes non-remap byte 33 from the
            // palette and byte 16 from house row 1. Row 0 is deliberately red.
            // Its declared sampler is unused by textureLoad, so the automatic
            // pipeline layout contains only the two live texture bindings.
            let mut palette_bytes = vec![0; 256 * 4];
            palette_bytes[33 * 4..34 * 4].copy_from_slice(&layer.rgba[..4]);
            if let Some(bytes) = &layer.palette_override {
                palette_bytes.clone_from(bytes);
            }
            let palette = self.texture(wgpu::TextureFormat::Rgba8Unorm, &palette_bytes, [256, 1]);
            let ramp_bytes = if layer.palette_override.is_some() {
                palette_bytes[16 * 4..32 * 4].repeat(2)
            } else {
                [RED.repeat(16), GREEN.repeat(16)].concat()
            };
            let house_ramp = self.texture(wgpu::TextureFormat::Rgba8Unorm, &ramp_bytes, [16, 2]);
            let voxel_palette_group = voxel.then(|| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Depth test indexed VXL palette and house ramp"),
                    layout: &pipeline.get_bind_group_layout(2),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&palette),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&house_ramp),
                        },
                    ],
                })
            });
            // TMP uses its packed depth plane; VXL already uploaded the indexed
            // source at binding 0. Do not manufacture an unused SHP plane from
            // Layer::solid's default dimensions for resized TMP fixtures.
            let index_source = matches!(
                layer.shader,
                Shader::Batch | Shader::SpriteRead | Shader::SpriteWrite
            )
            .then(|| {
                self.texture(
                    wgpu::TextureFormat::R8Uint,
                    &layer.indices,
                    layer.source_size,
                )
            });
            if let Some(index_source) = &index_source {
                texture_entries.push(wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(index_source),
                });
            }
            // The SHP blitters' page also binds a picture HD binding's house
            // layer and house ramps (`sprite_source.wgsl`): the placeholders an
            // ordinary page binds.
            let hd_placeholders = index_source.is_some().then(|| {
                (
                    self.texture(wgpu::TextureFormat::Rg8Unorm, &[0; 2], [1, 1]),
                    self.texture(wgpu::TextureFormat::Rgba8Unorm, &[0; 4], [1, 1]),
                )
            });
            if let Some((house, low_page)) = &hd_placeholders {
                texture_entries.push(wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(house),
                });
                texture_entries.push(wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(low_page),
                });
            }
            let texture_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Depth test source group"),
                layout: &pipeline.get_bind_group_layout(1),
                entries: &texture_entries,
            });
            let skip_table = self.texture(
                wgpu::TextureFormat::R8Uint,
                if layer.skip_rows.is_empty() {
                    &[0]
                } else {
                    &layer.skip_rows
                },
                [layer.skip_rows.len().max(1) as u32, 1],
            );
            let zshape_group = matches!(layer.shader, Shader::SpriteRead | Shader::SpriteWrite)
                .then(|| {
                    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("Depth test zshape group"),
                        layout: &pipeline.get_bind_group_layout(2),
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&z_source),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(&skip_table),
                            },
                        ],
                    })
                });
            let instances = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Production SpriteInstance bytes"),
                    contents: bytemuck::bytes_of(&layer.instance),
                    usage: wgpu::BufferUsages::VERTEX,
                });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Depth shader regression draw"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: if index == 0 {
                            wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: if index == 0 {
                            wgpu::LoadOp::Clear(super::native_z::STORED_DEPTH_CLEAR)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &camera_group, &[]);
            pass.set_bind_group(1, &texture_group, &[]);
            if let Some(group) = &zshape_group {
                pass.set_bind_group(2, group, &[]);
            }
            if let Some(group) = &voxel_palette_group {
                pass.set_bind_group(2, group, &[]);
            }
            pass.set_vertex_buffer(0, instances.slice(..));
            pass.draw(0..6, 0..1);
        }

        let readback = PendingTextureReadback::encode(
            &self.device,
            &mut encoder,
            &color,
            FORMAT,
            size[0],
            size[1],
        )
        .expect("encode offscreen readback");
        let submission = self.queue.submit([encoder.finish()]);
        readback
            .finish(&self.device, submission, Duration::from_secs(10))
            .expect("read actual GPU pixels")
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bgra| [bgra[2], bgra[1], bgra[0], bgra[3]])
            .collect()
    }
}

fn extent(size: [u32; 2]) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size[0],
        height: size[1],
        depth_or_array_layers: 1,
    }
}

fn color_descriptor(size: [u32; 2]) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: None,
        size: extent(size),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    }
}

#[test]
#[ignore = "requires a wgpu adapter; run explicitly"]
fn shaped_building_foot_clears_ground_but_respects_nearer_depth() {
    let gpu = Gpu::new();
    // Flat ground is one row nearer than the screen row. Column 1
    // instead holds a raised edge at the same depth as the last row.
    let mut ground = Layer::solid(Shader::Terrain, RED, -(SIDE as f32));
    let mut body = Layer::solid(Shader::SpriteWrite, BLUE, -2.0);
    body.instance.z_gradient = super::native_z::pack_building_z_gradient(true, true);
    for y in 0..SIDE {
        let start = (y * SIDE) as usize;
        ground.z_bytes[start..start + SIDE as usize].fill((SIDE - 1 - y) as u8);
        ground.z_bytes[start + 1] = 0;
        // Recess the base behind flat ground, except for a projecting
        // column whose original depth must still hide the foreground.
        body.z_bytes[start..start + SIDE as usize].fill(128 - 6);
        body.z_bytes[start + 2] = 128;
    }
    let base = gpu.render(&[ground.clone(), body.clone()]);
    let front = Layer::solid(Shader::SpriteRead, GREEN, -3.0);
    let scene = gpu.render(&[ground, body, front]);
    for y in 0..SIDE {
        let start = (y * SIDE) as usize;
        assert_eq!(base[start], BLUE, "foot at row {y}");
        assert_eq!(base[start + 1], if y == SIDE - 1 { BLUE } else { RED });
        assert_eq!(scene[start], if y == 0 { BLUE } else { GREEN });
        assert_eq!(scene[start + 2], if y == SIDE - 1 { GREEN } else { BLUE });
    }
}

#[test]
#[ignore = "requires a wgpu adapter; run explicitly"]
fn wide_building_depth_admits_foreground_sprites_above_its_footprint_edge() {
    use super::native_z::Z_GRADIENT_BUILDING_FOUNDATION_FLAG;

    let gpu = Gpu::new();
    let mut building = Layer::solid(Shader::SpriteWrite, BLUE, 0.0);
    building.instance.z_gradient = ZGradient::Vertical as u32;
    building.instance.zshape_origin = [4.0, 4.0];

    let front = Layer::solid(Shader::SpriteRead, RED, -6.0);
    let shadow = Layer::solid(Shader::SpriteRead, GREEN, -4.0);
    let control = gpu.render(&[building.clone(), front.clone()]);
    building.instance.z_gradient |= Z_GRADIENT_BUILDING_FOUNDATION_FLAG;
    building.instance.draw_state.fx_params[2] = shadow.instance.z_adjust;
    let foreground = gpu.render(&[building.clone(), front]);
    let shadowed = gpu.render(&[building, shadow]);

    for x in [0, 4, 7] {
        let row = SIDE as usize + x;
        assert_eq!(control[row], BLUE);
        assert_eq!(foreground[row], RED);
        assert_eq!(shadowed[row], BLUE);
    }
}

#[test]
#[ignore = "requires a wgpu adapter; run explicitly"]
fn depth_sprite_preserves_batch_tint_and_opacity() {
    let gpu = Gpu::new();
    let mut ordinary = Layer::solid(Shader::Batch, [120, 160, 200, 255], -8.0);
    ordinary.instance.tint = [0.5, 1.3, 0.75];
    ordinary.instance.alpha = 0.75;
    ordinary.instance.draw_state = DrawState {
        fx_params: [0.6, 0.0, 1.0, 0.0],
        ..Default::default()
    };
    let baseline = gpu.render(std::slice::from_ref(&ordinary));
    ordinary.shader = Shader::SpriteRead;
    let depth_read = gpu.render(std::slice::from_ref(&ordinary));
    ordinary.shader = Shader::SpriteWrite;
    let depth_write = gpu.render(std::slice::from_ref(&ordinary));
    for (index, expected) in baseline.iter().enumerate() {
        for actual in [depth_read[index], depth_write[index]] {
            for channel in 0..4 {
                assert!(
                    actual[channel].abs_diff(expected[channel]) <= 1,
                    "depth pipeline changed batch color/opacity at pixel {index}: {actual:?} != {expected:?}"
                );
            }
        }
    }
    // Ensure the test isn't vacuously comparing empty images.
    assert!(
        baseline
            .iter()
            .all(|pixel| pixel[0] > 10 && pixel[1] > 10 && pixel[2] > 10)
    );
}

#[test]
#[ignore = "requires a wgpu adapter; run explicitly"]
fn composite_rect_flag_uses_zshape_origin_without_view_clip() {
    use super::native_z::{
        DEFAULT_Z, Z_GRADIENT_COMPOSITE_RECT_FLAG, pack_voxel_z_gradient, pack_z_gradient,
        sprite_row_z,
    };

    let gpu = Gpu::new();
    let probe_y = 6u32;
    let probe_index = (probe_y * SIDE + 4) as usize;
    let z_composite = sprite_row_z(ZGradient::Vertical, 2, 20, 0, probe_y as i32 - 2);
    let z_padded = sprite_row_z(ZGradient::Vertical, 0, SIDE as i32, 0, probe_y as i32);
    assert!(z_composite + 1 < z_padded);
    let background = Layer::solid(Shader::Terrain, RED, (z_composite + 1 - DEFAULT_Z) as f32);

    let render_with_gradient = |z_gradient: u32| {
        let mut sprite = Layer::solid(Shader::SpriteRead, BLUE, 0.0);
        sprite.instance.z_gradient = z_gradient;
        sprite.instance.zshape_origin = [2.0, 20.0];
        sprite.instance.draw_state = DrawState {
            fx_params: [1.0, 0.0, 1.0, 5.0],
            ..Default::default()
        };
        gpu.render(&[background.clone(), sprite])[probe_index]
    };

    // Unclipped composite rect seeds from zshape_origin and ignores view height 5.
    assert_eq!(
        render_with_gradient(
            pack_z_gradient(ZGradient::Vertical, false) | Z_GRADIENT_COMPOSITE_RECT_FLAG
        ),
        BLUE
    );
    // Without the composite rect flag, zsprite_shader falls back to the padded quad.
    assert_eq!(
        render_with_gradient(pack_z_gradient(ZGradient::Vertical, false)),
        RED
    );
    // With the view-clip flag, fragments at y = 6 are clipped by view height 5.
    assert_eq!(
        render_with_gradient(pack_voxel_z_gradient(ZGradient::Vertical, false)),
        RED
    );
}

/// Offscreen consumer seam for app-layer tests of production lighting inputs.
/// Uses the ordinary terrain WGSL and real TMP pixels; no CPU color substitute.
pub(crate) fn render_terrain_lighting_probe(
    tile: &crate::map::theater::TileImage,
    instance: SpriteInstance,
) -> Vec<[u8; 4]> {
    let layer = Layer {
        shader: Shader::Terrain,
        instance,
        rgba: tile.rgba.clone(),
        z_bytes: tile.depth.clone(),
        source_size: [tile.width, tile.height],
        indices: Vec::new(),
        skip_rows: Vec::new(),
        vxl_surface: None,
        palette_override: None,
        palette_rows: None,
    };
    Gpu::new().render_sized(&[layer], [tile.width, tile.height])
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn vxl_surface_resolves_palette_colours_and_respects_normals() {
    let gpu = Gpu::new();
    let mut layer = Layer::solid(Shader::Voxel, RED, -24.0);
    let mut palette = vec![0; 1024];
    palette[132..136].copy_from_slice(&RED);
    palette[136..140].copy_from_slice(&BLUE);
    layer.palette_override = Some(palette);
    let native = gpu.render(&[layer.clone()]);
    assert_eq!(native[0], RED);
    let mut hd = vec![33; (SIDE * SIDE * 4) as usize];
    for pair in hd.chunks_exact_mut(2) {
        pair[1] = 34;
    }
    let normal = super::vxl_raster::pack_surface_normal;
    let lit = normal(glam::Vec3::new(-0.55, 0.78, 0.48));
    let dark = normal(glam::Vec3::new(0.7, -0.7, 0.1));
    let mut normals = vec![lit; (SIDE * SIDE) as usize];
    normals[(SIDE * SIDE / 2) as usize..].fill(dark);
    layer.vxl_surface = Some((hd, normals));
    let pixels = gpu.render(&[layer]);
    assert!(pixels[0][0] > 0 && pixels[0][2] > 0 && pixels[0][1] < 20, "{pixels:?}");
    assert!(pixels[0][0] > pixels[pixels.len() - 1][0]);
}
