//! Original Unit73BEA4 rectangle outputs through actual Ground lowering,
//! instance upload and voxel fragment clipping. Raster geometry is supplied
//! here; the physical AEGIS raster has its own original-instruction packet.
use super::*;
use crate::app::presentation::render::draw_plan_lowering::{
    ObjectPieceInstance, OwnedPlannedObject, lower_ground_object_instances,
};
use crate::render::batch::InstanceBufferPool;
use crate::render::sinking::apply_waterline_clip;
use crate::render::tactical_draw_plan::{BlitPolicy, ObjectDraw, SpriteEncoding, TacticalLayer};
use crate::render::terrain_draw::TerrainDrawRenderer;
use crate::render::terrain_draw_gpu_tests::{Gpu, camera, clear, sprite};

#[test]
#[ignore = "requires GPU; sinking waterline clip anchors bottom-seeded Z against foreground occluders"]
fn sinking_waterline_clip_anchors_bottom_seeded_z_against_occluders() {
    use crate::render::native_z::{ZGradient, pack_voxel_z_gradient, sprite_row_z, voxel_depth_region};

    let gpu = Gpu::new();
    let size = [64, 96];
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let batch = BatchRenderer::new_with_device(&gpu.device, &gpu.queue, format);
    let color = gpu.target(size, format);
    let cv = color.create_view(&Default::default());
    let depth = gpu.target(size, wgpu::TextureFormat::Depth32Float);
    let dv = depth.create_view(&Default::default());
    let mut terrain = TerrainDrawRenderer::new(&gpu.device, &gpu.queue, format, &batch);
    let units = UnitAtlas::from_test_pages(vec![crate::render::unit_atlas::UnitAtlasPage {
        texture: batch.create_unit_atlas_texture_on_device(&gpu.device, &gpu.queue, 1, 1, &[33]),
    }]);
    let palette = crate::assets::pal_file::Palette::from_rgb(|_| [0, 252, 0]);
    let ramps = crate::rules::house_colors::HouseColorRamps::from_schemes(&[]);
    let palettes =
        PaletteSet::new_on_device(&gpu.device, &gpu.queue, &palette, &palette, &ramps, &[]);
    let mut pool = InstanceBufferPool::new();
    let view = camera(size);
    batch.write_camera(&gpu.queue, view);
    terrain.prepare(&gpu.device, &color, &dv, batch.camera_uniform());

    // Ship body spans rows [20, 60) while retained waterline clips it at row 45
    // (unsplit) and row 50 (bridge-split inside the bottom 16-row vertical half).
    // Test both ordinary voxel shader and translucent packed voxel shader.
    for (label, bridge_split, waterline, probe_row, selector_bits) in [
        ("ordinary-unsplit", false, 45i16, 44i32, 0u8),
        ("packed-unsplit", false, 45i16, 44i32, 2u8),
        ("ordinary-bridge-split", true, 50i16, 49i32, 0u8),
    ] {
        let z_gradient = pack_voxel_z_gradient(ZGradient::Vertical, bridge_split);
        let z_adjust = -1;
        let clipped_region =
            voxel_depth_region([20, 40], z_gradient, z_adjust, probe_row, [0, i32::from(waterline)])
                .unwrap();
        let unclipped_region =
            voxel_depth_region([20, 40], z_gradient, z_adjust, probe_row, [0, 96]).unwrap();
        let z_clipped = sprite_row_z(
            clipped_region.gradient,
            clipped_region.top,
            clipped_region.height,
            clipped_region.z_adjust,
            probe_row - clipped_region.top,
        );
        let z_unclipped = sprite_row_z(
            unclipped_region.gradient,
            unclipped_region.top,
            unclipped_region.height,
            unclipped_region.z_adjust,
            probe_row - unclipped_region.top,
        );
        assert!(
            z_unclipped + 5 < z_clipped,
            "{label}: expected meaningful Z separation (unclipped={z_unclipped}, clipped={z_clipped})"
        );

        let render_at_depth = |clear_z: u16, pool: &mut InstanceBufferPool, terrain: &mut TerrainDrawRenderer| {
            let mut body = sprite([16.0, 20.0], [32.0, 40.0], z_adjust as f32);
            body.z_gradient = z_gradient;
            body.zshape_origin = [20.0, 40.0];
            body.draw_state = crate::render::draw_state::DrawState::from_native_selector(0, selector_bits);
            apply_waterline_clip(&mut body.draw_state, Some(waterline));
            let ground = lower_ground_object_instances(vec![OwnedPlannedObject::object(
                ObjectDraw {
                    id: 1,
                    layer: TacticalLayer(2),
                    display_order: 0,
                    policy: BlitPolicy::z_read(SpriteEncoding::Plain),
                },
                vec![ObjectPieceInstance {
                    target: ObjectTexture::UnitAtlasPage(0),
                    render_z: RenderZPolicy::ReadOnly,
                    instance: body,
                }],
            )]);
            pool.upload_on_device(&gpu.device, &gpu.queue, "ground_objects", &ground.instances);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            clear(
                &mut encoder,
                &cv,
                &dv,
                clear_z,
                wgpu::LoadOp::Clear(wgpu::Color::WHITE),
            );
            draw_native_object_pass(
                &mut encoder,
                crate::app::render::merge_passes::ObjectDrawPhase::Display,
                &cv,
                &dv,
                terrain,
                [0, 0, size[0], size[1]],
                &batch,
                pool.get("ground_objects"),
                &ground,
                None,
                Some(&units),
                None,
                None,
                Some(&palettes),
                batch.default_zshape_bind_group(),
                None,
                None,
            );
            let reads = [gpu.read(&mut encoder, &color)];
            gpu.finish(encoder, &reads, size).pop().unwrap()
        };

        let sample = |pixels: &[u8], y: i32| -> [u8; 4] {
            let offset = (y as usize * size[0] as usize + 24) * 4;
            pixels[offset..offset + 4].try_into().unwrap()
        };

        // Foreground occluder strictly between unclipped Z and waterline-clipped Z
        // must occlude the sinking ship at probe_row.
        let between_z = ((z_unclipped + z_clipped) / 2) as u16;
        let occluded = render_at_depth(between_z, &mut pool, &mut terrain);
        assert_eq!(
            sample(&occluded, probe_row),
            [255; 4],
            "{label}: foreground depth {between_z} must occlude waterline-clipped Z {z_clipped}"
        );

        // Background depth just behind the waterline-clipped Z must admit probe_row
        // while still discarding the clipped row at the waterline itself.
        let behind_z = (z_clipped + 1) as u16;
        let visible = render_at_depth(behind_z, &mut pool, &mut terrain);
        assert_ne!(
            sample(&visible, probe_row),
            [255; 4],
            "{label}: row above waterline must draw against background depth {behind_z}"
        );
        assert_eq!(
            sample(&visible, i32::from(waterline)),
            [255; 4],
            "{label}: waterline row itself must remain clipped"
        );
    }
}
