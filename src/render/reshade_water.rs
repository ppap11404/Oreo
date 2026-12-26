use std::path::Path;

use anyhow::Result;

use super::batch::{BatchRenderer, CameraUniform, SpriteInstance};
use super::draw_state::{FX_TERRAIN_WATER, FX_TERRAIN_WATER_EDGES};
use super::gpu::GpuContext;
use super::reshade::{Effects, FilterUniforms, create_pipeline, custom_quad, pixel_corner, quad_buffer};
use super::reshade_qgr_water::{INTERMEDIATE_FORMAT, QgrWater};
use super::tile_atlas::TileAtlas;

pub(crate) struct WaterRipples {
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
    qgr_assets: Option<wgpu::BindGroup>,
    shore_reflection: bool,
    mixed_water: bool,
    intermediate: Option<wgpu::Texture>,
}

pub(crate) struct WaterMask {
    layout: wgpu::BindGroupLayout,
    dry: wgpu::BindGroup,
    targets: Option<WaterMaskTargets>,
}

struct WaterMaskTargets {
    mask: wgpu::TextureView,
    mask_depth: wgpu::TextureView,
    mask_group: wgpu::BindGroup,
    mask_inputs: Option<MaskInputs>,
}

#[derive(PartialEq)]
struct MaskInputs {
    camera: CameraUniform,
    bounds: [u32; 4],
    tile_generation: u64,
    shroud_generation: u64,
    camera_group: wgpu::BindGroup,
    atlas: wgpu::BindGroup,
    hd_generation: u64,
    threshold: f32,
}

impl WaterMask {
    pub(super) fn new(gpu: &GpuContext) -> Self {
        let device = gpu.device();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Terrain water mask binding"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        // The empty binding covers frames that do not draw the terrain mask.
        let dry = target_texture(
            device, wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, "Dry terrain mask",
            wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::TEXTURE_BINDING,
        ).create_view(&Default::default());
        let dry = mask_group(device, &layout, &dry);
        Self {
            layout,
            dry,
            targets: None,
        }
    }

    pub(super) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// Call only if this draw actually produced a mask.
    pub(crate) fn visual_mask(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().map(|t| &t.mask)
    }

    pub(super) fn dry(&self) -> &wgpu::BindGroup {
        &self.dry
    }

    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        extent: wgpu::Extent3d,
        bounds: [u32; 4],
        batch: &BatchRenderer,
        atlas: &TileAtlas,
        terrain: (&wgpu::Buffer, u32),
        tile_generation: u64,
        shroud_generation: u64,
        threshold: f32,
    ) -> Option<wgpu::BindGroup> {
        let material = atlas.water_mask_group.as_ref()?;
        let slot = &mut self.targets;
        if slot.as_ref().is_none_or(|targets| targets.mask.texture().size() != extent) {
            *slot = Some(WaterMaskTargets::new(device, extent, &self.layout));
        }
        let targets = slot.as_mut().expect("water targets match the composition");
        let camera = batch.camera_uniform();
        let mask_inputs = MaskInputs {
            camera,
            bounds,
            tile_generation,
            shroud_generation,
            camera_group: batch.camera_bind_group().clone(),
            atlas: atlas.zdepth_bind_group.clone(),
            hd_generation: atlas.hd_generation(),
            threshold,
        };
        let [x, y, width, height] = bounds;
        if targets.mask_inputs.as_ref() != Some(&mask_inputs) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Terrain water mask"),
                color_attachments: &[Some(color_attachment(
                    &targets.mask,
                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                ))],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.mask_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(super::native_z::STORED_DEPTH_CLEAR),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_scissor_rect(x, y, width, height);
            batch.draw_water_mask(
                device,
                &mut pass,
                &atlas.zdepth_bind_group,
                material,
                terrain.0,
                terrain.1,
                threshold,
            );
            targets.mask_inputs = Some(mask_inputs);
        }
        Some(targets.mask_group.clone())
    }
}

