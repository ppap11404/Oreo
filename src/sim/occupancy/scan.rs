//! Conservative broad phase for the immutable portion of a threat batch.
//!
//! The grid remains the only owner of the lists, their order and the filled
//! bits. One tile summarizes eight rows and eight columns on each populated
//! plane. A hit only authorizes reading the original list; it never picks an
//! object, changes bridge priority or bypasses a target gate.

use super::{CellMap, CellOccupancy, CellOccupant, InternedId, MovementLayer, OccupancyGrid};
use crate::map::resolved_terrain::ResolvedTerrainGrid;
use crate::sim::entity_store::EntityStore;

const TILE: usize = 8;
const HOUSES: usize = 63;
const UNKNOWN: u64 = 1 << HOUSES;
const EMPTY_TAG: u8 = u8::MAX;
const DIRECT_LIMIT: usize = 16_384;
// Tiny maps and isolated patrol lookups should not build a full index.
const MIN_CELLS: usize = 512;
const MIN_BATCH: usize = 16;

#[derive(Default)]
pub(super) struct Cache {
    index: Option<Box<Index>>,
    last_answered: usize,
    retry_after: u8,
}

// Poor selectivity never discards a dirty tile. Retry after this many
// *busy* passes, not every tick that happens to change ownership.
const MIXED_RETRY: u8 = 31;

impl Clone for Cache {
    fn clone(&self) -> Self {
        // A cloned world has its own entity store and must publish afresh.
        Self::default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    layout: u64,
    owners: u64,
    generation: u64,
    live: usize,
}

impl Stamp {
    #[inline]
    fn read(grid: &OccupancyGrid, entities: &EntityStore) -> Self {
        Self {
            layout: entities.slot_layout_version(),
            owners: entities.owner_changes(),
            generation: grid.generation(),
            live: entities.len(),
        }
    }
}

/// Never use an interned string index as a shift count or unbounded length.
#[derive(Default)]
struct Houses {
    direct: Vec<u8>,
    by_tag: Vec<InternedId>,
}

impl Houses {
    #[inline]
    fn bit(&mut self, owner: InternedId) -> u64 {
        let id = owner.index() as usize;
        if id < DIRECT_LIMIT {
            if let Some(&tag) = self.direct.get(id)
                && tag != EMPTY_TAG
            {
                return 1 << tag;
            }
        } else if let Some(tag) = self.by_tag.iter().position(|&other| other == owner) {
            return 1 << tag;
        }
        let tag = self.by_tag.len();
        if tag >= HOUSES {
            return UNKNOWN;
        }
        self.by_tag.push(owner);
        if id < DIRECT_LIMIT {
            if self.direct.len() <= id {
                self.direct.resize(id + 1, EMPTY_TAG);
            }
            self.direct[id] = tag as u8;
        }
        1 << tag
    }

    #[inline]
    fn member(&mut self, entities: &EntityStore, occupant: &CellOccupant) -> u64 {
        // A stale, absent or foreign hint can never prove that a cell is
        // friendly. Validate the stable id as well as the generation.
        let Some(slot) = occupant.slot else {
            return UNKNOWN;
        };
        if entities.live_slot_at(slot.index()) != Some((slot, occupant.entity_id)) {
            return UNKNOWN;
        }
        self.bit(entities.owner_at(slot))
    }
}

#[derive(Default)]
struct Plane {
    rows: [u64; TILE],
    cols: [u64; TILE],
}

impl Plane {
    #[inline]
    fn include(&mut self, x: usize, y: usize, mask: u64) {
        // A mixed list must be walked even if one of its owners is allied.
        let bit = if mask.is_power_of_two() {
            mask
        } else {
            UNKNOWN
        };
        self.rows[y % TILE] |= bit;
        self.cols[x % TILE] |= bit;
    }

    #[inline]
    fn segment<const COLUMN: bool>(&self, offset: usize) -> u64 {
        if COLUMN {
            self.cols[offset]
        } else {
            self.rows[offset]
        }
    }
}

#[derive(Default)]
struct Tile {
    ground: Plane,
    bridge: Option<Box<Plane>>,
}

impl Tile {
    #[inline]
    fn include(
        &mut self,
        x: usize,
        y: usize,
        cell: &CellOccupancy,
        entities: &EntityStore,
        houses: &mut Houses,
    ) {
        let mut ground = 0;
        let mut bridge = 0;
        for member in cell.as_slice() {
            match member.layer {
                MovementLayer::Ground => ground |= houses.member(entities, member),
                MovementLayer::Bridge => bridge |= houses.member(entities, member),
                // The air tracker has a separate walk. An exceptional
                // retained membership is not proof of an empty cell.
                MovementLayer::Air | MovementLayer::Underground => {
                    ground = UNKNOWN;
                    bridge = UNKNOWN;
                    break;
                }
            }
        }
        if ground != 0 {
            self.ground.include(x, y, ground);
        }
        if bridge != 0 {
            self.bridge
                .get_or_insert_with(Box::default)
                .include(x, y, bridge);
        }
    }

