//! Original complete LineTrail→4BEAC0 pixels through the live production owner.
use super::*;
/// Pixels in opposite corners of a 1080p frame snapshot only their tiles,
/// clipped to the blends' scissor, not the box between them.
#[test]
fn surface_line_snapshot_copies_only_the_tiles_its_blends_read() {
    let mut cover = SnapshotCover::default();
    cover.reset([1920, 1080]);
    cover.add(5, 6, 6, 7);
    cover.add(1900, 1070, 1902, 1072);
    assert_eq!(cover.scissor(), [5, 6, 1897, 1066]);
    let mut rects = Vec::new();
    cover.snapshot_rects(&mut rects);
    assert_eq!(rects, [[5, 6, 27, 26], [1888, 1056, 14, 16]]);
}

/// A zoomed pixel across a tile edge reads both tiles, which one run copies;
/// a pixel past the target's edge copies nothing.
#[test]
fn surface_line_snapshot_joins_tile_runs_and_skips_pixels_off_the_target() {
    let mut cover = SnapshotCover::default();
    cover.reset([100, 50]);
    cover.add(31, 0, 33, 2);
    cover.add(70, 40, 71, 41);
    cover.add(120, 10, 121, 11);
    assert_eq!(cover.scissor(), [31, 0, 69, 41]);
    let mut rects = Vec::new();
    cover.snapshot_rects(&mut rects);
    assert_eq!(rects, [[31, 0, 33, 32], [64, 32, 32, 9]]);
}
