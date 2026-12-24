//! The ripple tables and spiral functions against `tools/superweapon_oracle.json`
//! `ion_blast_ripple` (the original generator `0x0053D330`, `0x0053D8E0` and
//! `0x0053D960` run natively).

use super::*;
/// Every positive byte the generator writes moves a pixel straight down by
/// two to ten rows, so the draw reads rows its blast has not yet written.
#[test]
fn generated_bytes_read_rows_below() {
    let frames = RippleFrames::generate(TrigTable::embedded());
    let mut moves: Vec<[i32; 2]> = frames
        .bytes()
        .iter()
        .filter_map(|&byte| displacement(byte))
        .collect();
    moves.sort_unstable();
    moves.dedup();
    assert_eq!(moves, [[0, 2], [0, 4], [0, 6], [0, 8], [0, 10]]);
}