    #[inline]
    fn segment<const COLUMN: bool>(&self, offset: usize) -> u64 {
        // The exact walk reads the bridge list when non-empty and otherwise
        // the ground list. Taking their union can add work but never lose it.
        let ground = self.ground.segment::<COLUMN>(offset);
        match &self.bridge {
            Some(bridge) => ground | bridge.segment::<COLUMN>(offset),
            None => ground,
        }
    }
}

struct Index {
    origin: std::sync::Arc<()>,
    shift: u8,
    tiles: Vec<Tile>,
    dirty: Vec<u64>,
    houses: Houses,
    stamp: Stamp,
    published: bool,
    selective: bool,
    #[cfg(all(test, tests_sim_h_o))]
    work: (bool, usize),
}

impl Index {
    fn new(shift: u8, stamp: Stamp, entities: &EntityStore) -> Box<Self> {
        let count = (1usize << (2 * shift)) / (TILE * TILE);
        let mut tiles = Vec::with_capacity(count);
        tiles.resize_with(count, Tile::default);
        Box::new(Self {
            shift,
            tiles,
            dirty: vec![0; count.div_ceil(64)],
            houses: Houses::default(),
            origin: entities.scan_origin().clone(),
            stamp,
            published: false,
            selective: false,
            #[cfg(all(test, tests_sim_h_o))]
            work: (false, 0),
        })
    }

    #[inline]
    fn tile_index(&self, x: usize, y: usize) -> usize {
        (x / TILE) * ((1usize << self.shift) / TILE) + (y / TILE)
    }

    /// A mask saves little work on interleaved armies and would still
    /// resolve every represented alliance for every attacker. Estimate
    /// selectivity once per changed batch, never from wall-clock timing.
    /// Take at most 128 evenly spaced tiles with varying row offsets.
    /// A poor sample only selects the ordinary, exact walk.
    fn useful(&self) -> bool {
        let mut separated = 0;
        let mut nonempty = 0;
        let step = self.tiles.len().div_ceil(128).max(1);
        for (i, group) in self.tiles.chunks(step).enumerate() {
            let tile = &group[(i * 37) % group.len()];
            let mut owners = 0;
            for offset in 0..TILE {
                owners |= tile.segment::<false>(offset);
            }
            if owners != 0 {
                nonempty += 1;
                separated += usize::from(owners != UNKNOWN && owners.is_power_of_two());
            }
        }
        nonempty > 0 && separated * 2 >= nonempty
    }

    fn rebuild(&mut self, grid: &CellMap<CellOccupancy>, entities: &EntityStore, fresh: bool) {
        if !fresh {
            self.houses.direct.clear();
            self.houses.by_tag.clear();
            self.dirty.fill(0);
            for tile in &mut self.tiles {
                *tile = Tile::default();
            }
        }
        // Iteration is the cell map's stable x/y order, not Entity.position.
        for ((x, y), cell) in grid.iter() {
            let (x, y) = (usize::from(x), usize::from(y));
            let index = self.tile_index(x, y);
            self.tiles[index].include(x, y, cell, entities, &mut self.houses);
        }
        #[cfg(all(test, tests_sim_h_o))]
        {
            self.work = (true, self.tiles.len());
        }
    }

