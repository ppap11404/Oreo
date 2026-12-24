//! Headless checks of the production Batch upload, TerrainDrawRenderer snapshot,
//! piece edit, and shared camera/instance ABI. Synthetic native leaf goldens are
//! produced by tools/terrain_draw_oracle/leaf.py, not by the Rust implementation.

use super::batch::{BatchRenderer, CameraUniform, SpriteInstance};
use crate::render::gpu::block_on;
use std::time::Duration;
use wgpu::util::DeviceExt;

pub(crate) struct Gpu {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
}

/// Shared production-draw timing interval. Query resources are reused; asset,
/// upload and attachment setup stay outside the measured encoder callback.
pub(crate) struct GpuFrameTimer {
    queries: [wgpu::QuerySet; 2],
    resolved: wgpu::Buffer,
    mapped: wgpu::Buffer,
    marker: wgpu::ComputePipeline,
    marker_bind_group: wgpu::BindGroup,
}

impl GpuFrameTimer {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        // Real dispatches make both pass-boundary samples observable on Metal.
        // The prior encoder-only interval failed its monotonicity check on M4.
        // Upstream27.0.4 documents empty-encoder sampling pitfalls:
        // https://github.com/gfx-rs/wgpu/blob/v27.0.4/wgpu-hal/src/metal/command.rs#L46-L59
        let shader = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Timestamp boundary dispatch"),
            source: wgpu::ShaderSource::Wgsl("@group(0) @binding(0) var<storage, read_write> counter: u32; @compute @workgroup_size(1) fn main() { counter += 1u; }".into()),
        });
        let marker = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("Timestamp boundary dispatch"),
                layout: None,
                module: &shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Timestamp marker storage"),
            size: 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let marker_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Timestamp marker storage"),
            layout: &marker.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        Self {
            queries: std::array::from_fn(|_| {
                gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("Production draw interval"),
                    ty: wgpu::QueryType::Timestamp,
                    count: 1,
                })
            }),
            resolved: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Production timestamp resolve"),
                size: 512,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            mapped: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Production timestamp map"),
                size: 16,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            marker,
            marker_bind_group,
        }
    }

    fn mark(&self, encoder: &mut wgpu::CommandEncoder, index: u32) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("Production timing boundary"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &self.queries[index as usize],
                // Use one end sample per set, resolved separately. The prior
                // two-slot interval returned a zero second sample on M4.
                // The interval includes the final one-workgroup marker.
                beginning_of_pass_write_index: None,
                end_of_pass_write_index: Some(0),
            }),
        });
        pass.set_pipeline(&self.marker);
        pass.set_bind_group(0, &self.marker_bind_group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    /// CPU includes encoder construction/commands, excluding final submit/wait.
    /// GPU includes callback commands/intermediate submits and the final marker.
    pub(crate) fn measure<T>(
        &self,
        gpu: &Gpu,
        encode: impl FnOnce(&mut wgpu::CommandEncoder) -> T,
    ) -> (T, f64, f64) {
        let begin = std::time::Instant::now();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        self.mark(&mut encoder, 0);
        let result = encode(&mut encoder);
        self.mark(&mut encoder, 1);
        let cpu_ms = begin.elapsed().as_secs_f64() * 1000.0;
        let submission = gpu.queue.submit([encoder.finish()]);
        // Resolve only after the producer has completed. Immediate resolve in
        // the producer command buffer yielded a zero final sample on this M4.
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(Duration::from_secs(60)),
            })
            .unwrap();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for (index, queries) in self.queries.iter().enumerate() {
            let offset = index as u64 * wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT;
            encoder.resolve_query_set(queries, 0..1, &self.resolved, offset);
            encoder.copy_buffer_to_buffer(
                &self.resolved,
                offset,
                &self.mapped,
                index as u64 * 8,
                8,
            );
        }
        let submission = gpu.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        self.mapped
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(Duration::from_secs(60)),
            })
            .unwrap();
        rx.recv().unwrap().unwrap();
        let data = self
            .mapped
            .slice(..)
            .get_mapped_range()
            .expect("map the GPU timestamp buffer");
        let first = u64::from_le_bytes(data[0..8].try_into().unwrap());
        let last = u64::from_le_bytes(data[8..16].try_into().unwrap());
        assert!(
            last > first,
            "GPU interval timestamps: first={first}, last={last}"
        );
        let gpu_ms = (last - first) as f64 * gpu.queue.get_timestamp_period() as f64 / 1_000_000.0;
        drop(data);
        self.mapped.unmap();
        (result, cpu_ms, gpu_ms)
    }
}

