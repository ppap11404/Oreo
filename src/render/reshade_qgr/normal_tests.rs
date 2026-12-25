use super::*;
use crate::assets::model_file::{Model, test_glb};
use crate::render::{
    frame_readback::PendingTextureReadback,
    gpu::GpuContext,
    model_draw::{ModelFrame, ModelLight, ModelPose},
    reshade::Effects,
    reshade_qgr::Emitter,
    sprite_atlas::SpriteAtlas,
    vxl_raster,
};
use crate::rules::voxel_asset_catalog::DeclaredModel;
use glam::Vec3;
use std::{sync::Arc, time::Duration};
use wgpu::util::DeviceExt;

#[test]
#[ignore = "requires a wgpu adapter"]
fn glb_pose_writes_camera_normals_and_clears_padding() {
    let gpu = GpuContext::new_offscreen((128, 128), wgpu::Backends::PRIMARY).unwrap();
    let device = gpu.device();
    let mut atlas = SpriteAtlas::from_test_pages(Vec::new());
    let mut frame = ModelFrame::default();
    let batch = BatchRenderer::new(&gpu);
    let glb = test_glb::box_model(2., 1., 4., &[]);
    let model = Model::from_glb(&glb).unwrap();
    let model = Arc::new(DeclaredModel::for_test(Arc::new(model), 256));
    let mut codes = vec![];
    for facing in [0, 64] {
        frame.begin_frame(device, &batch, &mut atlas, 1.);
        let matrix = vxl_raster::body_draw_matrix(&vxl_raster::VxlRenderParams {
            facing,
            ..Default::default()
        });
        let image = frame
            .request(ModelPose {
                model: model.clone(),
                matrices: [matrix; 3],
                gun: None,
                ramp: None,
                frames: [0; 2],
                light: ModelLight::Unit,
            })
            .unwrap();
        let mut encoder = device.create_command_encoder(&Default::default());
        frame.encode(device, gpu.queue(), None, &mut encoder);
        let page = &atlas.page(image.page).unwrap().texture;
        let tex = page.surface_normals.as_ref().unwrap().texture();
        let origin = image
            .uv_origin
            .map(|x| (x * tex.width() as f32).round() as u32);
        let size = image
            .uv_size
            .map(|x| (x * tex.width() as f32).round() as u32);
        let read =
            PendingTextureReadback::encode_r8(device, &mut encoder, tex, origin, size).unwrap();
        let bytes = read
            .finish(
                device,
                gpu.queue().submit([encoder.finish()]),
                Duration::from_secs(30),
            )
            .unwrap();
        assert!(bytes.contains(&0));
        let code = bytes.into_iter().find(|n| (1..=225).contains(n)).unwrap();
        codes.push(code);
    }
    assert_ne!(codes[0], codes[1]);
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn moving_light_swaps_the_bright_face_in_both_blitters() {
    let gpu = GpuContext::new_offscreen((160, 128), wgpu::Backends::PRIMARY).unwrap();
    let device = gpu.device();
    let batch = BatchRenderer::new(&gpu);
    batch.update_camera(&gpu, 160., 128., 0., 0., 1., batch::DepthAxis::NONE);
    let mut effects = Effects::load(&gpu, &batch, None).unwrap();
    effects.edit_tuning(|tuning| tuning.bloom = 1.);
    assert!(effects.indexed_bloom_enabled());
    let make = |format, usage| {
        super::super::texture(
            device,
            "Lighting test",
            wgpu::Extent3d {
                width: 160,
                height: 128,
                depth_or_array_layers: 1,
            },
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
        )
    };
    let scene = make(
        gpu.surface_format(),
        wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let depth = make(
        wgpu::TextureFormat::Depth32Float,
        wgpu::TextureUsages::empty(),
    )
    .create_view(&Default::default());
    let page = batch::surface_page(device, 1, 1);
    let sprite = SpriteInstance {
        position: [72., 56.],
        size: [16., 16.],
        uv_size: [1., 1.],
        alpha: 1.,
        ..Default::default()
    };
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::bytes_of(&sprite),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let mut sample = |model, code, x, clear, lift: Option<Option<[i32; 2]>>| {
        crate::render::atlas_growth::write_texels(
            gpu.queue(),
            page.texture(),
            [0, 0],
            [1, 1],
            1,
            &[code],
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &scene.create_view(&Default::default()),
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        }));
        let light = Emitter::segment([x, 44.], [x, 84.], [255, 80, 10], 12., 1.);
        let light = match lift {
            Some(z) => light.spatial(z, Default::default(), 1.),
            None => light,
        };
        let draw = SurfaceDraw {
            page: &page,
            buffer: &buffer,
            range: 0..1,
            model,
            z: RenderZPolicy::ReadOnly,
        };
        effects.encode_battlefield(
            &gpu,
            &mut encoder,
            &scene,
            [0, 0, 160, 128],
            None,
            0.,
            None,
            &[light],
            &batch,
            &depth,
            &[draw],
        );
        let read = PendingTextureReadback::encode(
            device,
            &mut encoder,
            &scene,
            gpu.surface_format(),
            160,
            128,
        )
        .unwrap();
        let bytes = read
            .finish(
                device,
                gpu.queue().submit([encoder.finish()]),
                Duration::from_secs(30),
            )
            .unwrap();
        bytes[4 * (64 * 160 + 80) + 2]
    };
    for model in [false, true] {
        for (x, normal) in [(40., Vec3::NEG_X), (120., Vec3::X)] {
            let mut beam = |n, z| {
                sample(
                    model,
                    vxl_raster::pack_surface_normal(n),
                    x,
                    1.,
                    Some(Some(z)),
                )
            };
            let low = beam(normal, [0, 0]);
            let high = beam(normal, [160, 160]);
            let behind = beam(-normal, [0, 0]);
            let slope = beam(normal, [160, 0]);
            println!("GLB={model} x={x} low={low} high={high} behind={behind} slope={slope}");
            assert!(low > high.saturating_add(5) && low > behind);
            assert!(slope > high && slope <= low);
            // Both controls retain the tight halo, which can contribute
            // a pixel even where the segment is well outside light range.
            let halo = sample(model, vxl_raster::pack_surface_normal(normal), x, 1., Some(None));
            assert_eq!(high, halo);
            assert_eq!(sample(model, 255, x, 1., Some(Some([0, 0]))), halo);
            let mut render = |model, code, x, clear| sample(model, code, x, clear, None);
            let lit = render(model, vxl_raster::pack_surface_normal(normal), x, 1.);
            let away = render(model, vxl_raster::pack_surface_normal(-normal), x, 1.);
            let blocked = render(model, vxl_raster::pack_surface_normal(normal), x, 0.);
            let unlit = render(model, 255, x, 1.);
            println!(
                "GLB={model}, source x={x}, facing={lit}, away={away}, occluded={blocked}, unlit={unlit}"
            );
            // A visible back face attenuates animation spill (transmission
            // 0.36). Missing and unlit normals pass through the full halo.
            // Test the beam-only floor separately from this screen-space glow.
            assert!(lit > unlit.saturating_add(5));
            assert!(away > 0 && away < unlit);
            assert_eq!(blocked, unlit);
            assert!(behind >= halo);
        }
    }
}