    /// Recompute each dirty tile just once from the final lists. Clearing a
    /// single departed owner's bit would lose other occupants of the segment.
    fn refresh(&mut self, grid: &CellMap<CellOccupancy>, entities: &EntityStore, filled: &[u64]) {
        let blocks = (1usize << self.shift) / TILE;
        for (word, bits) in self.dirty.iter_mut().enumerate() {
            let mut pending = std::mem::take(bits);
            while pending != 0 {
                let at = word * 64 + pending.trailing_zeros() as usize;
                pending &= pending - 1;
                let x0 = at / blocks * TILE;
                let y0 = at % blocks * TILE;
                let tile = &mut self.tiles[at];
                tile.ground = Plane::default();
                if let Some(bridge) = tile.bridge.as_deref_mut() {
                    *bridge = Plane::default();
                }
                for x in x0..x0 + TILE {
                    // x-major and y0 aligned to 8: one byte, never split.
                    let base = (x << self.shift) | y0;
                    let mut column = (filled[base >> 6] >> (base & 63)) as u8;
                    while column != 0 {
                        let dy = column.trailing_zeros() as usize;
                        column &= column - 1;
                        if let Some(cell) = grid.get_dense_slot(base + dy) {
                            tile.include(x, y0 + dy, cell, entities, &mut self.houses);
                        }
                    }
                }
                if tile.bridge.as_ref().is_some_and(|b| b.rows == [0; TILE]) {
                    tile.bridge = None;
                }
                #[cfg(all(test, tests_sim_h_o))]
                {
                    self.work.1 += 1;
                }
            }
        }
    }
}

impl Cache {
    #[inline]
    pub(super) fn note(&mut self, rx: u16, ry: u16) {
        let Some(index) = self.index.as_deref_mut() else {
            return;
        };
        index.published = false;
        let (x, y) = (usize::from(rx), usize::from(ry));
        if (x | y) < (1usize << index.shift) {
            let at = index.tile_index(x, y);
            index.dirty[at >> 6] |= 1 << (at & 63);
        }
        // Growth changes shift, forcing a rebuild. Outside keys disable all
        // dense scans until removed; the dirty dense tiles remain queued.
    }
}

impl OccupancyGrid {
    /// The logic list also contains sleeping units, dead records and
    /// unrelated objects. Only the answers actually produced by a recent
    /// turn pass give a useful estimate. A cold or cloned world walks the
    /// ordinary lists once. Estimates never decide which targets qualify.
    pub(crate) fn prepare_turn_scans(
        &mut self,
        entities: &EntityStore,
        terrain: Option<&ResolvedTerrainGrid>,
        objects: usize,
    ) {
        let requests = self.scan.last_answered.min(objects);
        let minimum = MIN_BATCH.max(self.cells.len().div_ceil(64));
        if requests < minimum || self.scan.retry_after != 0 {
            self.finish_threat_scans();
            if requests >= minimum {
                self.scan.retry_after -= 1;
            }
            return;
        }
        self.prepare_threat_scans(entities, terrain, requests);
        if self
            .scan
            .index
            .as_deref()
            .is_some_and(|i| i.published && !i.selective)
        {
            self.scan.retry_after = MIXED_RETRY;
        }
    }

    pub(crate) fn finish_turn_scans(&mut self, answered: usize) {
        self.finish_threat_scans();
        self.scan.last_answered = answered;
    }

    /// Publish derived masks immediately before the immutable scan window.
    /// A write invalidates the publication even if it is later undone.
    pub(crate) fn prepare_threat_scans(
        &mut self,
        entities: &EntityStore,
        terrain: Option<&ResolvedTerrainGrid>,
        requests: usize,
    ) {
        self.finish_threat_scans();
        if requests == 0
            || self.cells.len() < MIN_CELLS
            || !terrain.is_some_and(ResolvedTerrainGrid::is_regular)
        {
            return;
        }
        let Some((_, shift, _)) = self.cells.dense_filled() else {
            return;
        };
        let stamp = Stamp::read(self, entities);
        if requests < MIN_BATCH && !self.scan.index.as_ref().is_some_and(|i| i.stamp == stamp) {
            return;
        }
        if self
            .scan
            .index
            .as_deref()
            .is_some_and(|i| !std::sync::Arc::ptr_eq(&i.origin, entities.scan_origin()))
        {
            self.scan.index = None;
            self.synced_layout = None;
        }
        self.sync_entity_slots(entities);
        let Some((_, _, filled)) = self.cells.dense_filled() else {
            return;
        };
        let new = self
            .scan
            .index
            .as_ref()
            .is_none_or(|index| index.shift != shift);
        if new {
            self.scan.index = Some(Index::new(shift, stamp, entities));
        }
        let Some(index) = self.scan.index.as_deref_mut() else {
            return;
        };
        #[cfg(all(test, tests_sim_h_o))]
        {
            index.work = (false, 0);
        }
        // Transfers and slot reuse need not touch any cell. A removal
        // without a membership edit can leave an unresolved retained id.
        if new
            || stamp.owners != index.stamp.owners
            || stamp.layout != index.stamp.layout
            || (stamp.live != index.stamp.live && stamp.generation == index.stamp.generation)
        {
            index.rebuild(&self.cells, entities, new);
            index.selective = index.useful();
        } else if stamp.generation != index.stamp.generation {
            index.refresh(&self.cells, entities, filled);
            index.selective = index.useful();
        }
        index.stamp = stamp;
        index.published = true;
    }