impl WaterRipples {
    pub(super) fn load(
        gpu: &GpuContext,
        frame_layout: &wgpu::BindGroupLayout,
        mask_layout: &wgpu::BindGroupLayout,
        vertex: &wgpu::ShaderModule,
        files: &super::filter_sources::ShaderFiles,
        local_assets: Option<&Path>,
    ) -> Result<Self> {
        let device = gpu.device();
        let format = gpu.surface_format();
        let mixed_water = std::env::var_os("VERA20K_RESHADE_MIXED_WATER").is_none_or(|value| value != "0");
        let override_root = std::env::var_os("VERA20K_QGR_WATER").filter(|path| !path.is_empty());
        if let Some(root) = override_root.as_deref().map(Path::new).or(local_assets) {
            match QgrWater::load(gpu, root, frame_layout, mask_layout, vertex, files) {
                Ok(qgr) => {
                    return Ok(Self {
                        horizontal: qgr.horizontal,
                        vertical: qgr.vertical,
                        qgr_assets: Some(qgr.assets),
                        shore_reflection: qgr.shore_reflection,
                        mixed_water,
                        intermediate: None,
                    });
                }
                Err(error) => {
                    log::warn!("QGR water unavailable, trying standard water ripples: {error:#}");
                }
            }
        }
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Water ripples layout"),
            bind_group_layouts: &[Some(frame_layout), Some(mask_layout)],
            immediate_size: 0,
        });
        let source = files.join(&["reshade_water_mask.wgsl", "reshade_water.wgsl"])?;
        let load = |entry| {
            create_pipeline(device, format, &layout, vertex, &source, entry)
        };
        let horizontal = load("WaterRippleHorizontal")?;
        let vertical = load("WaterRippleVertical")?;
        log::info!("ReShade WGSL: loaded WaterRippleHorizontal and WaterRippleVertical");
        Ok(Self {
            horizontal,
            vertical,
            qgr_assets: None,
            shore_reflection: false,
            mixed_water,
            intermediate: None,
        })
    }

    pub(crate) fn bounds(&self, bounds: [u32; 4], viewport: [u32; 4], zoom: f32) -> [u32; 4] {
        if self.shore_reflection { reflection_bounds(bounds, viewport, zoom) } else { bounds }
    }

    pub(super) fn prepare(&mut self, device: &wgpu::Device, target: &wgpu::Texture) {
        let format = if self.qgr_assets.is_some() {
            INTERMEDIATE_FORMAT
        } else {
            target.format()
        };
        let slot = &mut self.intermediate;
        let extent = target.size();
        if slot
            .as_ref()
            .is_none_or(|texture| texture.size() != extent || texture.format() != format)
        {
            *slot = Some(target_texture(
                device,
                extent,
                "Horizontal water",
                format,
                wgpu::TextureUsages::TEXTURE_BINDING,
            ));
        }
    }

    pub(crate) fn mixed_water(&self) -> bool {
        self.mixed_water
    }

    pub(crate) fn encode(
        &self,
        effects: &Effects,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        viewport: [u32; 4],
        bounds: [u32; 4],
        camera: CameraUniform,
        mask: &wgpu::BindGroup,
        seconds: f32,
    ) {
        let horizontal = self
            .intermediate
            .as_ref()
            .expect("intermediate matches the composition");
        let [x, y, width, height] = bounds;

        let mut quad = custom_quad(bounds);
        quad.params = [
            effects.tuning().water,
            effects.tuning().water_speed,
            0.0,
            0.0,
        ];
        let vertices = quad_buffer(device, &[quad]);
        let intermediate = horizontal.create_view(&Default::default());
        let output = target.create_view(&Default::default());
        // The first pass reads the terrain composition into a separate
        // intermediate. The second samples that intermediate back into the
        // composition. Dry pixels and the shared depth buffer keep their stores.
        for (pipeline, source, destination, load, label) in [
            (
                &self.horizontal,
                target,
                &intermediate,
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                "Water ripples horizontal",
            ),
            (
                &self.vertical,
                horizontal,
                &output,
                wgpu::LoadOp::Load,
                "Water ripples vertical",
            ),
        ] {
            let frame = effects.frame_group(device, source, viewport, camera, seconds, self.mixed_water, FilterUniforms::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(color_attachment(destination, load))],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_scissor_rect(x, y, width, height);
            pass.set_bind_group(0, &frame, &[]);
            pass.set_bind_group(1, mask, &[]);
            if let Some(assets) = &self.qgr_assets {
                pass.set_bind_group(2, assets, &[]);
            }
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.draw(0..6, 0..1);
        }
    }
}

impl WaterMaskTargets {
    fn new(
        device: &wgpu::Device,
        extent: wgpu::Extent3d,
        mask_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let mask = target_texture(device, extent,
            "Water coverage, shore depth and terrain elevation",
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING,
        )
        .create_view(&Default::default());
        let mask_depth = target_texture(device, extent,
            "Pure-water mask depth",
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::empty(),
        )
        .create_view(&Default::default());
        let mask_group = mask_group(device, mask_layout, &mask);
        Self {
            mask,
            mask_depth,
            mask_group,
            mask_inputs: None,
        }
    }
}

fn mask_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    mask: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Terrain water mask"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(mask),
        }],
    })
}

fn target_texture(
    device: &wgpu::Device,
    size: wgpu::Extent3d,
    label: &str,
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
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
        view_formats: &[],
    })
}

fn reflection_bounds(
    [x, y, width, height]: [u32; 4],
    [vx, vy, vw, _]: [u32; 4],
    zoom: f32,
) -> [u32; 4] {
    // Up to 42 world pixels to the bank, up to 42 farther to its mirror
    // sample, plus the blur and the wave displacement.
    let side = (16.0 * zoom).ceil() as u32;
    let top = y.saturating_sub((96.0 * zoom).ceil() as u32).max(vy);
    let left = x.saturating_sub(side).max(vx);
    let right = (x + width + side).min(vx + vw);
    [left, top, right - left, y + height - top]
}

fn color_attachment(
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPassColorAttachment<'_> {
    wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load,
            store: wgpu::StoreOp::Store,
        },
    }
}

pub(crate) fn water_bounds(
    tiles: &[SpriteInstance],
    camera: CameraUniform,
    [x, y, width, height]: [u32; 4],
    include_shores: bool,
) -> Option<[u32; 4]> {
    let mut lo = [x + width, y + height];
    let mut hi = [x, y];
    let water_flags = FX_TERRAIN_WATER | if include_shores { FX_TERRAIN_WATER_EDGES } else { 0 };
    for tile in tiles
        .iter()
        .filter(|tile| tile.draw_state.fx_flags & water_flags != 0)
    {
        for axis in 0..2 {
            let pixel = |position| pixel_corner(position, camera.camera_pos[axis], camera.zoom);
            let start = pixel(tile.position[axis]).floor() as u32;
            let end = pixel(tile.position[axis] + tile.size[axis]).ceil() as u32;
            lo[axis] = lo[axis].min(start);
            hi[axis] = hi[axis].max(end);
        }
    }
    let [left, top] = [lo[0].max(x), lo[1].max(y)];
    let [right, bottom] = [hi[0].min(x + width), hi[1].min(y + height)];
    (left < right && top < bottom).then(|| [left, top, right - left, bottom - top])
}
