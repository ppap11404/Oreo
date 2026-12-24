//! DrawAll's admission against `tools/superweapon_oracle.json` `ion_blast_draw`:
//! the points the original `CoordsToClient2 @ 0x006D2140` returned for each
//! row's blasts.

use super::*;
#[test]
fn top_docked_origin_offsets_ion_blast_z_seed() {
    let coord = [1280, 1280, 0];
    let (px, py) = crate::util::lepton::absolute_leptons_to_screen(coord[0], coord[1], coord[2]);
    let base = ion_blast_draws(
        std::iter::once((coord, 5)),
        [px - 60.0, py - 40.0],
        [0.0, 0.0],
        [200.0, 160.0],
        2,
        crate::render::native_z::DEFAULT_Z,
    );
    let top_bar = ion_blast_draws(
        std::iter::once((coord, 5)),
        [px - 60.0, py - 88.0],
        [0.0, 48.0],
        [200.0, 160.0],
        2,
        crate::render::native_z::DEFAULT_Z,
    );
    assert_eq!(base.len(), 1);
    assert_eq!(top_bar.len(), 1);
    assert_eq!(top_bar[0].z_seed, base[0].z_seed.wrapping_add(48));
}
