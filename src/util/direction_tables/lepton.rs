//! Eight compass deltas in leptons: cell delta ×256, one cell per axis.
//! Original initializer `0x0049F3A0` through RET `0x0049F413` writes the
//! table at `0x0089F6D8`. The saved executable controls are compared below.
//! Consumers own speed scaling and signed-coordinate arithmetic; these
//! initialized values do not establish their complete movement behavior.

use crate::util::direction::DIRECTION_DELTAS;

const LEPTONS_PER_CELL: i32 = crate::util::lepton::LEPTONS_PER_CELL_I32;

/// 8-direction lepton-delta table = `DIRECTION_DELTAS[i] * 256`, compass order.
/// Const-derived from the cell owner; both initializers have original controls.
pub const LEPTON_DELTAS: [(i32, i32); 8] = {
    let mut out = [(0i32, 0i32); 8];
    let mut i = 0;
    while i < 8 {
        out[i] = (
            DIRECTION_DELTAS[i].0 * LEPTONS_PER_CELL,
            DIRECTION_DELTAS[i].1 * LEPTONS_PER_CELL,
        );
        i += 1;
    }
    out
};