impl Gpu {
    pub(crate) fn new() -> Self {
        Self::with_features(wgpu::Features::empty())
    }
    pub(crate) fn with_features(features: wgpu::Features) -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            // Use the production owner's standard WGPU_BACKEND override so
            // the same native readbacks can exercise Windows DX12 explicitly.
            backends: wgpu::Backends::PRIMARY.with_env(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = block_on(instance.request_adapter(&Default::default()))
            .expect("explicit GPU check needs an adapter");
        eprintln!("Terrain production owner GPU: {:?}", adapter.get_info());
        assert!(
            adapter.features().contains(features),
            "required explicit GPU probe features unavailable"
        );
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            ..Default::default()
        }))
        .unwrap();
        Self { device, queue }
    }
    pub(crate) fn target(&self, size: [u32; 2], format: wgpu::TextureFormat) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Terrain production owner test attachment"),
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: if format == wgpu::TextureFormat::Bgra8UnormSrgb {
                &[wgpu::TextureFormat::Bgra8Unorm]
            } else if format == wgpu::TextureFormat::Rgba8UnormSrgb {
                &[wgpu::TextureFormat::Rgba8Unorm]
            } else {
                &[]
            },
        })
    }
    /// Read back one rectangle of an unsigned-integer texture (e.g. palette
    /// indices) through `textureLoad`; atlas textures have no COPY_SRC.
    pub(crate) fn read_uint_texels(
        &self,
        view: &wgpu::TextureView,
        origin: [u32; 2],
        size: [u32; 2],
    ) -> Vec<u8> {
        self.load_texels(view, origin, size, "texture_2d<u32>", "")
            .as_chunks::<4>()
            .0
            .iter()
            .map(|texel| texel[0] as u8)
            .collect()
    }
    /// Read back one rectangle of a float texture as the values `textureLoad`
    /// returns (linear for sRGB formats).
    pub(crate) fn read_float_texels(
        &self,
        view: &wgpu::TextureView,
        origin: [u32; 2],
        size: [u32; 2],
    ) -> Vec<[f32; 4]> {
        self.load_texels(view, origin, size, "texture_2d<f32>", "bitcast<vec4<u32>>")
            .as_chunks::<4>()
            .0
            .iter()
            .map(|texel| std::array::from_fn(|channel| f32::from_bits(texel[channel])))
            .collect()
    }
    /// Each texel's four `textureLoad` channels, as `words` converts them.
    fn load_texels(
        &self,
        view: &wgpu::TextureView,
        origin: [u32; 2],
        size: [u32; 2],
        texture: &str,
        words: &str,
    ) -> Vec<u32> {
        let ([x, y], [width, height]) = (origin, size);
        let source = format!(
            "@group(0) @binding(0) var t:{texture}; @group(0) @binding(1) var<storage,read_write> output:array<vec4<u32>>; @compute @workgroup_size(8,8) fn main(@builtin(global_invocation_id) p:vec3<u32>) {{ if p.x<{width}u && p.y<{height}u {{ output[p.y*{width}u+p.x]={words}(textureLoad(t,vec2<i32>(i32(p.x+{x}u),i32(p.y+{y}u)),0)); }} }}"
        );
        let shader = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("texel readback"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
        let pipeline = self
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: &shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
        let out = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(width * height * 16),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: out.size(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: out.as_entire_binding(),
                },
            ],
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&out, 0, &read, 0, out.size());
        self.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        read.slice(..)
            .map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        rx.recv().unwrap().unwrap();
        let data = read
            .slice(..)
            .get_mapped_range()
            .expect("map the GPU timestamp buffer");
        data.as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word))
            .collect()
    }

    pub(crate) fn read(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) -> (wgpu::Buffer, u32) {
        let pitch = (texture.width() * 4).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Terrain exact attachment readback"),
            size: u64::from(pitch * texture.height()),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: if texture.format().is_depth_stencil_format() {
                    wgpu::TextureAspect::DepthOnly
                } else {
                    wgpu::TextureAspect::All
                },
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(texture.height()),
                },
            },
            texture.size(),
        );
        (buffer, pitch)
    }
    pub(crate) fn finish(
        &self,
        encoder: wgpu::CommandEncoder,
        reads: &[(wgpu::Buffer, u32)],
        size: [u32; 2],
    ) -> Vec<Vec<u8>> {
        let submission = self.queue.submit([encoder.finish()]);
        let receivers = reads
            .iter()
            .map(|(buffer, _)| {
                let (tx, rx) = std::sync::mpsc::channel();
                buffer
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, move |result| {
                        tx.send(result).unwrap();
                    });
                rx
            })
            .collect::<Vec<_>>();
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(Duration::from_secs(60)),
            })
            .unwrap();
        receivers
            .into_iter()
            .for_each(|rx| rx.recv().unwrap().unwrap());
        reads
            .iter()
            .map(|(buffer, pitch)| {
                let data = buffer
                    .slice(..)
                    .get_mapped_range()
                    .expect("map the readback buffer");
                let bytes = data
                    .chunks_exact(*pitch as usize)
                    .flat_map(|row| row[..size[0] as usize * 4].iter().copied())
                    .collect();
                drop(data);
                buffer.unmap();
                bytes
            })
            .collect()
    }
}
pub(crate) fn extent(size: [u32; 2]) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size[0],
        height: size[1],
        depth_or_array_layers: 1,
    }
}
pub(crate) fn camera(size: [u32; 2]) -> CameraUniform {
    CameraUniform {
        screen_size: size.map(|v| v as f32),
        camera_pos: [0.0; 2],
        zoom: 1.0,
        world_origin_y: -100.0,
        world_height: 1000.0,
        _pad: 0.0,
        native_z_origin_y: 0.0,
        native_z_pan: 0.0,
    }
}
pub(crate) fn encoded(word: u16, format: wgpu::TextureFormat) -> [u8; 4] {
    let p = super::native_surface_format::ACTIVE_RETAIL_RGB565_PRESENTATION;
    let mut rgba = [
        p.five_bit[(word >> 11) as usize],
        p.six_bit[((word >> 5) & 63) as usize],
        p.five_bit[(word & 31) as usize],
        255,
    ];
    if matches!(
        format,
        wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Bgra8Unorm
    ) {
        rgba.swap(0, 2);
    }
    rgba
}
pub(crate) fn clear(
    encoder: &mut wgpu::CommandEncoder,
    color: &wgpu::TextureView,
    depth: &wgpu::TextureView,
    old: u16,
    color_load: wgpu::LoadOp<wgpu::Color>,
) {
    let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Prepare original leaf destinations"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: color_load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(super::native_z::stored_depth(old)),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
}

