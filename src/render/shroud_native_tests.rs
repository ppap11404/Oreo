//! Native SHROUD leaf, selector and ordinary full-rebuild prerequisites.
use super::*;
#[test]
#[ignore = "requires GPU and retail assets; FogOfWar A-buffer source/blend/defeat"]
fn retail_fog_source_and_defeat_gate_reach_the_shared_a_texture() {
    use crate::map::resolved_terrain::{NativeCellQuery, ResolvedTerrainCell, ResolvedTerrainGrid};
    let Some((_, assets)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let decode = |name| {
        let bytes = assets.get(name).unwrap();
        let shp = crate::assets::shp_file::ShpFile::from_bytes(&bytes).unwrap();
        extract_shp_brightness(&shp)
    };
    let (shroud, width, height) = decode("shroud.shp");
    let (fog_frames, fog_width, fog_height) = decode("fog.shp");
    let center = (fog_height / 2 * fog_width + fog_width / 2) as usize;
    let bright = fog_frames[0][center];
    let dim = fog_frames[15][center];
    assert_eq!((bright, dim), (0x7f, 0x42)); // Physical FOG.SHP bytes.
    let dark = shroud[15][(height / 2 * width + width / 2) as usize];
    let terrain = ResolvedTerrainGrid::from_cells(
        16,
        16,
        (0..16)
            .flat_map(|y| (0..16).map(move |x| ResolvedTerrainCell::clear_for_test(x, y)))
            .collect(),
    );
    let before = terrain.shared_cell_dummy().snapshot();
    let cells = NativeCellQuery::isolated(&terrain);
    let gpu = crate::render::terrain_draw_gpu_tests::Gpu::new();
    let size = [640, 360];
    let mut source = ShroudBuffer::new(
        &gpu.device,
        &gpu.queue,
        size,
        [16, 16],
        shroud,
        [width, height],
        SHROUD_EDGE_LUT,
    );
    source.install_fog_frames(&gpu.device, &gpu.queue, fog_frames, [fog_width, fog_height]);
    let mut names = crate::sim::intern::StringInterner::new();
    let owner = names.intern("Local");
    let mut fog = FogState::new(16, 16);
    // Ground remains explored after regrowth clears the separate Cell140
    // fog channel. The center's selectors are -1 (ground), -2 (fog).
    for y in 7..=9 {
        for x in 7..=9 {
            fog.set_ground_bits_for_test(owner, x, y, 0x18);
        }
    }
    assert_eq!(
        fog.map_cell_edge_frame(owner, (8, 8), false, Some(&cells)),
        -1
    );
    assert_eq!(
        fog.map_cell_edge_frame(owner, (8, 8), true, Some(&cells)),
        -2
    );
    let pixel = |cell: (u16, u16)| {
        let (x, y) = iso_to_screen(cell.0, cell.1, 0);
        ((y as u32 + 15) * size[0] + (x as i32 + 320 + 30) as u32) as usize
    };
    //47EFE0's source changes with the flag. 47F250 blends only before
    //defeat; expected intensities here are retail source bytes, not a model.
    for (options, explored, unexplored) in [
        (FogDrawOptions::default(), bright, Some(dark)),
        (
            FogDrawOptions {
                fog_of_war: true,
                current_house_defeated: false,
            },
            dim,
            None,
        ),
        (
            FogDrawOptions {
                fog_of_war: true,
                current_house_defeated: true,
            },
            bright,
            Some(dim),
        ),
    ] {
        source.rebuild_submitted(
            &gpu.device,
            &gpu.queue,
            &fog,
            owner,
            -320.0,
            0.0,
            size[0],
            size[1],
            1.0,
            Some(&cells),
            options,
        );
        let pixels = gpu.read_float_texels(source.gpu_source().0, [0, 0], size);
        assert_eq!((pixels[pixel((8, 8))][0] * 255.0).round() as u8, explored);
        if let Some(expected) = unexplored {
            assert_eq!((pixels[pixel((4, 4))][0] * 255.0).round() as u8, expected);
        }
    }
    assert_eq!(terrain.shared_cell_dummy().snapshot(), before);
}

/// A small map zoomed out shows the view past the map's cells. Those take the full shroud frame like an unseen cell, or the
/// neutral A would draw smoke drifting there fully lit.
#[test]
#[ignore = "requires a GPU; actual shroud A source readback past the map"]
fn the_view_past_the_map_is_full_shroud() {
    const DARK: u8 = 2;
    let canvas = [60, 30];
    let mut diamond = vec![TRANSPARENT; 60 * 30];
    for row in 0..30usize {
        let half = if row < 15 {
            2 * row + 1
        } else {
            2 * (29 - row) + 1
        };
        for col in (30 - half)..(30 + half) {
            diamond[row * 60 + col] = DARK;
        }
    }
    let frames = (0..16)
        .map(|frame| {
            if frame == 15 {
                diamond.clone()
            } else {
                vec![TRANSPARENT; 60 * 30]
            }
        })
        .collect();
    let gpu = crate::render::terrain_draw_gpu_tests::Gpu::new();
    let size = [640, 360];
    let mut source = ShroudBuffer::new(
        &gpu.device,
        &gpu.queue,
        size,
        [4, 4],
        frames,
        canvas,
        SHROUD_EDGE_LUT,
    );
    let mut names = crate::sim::intern::StringInterner::new();
    let owner = names.intern("Local");
    let mut fog = FogState::new(4, 4);
    for ry in 0..4 {
        for rx in 0..4 {
            fog.mark_visible_for_owner(owner, rx, ry);
        }
    }
    // Independent Z=0 cell origin formula ((rx-ry)*30 - 30, (rx+ry)*15 + 15) + center (30, 15).
    let pixel = |cell: (i32, i32)| {
        let sx = (cell.0 - cell.1) * 30 - 30;
        let sy = (cell.0 + cell.1) * 15 + 15;
        ((sy + 15) as u32 * size[0] + (sx + 320 + 30) as u32) as usize
    };
    source.rebuild_submitted(
        &gpu.device,
        &gpu.queue,
        &fog,
        owner,
        -320.0,
        0.0,
        size[0],
        size[1],
        1.0,
        None,
        FogDrawOptions::default(),
    );
    let pixels = gpu.read_float_texels(source.gpu_source().0, [0, 0], size);
    let a = |cell| (pixels[pixel(cell)][0] * 255.0).round() as u8;
    for seen in [(2, 2), (3, 2), (0, 2), (2, 0), (2, 3)] {
        assert_eq!(a(seen), NEUTRAL, "seen cell {seen:?} keeps the neutral A");
    }
    for cell in [
        (4, 2),
        (-1, 2),
        (2, -1),
        (2, 4),
        (6, 6),
        (-2, 2),
        (2, -2),
        (2, 7),
    ] {
        assert_eq!(a(cell), DARK, "cell {cell:?} past the map is shrouded");
    }
}

#[test]
fn cell_screen_origin_and_bounds_handle_past_map_and_extreme_cameras() {
    for rx in [0u16, 1, 15, 255] {
        for ry in [0u16, 1, 15, 255] {
            let (iso_x, iso_y) = crate::map::terrain::iso_to_screen(rx, ry, 0);
            assert_eq!(
                cell_screen_origin(i32::from(rx), i32::from(ry)),
                (iso_x as i32, iso_y as i32),
            );
        }
    }
    assert_eq!(cell_screen_origin(-1, 0), (-60, 0));
    assert_eq!(cell_screen_origin(0, -1), (0, 0));
    assert_eq!(cell_screen_origin(-2, -1), (-60, -30));

    // Past-map cells are included when the view reaches past the map edge.
    let ((rx_s, rx_e), (ry_s, ry_e)) =
        visible_cell_bounds_for(-320.0, 0.0, 640, 360, [60, 30], [4, 4])
            .expect("normal camera yields visible bounds");
    assert!(rx_s < 0 && rx_e >= 4 && ry_s < 0 && ry_e >= 4);

    // Empty map, non-finite camera, or extreme overflow coordinates return None cleanly.
    assert!(visible_cell_bounds_for(-320.0, 0.0, 640, 360, [60, 30], [0, 4]).is_none());
    assert!(visible_cell_bounds_for(f32::NAN, 0.0, 640, 360, [60, 30], [4, 4]).is_none());
    assert!(visible_cell_bounds_for(0.0, f32::INFINITY, 640, 360, [60, 30], [4, 4]).is_none());
    assert!(visible_cell_bounds_for(0.0, 3.5e10, 640, 360, [60, 30], [4, 4]).is_none());
}
