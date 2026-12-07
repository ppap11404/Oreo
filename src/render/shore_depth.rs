//! Camera-independent distance to the terrain shoreline for QGR water.

use crate::map::terrain::{TerrainCell, TerrainGrid};
use crate::render::draw_state::{FX_TERRAIN_WATER, FX_TERRAIN_WATER_EDGES};
use crate::render::terrain_instances::TerrainInstances;

const AXIS_STEP: u8 = 4;
const DIAGONAL_STEP: u8 = 6;
const MAX_DISTANCE: u8 = 5 * AXIS_STEP;
const BRIDGE_BANK_SEARCH: isize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CellKind {
    Absent,
    Land,
    Water,
    Bridge,
}

pub(super) fn enabled() -> bool {
    std::env::var_os("VERA20K_QGR_WATER").is_some_and(|path| !path.is_empty())
        && std::env::var_os("VERA20K_QGR_SHORE_DEPTH").is_some_and(|value| value == "1")
}

pub(crate) struct ShoreDepth {
    stride: usize,
    distances: Vec<u8>,
}

impl ShoreDepth {
    pub(super) fn build(
        grid: &TerrainGrid,
        is_water: impl Fn(&TerrainCell) -> bool,
        is_bridge: impl Fn(&TerrainCell) -> bool,
    ) -> Option<Self> {
        let stride = usize::from(grid.cells.iter().map(|cell| cell.rx).max()?) + 2;
        let rows = usize::from(grid.cells.iter().map(|cell| cell.ry).max()?) + 2;
        let index = |cell: &TerrainCell| usize::from(cell.ry) * stride + usize::from(cell.rx);
        let mut kinds = vec![CellKind::Absent; stride * rows];
        for cell in &grid.cells {
            kinds[index(cell)] = if is_water(cell) {
                CellKind::Water
            } else if is_bridge(cell) {
                CellKind::Bridge
            } else {
                CellKind::Land
            };
        }
        let mut distances = vec![MAX_DISTANCE; stride * rows];
        // Seed the four corners of known land. Unmapped space and the camera
        // edges do not introduce a shoreline through open water.
        for cell in &grid.cells {
            let top = index(cell);
            let land = match kinds[top] {
                CellKind::Land => true,
                CellKind::Bridge => !bridge_crosses_water(&kinds, stride, rows, cell),
                _ => false,
            };
            if land {
                for corner in [top, top + 1, top + stride, top + stride + 1] {
                    distances[corner] = 0;
                }
            }
        }
        // Two sweeps of an eight-neighbor distance transform in map-cell space.
        for y in 0..rows {
            for x in 0..stride {
                let index = y * stride + x;
                if x > 0 {
                    relax(&mut distances, index, index - 1, AXIS_STEP);
                }
                if y > 0 {
                    let above = index - stride;
                    relax(&mut distances, index, above, AXIS_STEP);
                    if x > 0 {
                        relax(&mut distances, index, above - 1, DIAGONAL_STEP);
                    }
                    if x + 1 < stride {
                        relax(&mut distances, index, above + 1, DIAGONAL_STEP);
                    }
                }
            }
        }
        for y in (0..rows).rev() {
            for x in (0..stride).rev() {
                let index = y * stride + x;
                if x + 1 < stride {
                    relax(&mut distances, index, index + 1, AXIS_STEP);
                }
                if y + 1 < rows {
                    let below = index + stride;
                    relax(&mut distances, index, below, AXIS_STEP);
                    if x > 0 {
                        relax(&mut distances, index, below - 1, DIAGONAL_STEP);
                    }
                    if x + 1 < stride {
                        relax(&mut distances, index, below + 1, DIAGONAL_STEP);
                    }
                }
            }
        }
        Some(Self { stride, distances })
    }

    pub(crate) fn write_instances(&self, terrain: &mut TerrainInstances) {
        for (instance, &key) in terrain.normal.iter_mut().zip(&terrain.walk) {
            if instance.draw_state.fx_flags & (FX_TERRAIN_WATER | FX_TERRAIN_WATER_EDGES) == 0 {
                continue;
            }
            let x = usize::from(key as u16);
            let y = (key >> 16) as usize - x;
            let top = y * self.stride + x;
            let corners = [top, top + 1, top + self.stride, top + self.stride + 1];
            instance.draw_state.fx_params =
                corners.map(|corner| f32::from(self.distances[corner]) / f32::from(MAX_DISTANCE));
        }
    }
}

fn bridge_crosses_water(
    kinds: &[CellKind],
    stride: usize,
    rows: usize,
    cell: &TerrainCell,
) -> bool {
    let water_in = |dx, dy| {
        for step in 1..=BRIDGE_BANK_SEARCH {
            let Some(x) = usize::from(cell.rx).checked_add_signed(dx * step) else {
                break;
            };
            let Some(y) = usize::from(cell.ry).checked_add_signed(dy * step) else {
                break;
            };
            if x >= stride || y >= rows {
                break;
            }
            match kinds[y * stride + x] {
                CellKind::Water => return true,
                CellKind::Bridge => continue,
                _ => break,
            }
        }
        false
    };
    // A span with open water on opposite sides belongs to the river even
    // where the same TMP also draws the deck or a support.
    (water_in(-1, 0) && water_in(1, 0)) || (water_in(0, -1) && water_in(0, 1))
}

fn relax(distances: &mut [u8], index: usize, neighbor: usize, step: u8) {
    distances[index] = distances[index].min(distances[neighbor] + step);
}