pub(crate) fn sprite(position: [f32; 2], size: [f32; 2], z_adjust: f32) -> SpriteInstance {
    SpriteInstance {
        position,
        size,
        uv_size: [1.0; 2],
        tint: [1.0; 3],
        alpha: 1.0,
        z_adjust,
        palette_light: super::palette_light::PaletteLight::plain(1, 1000),
        ..Default::default()
    }
}

/// Prepare arbitrary native destination Z words, without passing through any
/// renderer admission logic under test. This shader only writes fixture data.
pub(crate) fn seed_depth_grid(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    depth: &wgpu::TextureView,
    words: &[u16],
    width: u32,
) {
    let values = words
        .iter()
        .map(|&word| crate::render::native_z::stored_depth(word))
        .collect::<Vec<_>>();
    let buffer = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Original destination Z words"),
            contents: bytemuck::cast_slice(&values),
            usage: wgpu::BufferUsages::STORAGE,
        });
    let shader = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Original destination depth fixture upload"),
        source: wgpu::ShaderSource::Wgsl(format!(
            "@group(0) @binding(0) var<storage,read> words:array<f32>; @vertex fn vs(@builtin(vertex_index) i:u32)->@builtin(position) vec4f {{ let p=array<vec2f,3>(vec2f(-1.,-1.),vec2f(3.,-1.),vec2f(-1.,3.)); return vec4f(p[i],0.,1.); }} @fragment fn fs(@builtin(position) p:vec4f)->@builtin(frag_depth) f32 {{ return words[(u32(p.y)*{width}u+u32(p.x))%arrayLength(&words)]; }}"
        ).into()),
    });
    let pipeline = gpu
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Original destination depth fixture upload"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                targets: &[],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
    let binding = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Original destination depth fixture upload"),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&pipeline);
    pass.set_bind_group(0, &binding, &[]);
    pass.draw(0..3, 0..1);
}