    pub(crate) fn finish_threat_scans(&mut self) {
        if let Some(index) = self.scan.index.as_deref_mut() {
            index.published = false;
        }
    }

    /// Use the ordinary scan if most sampled tiles mix multiple owners.
    #[inline]
    pub(crate) fn scan_filter(
        &self,
        entities: &EntityStore,
        is_ally: impl FnMut(InternedId) -> bool,
    ) -> Option<ThreatFilter<'_>> {
        if !self.scan.index.as_deref()?.selective {
            return None;
        }
        self.threat_filter(entities, is_ally)
    }

    /// Resolve diplomacy for this scanner and this read. Unknown owners and
    /// mixed cells are never eliminated. No alliance result is cached.
    #[inline]
    pub(crate) fn threat_filter(
        &self,
        entities: &EntityStore,
        mut is_ally: impl FnMut(InternedId) -> bool,
    ) -> Option<ThreatFilter<'_>> {
        let index = self.scan.index.as_deref()?;
        if !index.published
            || index.stamp != Stamp::read(self, entities)
            || !std::sync::Arc::ptr_eq(&index.origin, entities.scan_origin())
        {
            return None;
        }
        let (_, _, filled) = self.cells.dense_filled()?;
        let mut possible = UNKNOWN;
        for (tag, &house) in index.houses.by_tag.iter().enumerate() {
            if !is_ally(house) {
                possible |= 1 << tag;
            }
        }
        Some(ThreatFilter {
            index,
            possible,
            filled,
            grid: &self.cells,
        })
    }
}

pub(crate) struct ThreatFilter<'a> {
    index: &'a Index,
    possible: u64,
    filled: &'a [u64],
    grid: &'a CellMap<CellOccupancy>,
}

impl ThreatFilter<'_> {
    #[inline]
    fn may_hit<const COLUMN: bool>(&self, x: usize, y: usize) -> bool {
        let tile = &self.index.tiles[self.index.tile_index(x, y)];
        let offset = if COLUMN { x % TILE } else { y % TILE };
        tile.segment::<COLUMN>(offset) & self.possible != 0
    }

    /// Caller has proved both complete spans to be real dense interior
    /// cells. Interleave north then south for each x, even at a tile seam.
    #[inline]
    pub(crate) fn rows(
        &self,
        [first, last]: [u16; 2],
        [north, south]: [u16; 2],
        mut visit: impl FnMut(u16, u16, &CellOccupancy),
    ) {
        let mut x = usize::from(first);
        let end = usize::from(last) + 1;
        while x < end {
            let stop = ((x | (TILE - 1)) + 1).min(end);
            let n = self.may_hit::<false>(x, usize::from(north));
            let s = self.may_hit::<false>(x, usize::from(south));
            if n || s {
                for rx in x..stop {
                    let base = rx << self.index.shift;
                    let a = base | usize::from(north);
                    let b = base | usize::from(south);
                    if n && self.filled[a >> 6] & (1 << (a & 63)) != 0
                        && let Some(cell) = self.grid.get_dense_slot(a)
                    {
                        visit(rx as u16, north, cell);
                    }
                    if s && self.filled[b >> 6] & (1 << (b & 63)) != 0
                        && let Some(cell) = self.grid.get_dense_slot(b)
                    {
                        visit(rx as u16, south, cell);
                    }
                }
            }
            x = stop;
        }
    }

    /// Restrict a single word of the original clipped column bitset.
    /// The caller still interleaves west and east in set-bit order.
    #[inline]
    pub(crate) fn column(&self, x: u16, word: usize, mut occupied: u64) -> u64 {
        let mut keep = 0;
        while occupied != 0 {
            let offset = occupied.trailing_zeros() as usize & !(TILE - 1);
            let byte = 0xffu64 << offset;
            if self.may_hit::<true>(usize::from(x), word * 64 + offset) {
                keep |= occupied & byte;
            }
            occupied &= !byte;
        }
        keep
    }
}

#[cfg(all(test, tests_sim_h_o))]
mod tests;
