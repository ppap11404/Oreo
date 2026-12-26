//! Stamp theater-relative TMP templates in game-cell space. Reject partial
//! stamps, missing subtiles, crossed banks and overlaps instead of flattening.
use super::*;
use vera20k_core::map::lat::{LatConfig, SlopeFixupConfig, apply_load_recalc_sweeps};

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Side {
    N,
    E,
    S,
    W,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
pub(super) enum Patch {
    Water { rect: [u16; 4] },
    Green { rect: [u16; 4] },
    Rough { rect: [u16; 4] },
    Sand { rect: [u16; 4] },
    Pave { rect: [u16; 4] },
    Hill { rect: [u16; 4], levels: u8 },
    Plateau { rect: [u16; 4], ramps: Vec<Side> },
    Template { at: Point, tile: u16, level: u8 },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Road {
    from: Point,
    to: Point,
    #[serde(default)]
    bridge: bool,
}

pub(super) fn paint(map: &mut MapFile, s: &Recipe, data: Option<&Catalog>) -> Result<()> {
    if s.terrain.is_empty() && s.roads.is_empty() {
        return Ok(());
    }
    let stock = data.context("terrain and roads require --data")?;
    let cells = map
        .cells
        .iter()
        .enumerate()
        .map(|(i, c)| ((i32::from(c.rx), i32::from(c.ry)), i))
        .collect();
    let mut board = Canvas {
        ids: stock.input.ids,
        stock,
        field: PlayfieldBounds::from_map_header(&map.header),
        used: vec![0; map.cells.len()],
        map,
        cells,
        seed: s.seed,
        op: 0,
        decks: BTreeSet::new(),
    };
    for (i, patch) in s.terrain.iter().enumerate() {
        board.op += 1;
        board
            .patch(patch)
            .with_context(|| format!("terrain[{i}]"))?;
    }
    for (i, road) in s.roads.iter().enumerate() {
        board.op += 1;
        board.road(road).with_context(|| format!("roads[{i}]"))?;
    }
    // Match the authored-map loader, including slope smoothing. Every
    // painted tile was validated above. The emitted cells are checked again.
    apply_load_recalc_sweeps(
        &mut board.map.cells,
        &LatConfig::from_tile_ids(&board.ids),
        SlopeFixupConfig::from_tile_ids(&board.ids),
        &mut |tile, sub| {
            stock
                .block(tile)
                .ok()
                .and_then(|b| b.subtiles.get(usize::from(sub)))
                .and_then(Option::as_ref)
                .map_or(0, |s| s.slope)
        },
    );
    Ok(())
}

struct Canvas<'a> {
    map: &'a mut MapFile,
    stock: &'a Catalog,
    ids: rmg::TileIds,
    field: PlayfieldBounds,
    cells: BTreeMap<(i32, i32), usize>,
    used: Vec<usize>,
    decks: BTreeSet<usize>,
    seed: u16,
    op: usize,
}

fn bounds(rect: [u16; 4]) -> Result<[i32; 4]> {
    let [x, y, w, h] = rect.map(i32::from);
    ensure!(
        (1..=224).contains(&w) && (1..=224).contains(&h),
        "invalid rect {rect:?}"
    );
    Ok([x, y, x + w - 1, y + h - 1])
}

impl Canvas<'_> {
    fn index(&self, x: i32, y: i32) -> Result<usize> {
        self.cells
            .get(&(x, y))
            .copied()
            .with_context(|| format!("cell {x},{y} outside diamond"))
    }

    fn set(&mut self, x: i32, y: i32, tile: i32, k: usize, level: u8) -> Result<()> {
        let i = self.index(x, y)?;
        ensure!(
            self.used[i] == 0 || self.used[i] == self.op,
            "overlap at {x},{y}"
        );
        let sub = self
            .stock
            .block(tile)?
            .subtiles
            .get(k)
            .copied()
            .flatten()
            .with_context(|| format!("invalid TMP {tile}/{k}"))?;
        let z = level
            .checked_add(sub.height)
            .filter(|z| *z <= 14)
            .context("stamp exceeds level 14")?;
        ensure!(
            self.field
                .contains_height_aware_packed(x, y, z as i8, sub.slope),
            "stamp leaves playable bounds at {x},{y}"
        );
        let c = &mut self.map.cells[i];
        c.tile_index = tile;
        c.sub_tile = k as u8;
        c.z = z;
        self.used[i] = self.op;
        Ok(())
    }

    fn stamp(&mut self, x: i32, y: i32, tile: i32, level: u8) -> Result<()> {
        let b = self.stock.block(tile)?;
        for (i, sub) in b.subtiles.iter().enumerate() {
            if sub.is_some() {
                self.set(
                    x + i as i32 % b.width,
                    y + i as i32 / b.width,
                    tile,
                    i,
                    level,
                )?;
            }
        }
        Ok(())
    }

    fn variant(&self, x: i32, y: i32, n: i32) -> i32 {
        // Coordinate hashing lets an edit to a different region leave this
        // region byte-stable, without consuming the simulation's RNG.
        let mut t = (x as u32).wrapping_mul(0x9E3779B1)
            ^ (y as u32).wrapping_mul(0x85EBCA77)
            ^ u32::from(self.seed);
        t = (t ^ (t >> 16)).wrapping_mul(0x7FEB352D);
        ((t ^ (t >> 15)) % n as u32) as i32
    }

    fn patch(&mut self, p: &Patch) -> Result<()> {
        match *p {
            Patch::Template {
                at: [x, y],
                tile,
                level,
            } => {
                ensure!(level <= 12, "template level must be 0..12");
                self.stamp(x.into(), y.into(), tile.into(), level)
            }
            Patch::Water { rect } => self.water(bounds(rect)?),
            Patch::Hill { rect, levels } => self.hill(bounds(rect)?, levels),
            Patch::Plateau { rect, ref ramps } => self.plateau(bounds(rect)?, ramps),
            Patch::Pave { rect }
            | Patch::Green { rect }
            | Patch::Rough { rect }
            | Patch::Sand { rect } => {
                let tile = match p {
                    Patch::Pave { .. } => self.ids.pave,
                    Patch::Green { .. } => self.ids.green,
                    Patch::Sand { .. } => self.ids.sand,
                    _ => self.ids.rough,
                };
                ensure!(tile >= 0, "theater lacks that ground type");
                let [l, t, r, b] = bounds(rect)?;
                let block = self.stock.block(tile)?;
                ensure!(
                    (block.width, block.height) == (1, 1),
                    "expected a LAT base tile"
                );
                for x in l..=r {
                    for y in t..=b {
                        self.set(x, y, tile, 0, 0)?;
                    }
                }
                Ok(())
            }
        }
    }

    fn water(&mut self, [l, t, r, b]: [i32; 4]) -> Result<()> {
        ensure!(
            r - l >= 4 && b - t >= 4,
            "water needs a minimum 5x5 rect and one clear cell outside"
        );
        let water = self.ids.water_base;
        let shore = self.ids.shore;
        ensure!(water >= 0 && shore >= 0, "theater lacks water or shoreline");
        for y in t + 1..b {
            for x in l + 1..r {
                let tile = water + self.variant(x / 2, y / 2, 6);
                let sub = self.stock.block(tile)?;
                let k = (x % sub.width) + (y % sub.height) * sub.width;
                self.set(x, y, tile, k as usize, 0)?;
            }
        }
        // The four convex corners each cover a 2x2 block. Piece numbers
        // in the theater are one-based. The outer strip is the dry bank.
        for (x, y, piece) in [
            (l - 1, t - 1, 33),
            (r, t - 1, 39),
            (l - 1, b, 35),
            (r, b, 37),
        ] {
            self.stamp(x, y, shore + piece - 1, 0)?;
        }
        for (side, fixed, start, end, first) in [
            (Side::N, t - 1, l + 1, r, 1),
            (Side::S, b, l + 1, r, 17),
            (Side::W, l - 1, t + 1, b, 9),
            (Side::E, r, t + 1, b, 25),
        ] {
            let mut i = start;
            while i < end {
                let (x, y) = if matches!(side, Side::N | Side::S) {
                    (i, fixed)
                } else {
                    (fixed, i)
                };
                let last = i + 1 == end;
                let piece = first + if last { 3 } else { self.variant(x, y, 3) };
                self.stamp(x, y, shore + piece - 1, 0)?;
                i += if last { 1 } else { 2 };
            }
        }
        // Empty or redirected theater sets can still resolve to an
        // apparently valid adjacent TMP. Check the actual written surface.
        for y in t..=b {
            for x in l..=r {
                let c = &self.map.cells[self.index(x, y)?];
                let expected = if x == l || x == r || y == t || y == b {
                    LandType::Beach
                } else {
                    LandType::Water
                };
                ensure!(
                    self.stock.terrain(c)? == (expected, 0) && c.z == 0,
                    "water or coast template has the wrong land type at {x},{y}"
                );
            }
        }
        Ok(())
    }

    fn slope(&mut self, x: i32, y: i32, slope: u8, z: u8) -> Result<()> {
        let tile = if slope == 0 {
            self.ids.clear
        } else {
            ensure!(self.ids.ramp_base >= 0, "missing slopes in theater");
            rmg::phases::ramp::ramp_tile(self.ids.ramp_base, slope)
        };
        ensure!(
            self.stock.block(tile)?.subtiles[0].is_some_and(|sub| sub.slope == slope),
            "unexpected slope in tile {tile}"
        );
        self.set(x, y, tile, 0, z)
    }

    fn hill(&mut self, [l, t, r, b]: [i32; 4], levels: u8) -> Result<()> {
        ensure!(
            (1..=4).contains(&levels) && (r - l).min(b - t) >= 2 * i32::from(levels) + 1,
            "hill requires levels 1..4 and sides >= 2*levels+2"
        );
        let vertex = |x: i32, y: i32| {
            [x - l, r + 1 - x, y - t, b + 1 - y, i32::from(levels)]
                .into_iter()
                .min()
                .unwrap_or(0) as u8
        };
        // NW,NE,SE,SW as in corner_heights. Shared vertices guarantee
        // adjacent TMP faces meet. This profile only needs one-level ramps.
        const SLOPES: [u8; 16] = [0, 7, 8, 4, 5, 18, 1, 12, 6, 3, 17, 11, 2, 10, 9, 0];
        for y in t..=b {
            for x in l..=r {
                let h = [
                    vertex(x, y),
                    vertex(x + 1, y),
                    vertex(x + 1, y + 1),
                    vertex(x, y + 1),
                ];
                let z = h[0].min(h[1]).min(h[2]).min(h[3]);
                let mask = h
                    .into_iter()
                    .enumerate()
                    .fold(0usize, |m, (i, v)| m | ((v - z) as usize) << i);
                self.slope(x, y, SLOPES[mask], z)?;
            }
        }
        Ok(())
    }

    fn plateau(&mut self, [l, t, r, b]: [i32; 4], ramps: &[Side]) -> Result<()> {
        ensure!(r - l >= 11 && b - t >= 11, "plateau must be at least 12x12");
        let sides: BTreeSet<_> = ramps.iter().copied().collect();
        ensure!(
            !ramps.is_empty() && ramps.len() == sides.len(),
            "provide 1..4 distinct ramp sides"
        );
        let cliff = i32::from(self.ids.cliffs.cliff_set.context("theater lacks cliffs")?);
        let cx = (l + r + 1) / 2;
        let cy = (t + b + 1) / 2;
        for x in l..=r {
            for y in t..=b {
                self.slope(x, y, 0, 4)?;
            }
        }
        for (x, y, piece) in [
            (l, t, 29),
            (r, t, 22),
            (l, b, 2),
            (r, b, 9),
            (r + 1, b + 1, 12),
        ] {
            self.stamp(x, y, cliff + piece - 1, 0)?;
        }
        // Draw in one- or two-cell runs. Leave the eight-cell openings
        // for ramp end pieces and their two central lanes.
        for (side, fixed, first, last, center, piece) in [
            (Side::N, t, l + 1, r, cx, 23),
            (Side::S, b, l + 1, r, cx, 5),
            (Side::W, l, t + 1, b, cy, 35),
            (Side::E, r, t + 1, b, cy, 15),
        ] {
            let skip = |i| sides.contains(&side) && (center - 4..center + 4).contains(&i);
            let mut i = first;
            while i < last {
                if skip(i) {
                    i += 1;
                    continue;
                }
                let single = i + 1 == last || skip(i + 1);
                let (x, y) = if matches!(side, Side::N | Side::S) {
                    (i, fixed)
                } else {
                    (fixed, i)
                };
                let offset = if single { 3 } else { self.variant(x, y, 3) };
                self.stamp(x, y, cliff + piece + offset - 1, 0)?;
                i += if single { 1 } else { 2 };
            }
        }
        for side in sides {
            let base = self.ids.slope_set_pieces;
            ensure!(base >= 0, "theater lacks ramp caps");
            let (x, y, slope, offsets) = match side {
                Side::S => (
                    cx - 1,
                    b - 1,
                    4,
                    &[(cx - 4, b - 1, 0), (cx + 1, b - 1, 1)][..],
                ),
                Side::E => (
                    r - 1,
                    cy - 1,
                    3,
                    &[(r - 1, cy - 4, 3), (r - 1, cy + 1, 2)][..],
                ),
                Side::N => (
                    cx - 1,
                    t - 2,
                    2,
                    &[(cx - 4, t - 2, 4), (cx + 1, t - 2, 5), (cx + 2, t, 6)][..],
                ),
                Side::W => (
                    l - 2,
                    cy - 1,
                    1,
                    &[(l - 2, cy - 4, 7), (l - 2, cy + 1, 8), (l, cy + 2, 9)][..],
                ),
            };
            for &(u, v, offset) in offsets {
                self.stamp(u, v, base + offset, 0)?;
            }
            for step in 0..4 {
                for lane in 0..2 {
                    let (dx, dy) = if matches!(side, Side::N | Side::S) {
                        (lane, step)
                    } else {
                        (step, lane)
                    };
                    let z = if matches!(side, Side::S | Side::E) {
                        3 - step
                    } else {
                        step
                    };
                    self.slope(x + dx, y + dy, slope, z as u8)?;
                }
            }
        }
        Ok(())
    }

    fn road(&mut self, road: &Road) -> Result<()> {
        let [x, y] = road.from.map(i32::from);
        let [u, v] = road.to.map(i32::from);
        ensure!(
            (x == u) ^ (y == v),
            "road must follow one of the two cell axes"
        );
        let ew = y == v;
        let (first, last) = if ew {
            (x.min(u), x.max(u))
        } else {
            (y.min(v), y.max(v))
        };
        ensure!(last - first <= 480, "road too long");
        let at = |i, lane| {
            if ew {
                (i, y + lane - 1)
            } else {
                (x + lane - 1, i)
            }
        };
        ensure!(self.ids.paved_roads >= 0, "theater lacks paved roads");
        let tile = self.ids.paved_roads + i32::from(!ew);
        let block = self.stock.block(tile)?;
        ensure!(
            (block.width, block.height) == if ew { (1, 3) } else { (3, 1) },
            "invalid paved road template"
        );
        let mut crossing = Vec::new();
        let mut wet = false;
        for i in first..=last {
            let mut water = 0;
            for lane in 0..3 {
                let (dx, dy) = at(i, lane);
                let k = self.index(dx, dy)?;
                let c = &self.map.cells[k];
                ensure!(
                    !self.decks.contains(&k)
                        && c.z == 0
                        && self.field.contains_geometry_packed(dx, dy),
                    "road outside flat terrain or overlaps a bridge at {dx},{dy}"
                );
                let lake = self.ids.water_base >= 0 && self.ids.is_water(c.tile_index);
                if lake || self.ids.shore >= 0 && self.ids.is_shore_piece(c.tile_index) {
                    water += 1;
                    wet |= lake && self.stock.terrain(c)?.0 == LandType::Water;
                } else {
                    ensure!(self.used[k] == 0, "road overlaps terrain at {dx},{dy}");
                }
            }
            ensure!(
                water == 0 || water == 3,
                "bridge requires square banks at section {i}"
            );
            if water == 3 {
                crossing.push(i);
            }
        }
        let span = if road.bridge {
            let start = *crossing
                .first()
                .context("bridge requires one water crossing")?
                - 1;
            let end = *crossing.last().context("missing far bank")? + 1;
            ensure!(
                wet && start > first && end < last && (end - start - 1) as usize == crossing.len(),
                "bridge requires one water crossing, one clear bank and an approach on both sides"
            );
            Some((start, end))
        } else {
            ensure!(crossing.is_empty(), "road crosses water. Set bridge=true");
            None
        };
        for i in first..=last {
            if let Some((start, end)) = span.filter(|&(a, b)| a <= i && i <= b) {
                // Same low-deck IDs, end caps and transverse frame order as
                // rmg::phases::bridge_deck. A bridge keeps its water TMP.
                let (lo, mid, hi) = if ew {
                    (0x5E, 0x4A, 0x5C)
                } else {
                    (0x60, 0x53, 0x62)
                };
                let id = if i == start {
                    lo
                } else if i == end {
                    hi
                } else {
                    mid + i % 4
                };
                for lane in 0..3 {
                    let (dx, dy) = at(i, lane);
                    let k = self.index(dx, dy)?;
                    self.decks.insert(k);
                    self.map.overlays.push(OverlayEntry {
                        rx: dx as u16,
                        ry: dy as u16,
                        overlay_id: id as u8,
                        frame: lane as u8,
                    });
                }
            } else {
                let (dx, dy) = at(i, 0);
                self.stamp(dx, dy, tile, 0)?;
                for lane in 0..3 {
                    let (x, y) = at(i, lane);
                    let c = &self.map.cells[self.index(x, y)?];
                    ensure!(
                        self.stock.terrain(c)? == (LandType::Road, 0)
                            && c.z == 0
                            && self.stock.ground(LandType::Road).0,
                        "road template is not traversable road at {x},{y}"
                    );
                }
            }
        }
        Ok(())
    }
}