/// Physical PIPS2/PALETTE bytes and native centered calls, not native screen
/// goldens: LoadPipAssets5F76B0 ->709AEF/70A0B5..1D9 ->CC_Draw_Shape4AED70.
/// The readback protects the shared resource upload/UV/origin/transparency and
/// production status pipeline; gameplay count/flash admission is tested by app.
#[test]
#[ignore = "requires GPU and physical retail assets; actual PIPS2 centered resource/status draw"]
fn retail_pips2_centered_strip_preserves_native_frames_palette_and_scissor() {
    use crate::assets::{
        asset_manager::{AssetManager, MediaArchiveMode},
        pal_file::Palette,
        shp_file::ShpFile,
    };
    use crate::render::{batch::InstanceBufferPool, selection_overlay::CenteredShapeStrip};

    let root = std::env::var("RA2_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            crate::util::config::GameConfig::load()
                .unwrap()
                .paths
                .ra2_dir
        });
    let assets = AssetManager::new(&root, MediaArchiveMode::STOCK_DIGITAL).unwrap();
    let shp = ShpFile::from_bytes(&assets.get("pips2.shp").unwrap()).unwrap();
    let palette = Palette::from_bytes(&assets.get("palette.pal").unwrap()).unwrap();
    assert_eq!((shp.width, shp.height, shp.frames.len()), (8, 15, 19));
    for frame in &shp.frames[..6] {
        assert_eq!(
            (
                frame.frame_x,
                frame.frame_y,
                frame.frame_width,
                frame.frame_height
            ),
            (1, 4, 4, 4),
        );
    }
    // Physical raw indices distinguish transparent empty slots from black
    // outlines, and native flash3 from idle-overload4. No house tint applies.
    assert_eq!(&shp.frames[0].pixels[5..7], &[0, 0]);
    assert_eq!(&shp.frames[3].pixels[5..7], &[0x81, 0x84]);
    assert_eq!(&shp.frames[4].pixels[5..7], &[0xe5, 0xe8]);
    let gpu = Gpu::new();
    let size = [40, 24];
    for format in [
        wgpu::TextureFormat::Bgra8UnormSrgb,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    ] {
        let batch = BatchRenderer::new_with_device(&gpu.device, &gpu.queue, format);
        batch.write_camera(&gpu.queue, camera(size));
        let strip = CenteredShapeStrip::from_assets_on_device(
            &gpu.device,
            &gpu.queue,
            &batch,
            &assets,
            crate::render::interface_picture::PictureSizes::None,
            "pips2.shp",
            "palette.pal",
        )
        .expect("physical PIPS2 uses the production centered-strip owner");
        assert_eq!((strip.texture().width, strip.texture().height), (91, 14));
        // Base/extra pip frames and all three former cargo variants share one
        // texture. Native nonbuilding points advance(+4,0); origin(1,4) minus
        // integer canvas half(4,7) makes the first stored top-left(5,5).
        let frames = [0, 1, 3, 4, 0, 2, 5];
        let mut instances: Vec<_> = frames
            .iter()
            .enumerate()
            .map(|(slot, &frame)| {
                let instance = strip
                    .instance(frame, (8.0 + slot as f32 * 4.0, 8.0), 0.0004)
                    .unwrap();
                assert_eq!(instance.position, [5.0 + slot as f32 * 4.0, 5.0]);
                assert_eq!(instance.size, [4.0, 4.0]);
                instance
            })
            .collect();
        let tail = strip.instance(18, (8.0, 20.0), 0.0004).unwrap();
        assert_eq!(tail.position, [6.0, 15.0]);
        assert_eq!(tail.size, [4.0, 9.0]);
        assert!(strip.instance(19, (8.0, 20.0), 0.0004).is_none());
        instances.push(tail);
        let mut pool = InstanceBufferPool::new();
        pool.upload_on_device(&gpu.device, &gpu.queue, "scale_pips", &instances);
        let (buffer, count) = pool.get("scale_pips").unwrap();
        assert_eq!(count, 8);
        let color = gpu.target(size, format);
        let cv = color.create_view(&Default::default());
        let depth = gpu.target(size, wgpu::TextureFormat::Depth32Float);
        let dv = depth.create_view(&Default::default());
        for clip in [[0, 0, 40, 24], [6, 6, 24, 2]] {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            clear(
                &mut encoder,
                &cv,
                &dv,
                65535,
                wgpu::LoadOp::Clear(wgpu::Color::GREEN),
            );
            {
                // The production status path is named no_depth but uses its
                // real LessEqual/write attachment. Keep its camera and shader.
                let mut pass = crate::app::presentation::sidebar_render::begin_main_load_pass(
                    &mut encoder,
                    &cv,
                    &dv,
                );
                pass.set_scissor_rect(clip[0], clip[1], clip[2], clip[3]);
                batch.draw_with_buffer_no_depth(&mut pass, strip.texture(), buffer, count);
            }
            let read = gpu.read(&mut encoder, &color);
            let output = gpu.finish(encoder, &[read], size).remove(0);
            let mut expected = vec![[0, 255, 0, 255]; (size[0] * size[1]) as usize];
            // The oracle is physical source indices at original call positions,
            // independent of the atlas packing and returned instance UVs.
            for (frame, left, top) in frames
                .iter()
                .enumerate()
                .map(|(slot, &frame)| (frame, 5 + slot as u32 * 4, 5))
                .chain(std::iter::once((18, 6, 15)))
            {
                let source = &shp.frames[frame];
                for y in 0..u32::from(source.frame_height) {
                    for x in 0..u32::from(source.frame_width) {
                        let (dx, dy) = (left + x, top + y);
                        let index = source.pixels[(y * u32::from(source.frame_width) + x) as usize];
                        if index == 0
                            || dx < clip[0]
                            || dy < clip[1]
                            || dx >= clip[0] + clip[2]
                            || dy >= clip[1] + clip[3]
                        {
                            continue;
                        }
                        let c = palette.color(index);
                        expected[(dy * size[0] + dx) as usize] = [c.r, c.g, c.b, 255];
                    }
                }
            }
            for (pixel, actual) in output.as_chunks::<4>().0.iter().enumerate() {
                let actual = if format == wgpu::TextureFormat::Bgra8UnormSrgb {
                    [actual[2], actual[1], actual[0], actual[3]]
                } else {
                    *actual
                };
                assert_eq!(
                    actual,
                    expected[pixel],
                    "{format:?} scissor{clip:?},pixel({},{})",
                    pixel % size[0] as usize,
                    pixel / size[0] as usize,
                );
            }
        }
    }
}

