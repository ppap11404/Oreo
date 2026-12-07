use std::cell::RefCell;
use std::path::Path;

use anyhow::Result;

use super::batch::{BatchRenderer, CameraUniform, SpriteInstance};
use super::draw_state::{FX_TERRAIN_WATER, FX_TERRAIN_WATER_EDGES};
use super::gpu::GpuContext;
use super::reshade::{Effects, compile, create_pipeline, custom_quad, pixel_corner, quad_buffer};
use super::reshade_qgr_water::{INTERMEDIATE_FORMAT, QgrWater};
use super::tile_atlas::TileAtlas;

pub(crate) struct WaterRipples {
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
    mask_layout: wgpu::BindGroupLayout,
    qgr_assets: Option<wgpu::BindGroup>,
    shore_reflection: bool,
    targets: RefCell<Option<WaterTargets>>,
}

struct WaterTargets {
    mask: wgpu::TextureView,
    mask_depth: wgpu::TextureView,
    mask_group: wgpu::BindGroup,
    horizontal: wgpu::Texture,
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
}

impl WaterRipples {
    pub(super) fn load(
        gpu: &GpuContext,
        compiler: &Path,
        dir: &Path,
        frame_layout: &wgpu::BindGroupLayout,
        vertex: &wgpu::ShaderModule,
    ) -> Result<Self> {
        let device = gpu.device();
        let format = gpu.surface_format();
        let source = dir.join("water.hlsl");
        std::fs::write(&source, include_str!("reshade_water.hlsl"))?;
        let mask_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Pure-water mask binding"),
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
        if let Some(root) = std::env::var_os("VERA20K_QGR_WATER").filter(|path| !path.is_empty()) {
            match QgrWater::load(
                gpu,
                compiler,
                dir,
                Path::new(&root),
                frame_layout,
                &mask_layout,
                vertex,
            ) {
                Ok(qgr) => {
                    return Ok(Self {
                        horizontal: qgr.horizontal,
                        vertical: qgr.vertical,
                        mask_layout,
                        qgr_assets: Some(qgr.assets),
                        shore_reflection: qgr.shore_reflection,
                        targets: RefCell::new(None),
                    });
                }
                Err(error) => {
                    log::warn!("QGR water unavailable, using built-in water ripples: {error:#}");
                }
            }
        }
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Water ripples layout"),
            bind_group_layouts: &[Some(frame_layout), Some(&mask_layout)],
            immediate_size: 0,
        });
        let load = |entry| {
            let code = compile(compiler, dir, &source, entry)?;
            create_pipeline(device, format, &layout, vertex, &code, entry)
        };
        let horizontal = load("WaterRippleHorizontal")?;
        let vertical = load("WaterRippleVertical")?;
        log::info!("ReShade HLSL: loaded WaterRippleHorizontal and WaterRippleVertical");
        Ok(Self {
            horizontal,
            vertical,
            mask_layout,
            qgr_assets: None,
            shore_reflection: false,
            targets: RefCell::new(None),
        })
    }

    pub(crate) fn encode(
        &self,
        effects: &Effects,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        viewport: [u32; 4],
        bounds: [u32; 4],
        batch: &BatchRenderer,
        atlas: &TileAtlas,
        terrain: (&wgpu::Buffer, u32),
        tile_generation: u64,
        shroud_generation: u64,
        seconds: f32,
    ) {
        let Some(material) = &atlas.water_mask_group else {
            return;
        };
        let intermediate_format = if self.qgr_assets.is_some() {
            INTERMEDIATE_FORMAT
        } else {
            target.format()
        };
        let mut slot = self.targets.borrow_mut();
        if slot.as_ref().is_none_or(|targets| {
            targets.horizontal.size() != target.size()
                || targets.horizontal.format() != intermediate_format
        }) {
            *slot = Some(WaterTargets::new(
                device,
                target,
                &self.mask_layout,
                intermediate_format,
            ));
        }
        let targets = slot.as_mut().expect("water targets match the composition");
        let camera = batch.camera_uniform();
        let bounds = if self.shore_reflection {
            reflection_bounds(bounds, viewport, camera.zoom)
        } else {
            bounds
        };
        let mask_inputs = MaskInputs {
            camera,
            bounds,
            tile_generation,
            shroud_generation,
            camera_group: batch.camera_bind_group().clone(),
            atlas: atlas.zdepth_bind_group.clone(),
            hd_generation: atlas.hd_generation(),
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
                &mut pass,
                &atlas.zdepth_bind_group,
                material,
                terrain.0,
                terrain.1,
            );
            targets.mask_inputs = Some(mask_inputs);
        }

        let vertices = quad_buffer(device, &[custom_quad(bounds)]);
        let intermediate = targets.horizontal.create_view(&Default::default());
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
                &targets.horizontal,
                &output,
                wgpu::LoadOp::Load,
                "Water ripples vertical",
            ),
        ] {
            let frame = effects.frame_group(device, source, viewport, camera, seconds);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(color_attachment(destination, load))],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_scissor_rect(x, y, width, height);
            pass.set_bind_group(0, &frame, &[]);
            pass.set_bind_group(1, &targets.mask_group, &[]);
            if let Some(assets) = &self.qgr_assets {
                pass.set_bind_group(2, assets, &[]);
            }
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.draw(0..6, 0..1);
        }
    }
}

impl WaterTargets {
    fn new(
        device: &wgpu::Device,
        target: &wgpu::Texture,
        mask_layout: &wgpu::BindGroupLayout,
        intermediate_format: wgpu::TextureFormat,
    ) -> Self {
        let texture = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: target.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
                view_formats: &[],
            })
        };
        let mask = texture(
            "Water coverage and shore depth",
            wgpu::TextureFormat::Rg8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING,
        )
        .create_view(&Default::default());
        let mask_depth = texture(
            "Pure-water mask depth",
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::empty(),
        )
        .create_view(&Default::default());
        let mask_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Pure-water mask"),
            layout: mask_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&mask),
            }],
        });
        let horizontal = texture(
            "Horizontal water",
            intermediate_format,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        Self {
            mask,
            mask_depth,
            mask_group,
            horizontal,
            mask_inputs: None,
        }
    }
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
) -> Option<[u32; 4]> {
    let mut lo = [x + width, y + height];
    let mut hi = [x, y];
    for tile in tiles
        .iter()
        .filter(|tile| tile.draw_state.fx_flags & (FX_TERRAIN_WATER | FX_TERRAIN_WATER_EDGES) != 0)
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
