//! Tests for theater INI parsing and tileset lookups.
//!
//! Extracted from theater.rs to stay under the 400-line limit.

use super::*;
#[test]
fn dds_tile_picture_loads_by_name_and_preserves_slot_order() {
    let directory = tempfile::tempdir().unwrap();
    let mut dds = vec![0; 128];
    dds[..4].copy_from_slice(b"DDS ");
    for (offset, word) in [
        (4, 124u32),
        (8, 0x81007),
        (12, 8),
        (16, 8),
        (20, 32),
        (76, 32),
        (80, 4),
        (108, 0x1000),
    ] {
        dds[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
    }
    dds[84..88].copy_from_slice(b"DXT1");
    // Four BC1 blocks: a red top cell and a blue bottom cell.
    for rgb565 in [0xf800u16, 0xf800, 0x001f, 0x001f] {
        dds.extend_from_slice(&rgb565.to_le_bytes());
        dds.extend_from_slice(&[0; 6]);
    }
    std::fs::write(directory.path().join("art01.dds"), &dds).unwrap();
    std::fs::write(directory.path().join("art01a.dds"), &dds[..dds.len() - 1]).unwrap();

    let assets = AssetManager::from_loose_root_for_test(directory.path());
    // The second TMP slot is empty, but still has its own canvas in the DDS.
    let mut tmp = [2u32, 1, 8, 4, 24, 0].map(u32::to_le_bytes).concat();
    tmp.resize(24 + 52 + 32, 0);
    let tmp = TmpFile::from_bytes(&tmp).unwrap();
    let lookup = parse_tileset_ini(
        b"[TileSet0000]\nFileName=clear\nPictureFileName=art\nTilesInSet=1\n",
        "tem",
    )
    .unwrap();
    let name = lookup.picture_filename(0, 0).unwrap();
    let picture = TilePicture::load(&assets, &name, &tmp).unwrap();
    assert_eq!(picture.scale, 1);
    assert_eq!(picture.frames.frames[0], [255, 0, 0, 255].repeat(32));
    assert_eq!(picture.frames.frames[1], [0, 0, 255, 255].repeat(32));
    let palette = Palette::from_bytes(&[0; 768]).unwrap();
    assert_eq!(
        tile_rgba(&tmp, 0, &palette, Some(&picture)).unwrap(),
        picture.frames.frames[0]
    );
    let variant = lookup.picture_filename(0, 1).unwrap();
    assert!(TilePicture::load(&assets, &variant, &tmp).is_none());
    assert!(TilePicture::decode_dds_strip(&dds, [8, 4], 1).is_err());
}

#[test]
fn gsi_02_11_positive_subtile_wrap_preserves_requested_identity_boundary() {
    assert_eq!(wrapped_subtile_index(0, 2, 3), Some(0));
    assert_eq!(wrapped_subtile_index(9, 2, 3), Some(3));
    assert_eq!(wrapped_subtile_index(u8::MAX, 2, 3), Some(3));
    assert_eq!(wrapped_subtile_index(7, 0, 3), None);
}

#[test]
fn gsi_04_03a_special_terrain_ranges_match_half_open_boundaries() {
    let ranges = TheaterCliffRanges {
        cliff_set: Some(100),
        cliff_ramps: Some(200),
        water_cliffs: Some(300),
        destroyable_cliffs: Some(400),
        water_caves: Some(500),
        ..TheaterCliffRanges::default()
    };

    assert!(ranges.is_special_terrain_tile(100, 0));
    assert!(ranges.is_special_terrain_tile(139, 0));
    assert!(!ranges.is_special_terrain_tile(140, 0));
    assert!(ranges.is_special_terrain_tile(219, 0));
    assert!(!ranges.is_special_terrain_tile(220, 0));
    assert!(ranges.is_special_terrain_tile(327, 0));
    assert!(!ranges.is_special_terrain_tile(328, 0));
    assert!(ranges.is_special_terrain_tile(401, 0));
    assert!(!ranges.is_special_terrain_tile(402, 0));
    assert!(ranges.is_special_terrain_tile(503, 0));
    assert!(!ranges.is_special_terrain_tile(504, 0));
}

#[test]
fn gsi_04_03a_waterfall_endpoints_use_iso_subtile_not_slope() {
    let ranges = TheaterCliffRanges {
        waterfall_east: Some(10),
        waterfall_west: Some(20),
        waterfall_south: Some(30),
        waterfall_north: Some(40),
        ..TheaterCliffRanges::default()
    };

    assert!(!ranges.is_special_terrain_tile(10, 0));
    assert!(!ranges.is_special_terrain_tile(10, 4));
    assert!(ranges.is_special_terrain_tile(10, 1));
    assert!(ranges.is_special_terrain_tile(11, 0));
    assert!(ranges.is_special_terrain_tile(12, 4));
    assert!(!ranges.is_special_terrain_tile(23, 3));
    assert!(ranges.is_special_terrain_tile(23, 2));
    assert!(!ranges.is_special_terrain_tile(30, 1));
    assert!(ranges.is_special_terrain_tile(30, 2));
    assert!(!ranges.is_special_terrain_tile(43, 2));
    assert!(ranges.is_special_terrain_tile(43, 1));
}