/// A frame's instance uploads are copies recorded ahead of its passes, out of
/// staging chunks the pool reuses once a submission has copied out of them.
#[test]
#[ignore = "requires a GPU; draws instances the pool's recorded uploads wrote"]
fn recorded_uploads_reach_the_passes_after_them_frame_after_frame() {
    use crate::render::batch::InstanceBufferPool;
    let gpu = Gpu::new();
    let size = [16, 4];
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let batch = BatchRenderer::new_with_device(&gpu.device, &gpu.queue, format);
    batch.write_camera(&gpu.queue, camera(size));
    let atlas =
        batch.create_texture_on_device(&gpu.device, &gpu.queue, &[255; 4], 1, 1, Some(&[1]));
    let color = gpu.target(size, format);
    let cv = color.create_view(&Default::default());
    let depth = gpu.target(size, wgpu::TextureFormat::Depth32Float);
    let dv = depth.create_view(&Default::default());
    let mut pool = InstanceBufferPool::new();
    // The left half; the right half from more instances than the pool's first
    // buffer holds; the left half again, from a reused chunk.
    for (left, count) in [(0, 1), (8, 65), (0, 1)] {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let instance = sprite([left as f32, 0.0], [8.0, 4.0], 0.0);
        pool.record_uploads(&gpu.device, &mut encoder)
            .upload("recorded", &vec![instance; count]);
        clear(
            &mut encoder,
            &cv,
            &dv,
            65535,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
        );
        {
            let mut pass = crate::app::presentation::sidebar_render::begin_main_load_pass(
                &mut encoder,
                &cv,
                &dv,
            );
            let (buffer, drawn) = pool.get("recorded").unwrap();
            assert_eq!(drawn, count as u32);
            batch.draw_with_buffer_no_depth(&mut pass, &atlas, buffer, drawn);
        }
        let read = gpu.read(&mut encoder, &color);
        let output = gpu.finish(encoder, &[read], size).remove(0);
        let painted: Vec<bool> = output.as_chunks::<4>().0[..16]
            .iter()
            .map(|pixel| *pixel != [0, 0, 0, 255])
            .collect();
        let expected: Vec<bool> = (0..16).map(|x| (left..left + 8).contains(&x)).collect();
        assert_eq!(painted, expected, "instances drawn from x {left}");
    }
}
