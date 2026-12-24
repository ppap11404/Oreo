//! Per-cell mutable smudge state — runtime craters, scorch marks, and pre-placed map decals.
//!
//! Seeded from the map's [Smudge] section at sim init, mutated by the smudge
//! dispatcher during combat.
//!
//! Dependency rules: depends on rules/, map/, and other sim/ modules.
//! Never depends on render/, ui/, audio/, net/.

use crate::map::cell_index::NativeCellIdentity;
use crate::map::map_file::MapSmudgeEntry;
use crate::map::resolved_terrain::{NativeCellQuery, ResolvedTerrainGrid};
use crate::rules::smudge_type::SmudgeTypeRegistry;
use crate::sim::occupancy::OccupancyGrid;
use crate::sim::overlay_grid::OverlayGrid;
use crate::sim::rng::SimRng;
use crate::util::synced::{ChunkedVec, Synced};
use std::collections::BTreeMap;
use std::hash::Hash;

/// Runtime SmudgeClass identity, independently retained until the shared
/// deferred destructor. Smudge marks are CellClass state, not this lifetime.
/// Full native6B4A50/6B4BE0/6B4FA0 comparison:
/// tools/spatial_oracle/building_death_anims_joined_stock_smudges.json.
#[derive(Debug, Clone, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) struct SmudgeObject {
    stable_id: u64,
    native_unique_id: i32,
    type_id: u16,
    location: SimCoord,
    object_alive: bool,
    in_limbo: bool,
}

impl SmudgeObject {
    pub(crate) fn stable_id(&self) -> u64 {
        self.stable_id
    }
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn native_unique_id(&self) -> i32 {
        self.native_unique_id
    }
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn type_id(&self) -> u16 {
        self.type_id
    }
    pub(crate) fn location(&self) -> SimCoord {
        self.location
    }
    pub(crate) fn object_alive(&self) -> bool {
        self.object_alive
    }
    pub(crate) fn in_limbo(&self) -> bool {
        self.in_limbo
    }
    // ObjectCtor5F3900's Health255 is unchanged by Smudge Mark/UnInit/dtor.
    pub(crate) fn health(&self) -> i32 {
        255
    }
}

/// Split borrows of the existing ID owners at one runtime constructor. The
/// dispatch commits exactly one producer request, which can construct at most
/// one Smudge. Simulation then runs the common UnInit callbacks at once
/// (`commit_smudge_request_inline`), or, for an anim's Middle, after the
/// anim's turn ([`crate::sim::anim_class::AnimFollowUp::RetireSmudge`]).
pub(crate) struct SmudgeConstruction<'a> {
    stable_ids: &'a mut crate::sim::world::StableIdCursor,
    entities: &'a crate::sim::entity_store::EntityStore,
    native_ids: &'a mut Option<crate::sim::native_identity::NativeUniqueIdCursor>,
    scenario_init_priority: bool,
    constructed_id: Option<u64>,
}

impl<'a> SmudgeConstruction<'a> {
    pub(crate) fn new(
        stable_ids: &'a mut crate::sim::world::StableIdCursor,
        entities: &'a crate::sim::entity_store::EntityStore,
        native_ids: &'a mut Option<crate::sim::native_identity::NativeUniqueIdCursor>,
        scenario_init_priority: bool,
    ) -> Self {
        Self {
            stable_ids,
            entities,
            native_ids,
            scenario_init_priority,
            constructed_id: None,
        }
    }

    pub(crate) fn constructed_id(&self) -> Option<u64> {
        self.constructed_id
    }

    fn construct(&mut self, grid: &mut SmudgeGrid, type_id: u16, location: SimCoord) {
        assert!(
            self.constructed_id.is_none(),
            "one smudge per producer request"
        );
        let stable_id = self.stable_ids.allocate(self.entities);
        let native_unique_id =
            crate::sim::native_identity::NativeUniqueIdCursor::assign_runtime(self.native_ids);
        let previous = grid.objects.insert(
            stable_id,
            SmudgeObject {
                stable_id,
                native_unique_id,
                type_id,
                location,
                object_alive: true,
                in_limbo: false,
            },
        );
        assert!(previous.is_none(), "Smudge {stable_id} already exists");
        self.constructed_id = Some(stable_id);
    }
}

/// Smudge category — Burn for scorches, Crater for explosion craters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmudgeKind {
    Burn,
    Crater,
}

/// Per-cell smudge slot.
///
/// `type_id` indexes into SmudgeTypeRegistry. None = no smudge on this cell.
/// `frame_offset` is native Cell+11F: the low byte of `y * Width + x`.
/// Removal and drawing decode it with the current signed type Width. It can
/// wrap to zero inside a large footprint; no separately saved origin owns it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub struct SmudgeCell {
    pub type_id: Option<u16>,
    pub frame_offset: u8,
}

/// Per-cell smudge grid. Flat Vec indexed by `ry * width + rx`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SmudgeGrid {
    width: u16,
    height: u16,
    /// Synced in chunks into the presentation copy (docs/en/sim-thread.md).
    cells: ChunkedVec<SmudgeCell>,
    /// Generic Object/SmudgeClass vector membership lasts through UnInit.
    /// Never joins Logic; scalar destruction removes only the object.
    objects: Synced<BTreeMap<u64, SmudgeObject>>,
    /// Cells mutated this tick — drained per tick by the render-update path.
    /// Not part of game state; never serialized.
    #[serde(skip, default)]
    dirty_cells: Vec<(u16, u16)>,
}

impl SmudgeGrid {
    pub fn new(width: u16, height: u16) -> Self {
        let count: usize = width as usize * height as usize;
        Self {
            width,
            height,
            cells: ChunkedVec::filled(SmudgeCell::default(), count),
            objects: Synced::default(),
            dirty_cells: Vec::new(),
        }
    }

    pub fn width(&self) -> u16 {
        self.width
    }
    pub fn height(&self) -> u16 {
        self.height
    }

    pub(crate) fn objects(&self) -> impl Iterator<Item = (u64, &SmudgeObject)> {
        self.objects.iter().map(|(&id, object)| (id, object))
    }

    pub(crate) fn object(&self, id: u64) -> Option<&SmudgeObject> {
        self.objects.get(&id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn object_count(&self) -> usize {
        self.objects.len()
    }

    /// ObjectUnInit5F65F0/Conceal5F4D20 writes these only after both expiry
    /// broadcasts. The already-written cell footprint remains unchanged.
    pub(crate) fn finish_uninit(&mut self, id: u64) {
        let object = self.objects.get_mut(&id).expect("Smudge UnInit identity");
        object.in_limbo = true;
        object.object_alive = false;
    }

    pub(crate) fn finalize_remove(&mut self, id: u64) -> Option<SmudgeObject> {
        self.objects.remove(&id)
    }

    pub(crate) fn fold_objects(&self, hasher: &mut impl std::hash::Hasher) {
        if !self.objects.is_empty() {
            b"runtime-smudge-objects-v1".hash(hasher);
            self.objects.hash(hasher);
        }
    }

    pub fn cell(&self, rx: u16, ry: u16) -> &SmudgeCell {
        match self.index_of(rx, ry) {
            Some(i) => &self.cells[i],
            None => &DEFAULT_CELL,
        }
    }

    fn index_of(&self, rx: u16, ry: u16) -> Option<usize> {
        if rx >= self.width || ry >= self.height {
            None
        } else {
            Some(ry as usize * self.width as usize + rx as usize)
        }
    }

    /// Whether [`Self::drain_dirty`] would return any cell.
    pub(crate) fn has_dirty(&self) -> bool {
        !self.dirty_cells.is_empty()
    }

    pub fn drain_dirty(&mut self) -> Vec<(u16, u16)> {
        std::mem::take(&mut self.dirty_cells)
    }

    /// Raw CellClass Mark(1) writer: clear only this cell's native smudge slot
    /// and data byte, without decoding a surrounding footprint.
    pub(crate) fn clear_cell_slot(&mut self, rx: u16, ry: u16) -> bool {
        let Some(index) = self.index_of(rx, ry) else {
            return false;
        };
        if self.cells[index] == SmudgeCell::default() {
            return false;
        }
        self.cells[index] = SmudgeCell::default();
        self.dirty_cells.push((rx, ry));
        true
    }

    /// Map588AC0's per-source footprint removal. The origin is decoded from
    /// native Cell+11F / Type.Width, not from Rust's cached footprint origin.
    /// Each target clears only Cell+48; data and SmudgeClass lifetime survive.
    /// Original Execute1186E2C20 calls this in allocated578350/578290 order.
    pub(crate) fn clear_footprint_identity_at(
        &mut self,
        source: (i16, i16),
        registry: &SmudgeTypeRegistry,
        terrain: &ResolvedTerrainGrid,
        mut visit: impl FnMut(NativeCellIdentity, (i16, i16), bool),
    ) -> Option<usize> {
        let query = NativeCellQuery::canonical(terrain);
        let source = query.lookup(source);
        let source_coord = query.coord(source);
        let (type_id, data) = match source {
            NativeCellIdentity::Real(_) => {
                let value = self.cell(source_coord.0 as u16, source_coord.1 as u16);
                (value.type_id, value.frame_offset)
            }
            NativeCellIdentity::Dummy => {
                let (id, data) = query.dummy().smudge_identity_data();
                (
                    if id == -1 {
                        None
                    } else {
                        Some(u16::try_from(id).ok()?)
                    },
                    data,
                )
            }
        };
        let Some(type_id) = type_id else {
            return Some(0);
        };
        let definition = registry.get(type_id)?;
        // Both Map588B3D and Building43F33F/43F846 divide before testing
        // either loop bound. A zero divisor refuses this source safely.
        let (dx, dy) = definition.encoded_cell_offset(data)?;
        if definition.width <= 0 || definition.height <= 0 {
            return Some(0);
        }
        let origin = (
            source_coord.0.wrapping_sub(dx as i16),
            source_coord.1.wrapping_sub(dy as i16),
        );
        let mut changed = 0;
        for dy in 0..definition.height {
            for dx in 0..definition.width {
                //588B80..BA4: signed-word linear lookup and shared Dummy stamp.
                let selected = query.lookup((
                    origin.0.wrapping_add(dx as i16),
                    origin.1.wrapping_add(dy as i16),
                ));
                let at = query.coord(selected);
                let did_change = match selected {
                    NativeCellIdentity::Real(_) => {
                        let value = self
                            .index_of(at.0 as u16, at.1 as u16)
                            .is_some_and(|index| self.cells[index].type_id.take().is_some());
                        changed += usize::from(value);
                        value
                    }
                    NativeCellIdentity::Dummy => {
                        let dummy = query.dummy();
                        let (id, data) = dummy.smudge_identity_data();
                        dummy.write_smudge_identity_data(-1, data);
                        id != -1
                    }
                };
                // Building43F3DA/43F8DB invalidates every visited target;
                // the Map caller retains its changed-cell adapter separately.
                visit(selected, at, did_change);
            }
        }
        Some(changed)
    }

    pub fn iter_occupied(&self) -> impl Iterator<Item = (u16, u16, &SmudgeCell)> {
        self.cells.iter().enumerate().filter_map(move |(idx, c)| {
            if c.type_id.is_some() {
                let rx = (idx % self.width as usize) as u16;
                let ry = (idx / self.width as usize) as u16;
                Some((rx, ry, c))
            } else {
                None
            }
        })
    }

    /// Test-only direct cell mutation. Bypasses CanPlaceHere — use only in
    /// unit tests that need to seed a known SmudgeGrid state for hashing or
    /// snapshot round-trip verification.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_force_set(&mut self, rx: u16, ry: u16, cell: SmudgeCell) {
        if let Some(idx) = self.index_of(rx, ry) {
            self.cells[idx] = cell;
            self.dirty_cells.push((rx, ry));
        }
    }
}

const DEFAULT_CELL: SmudgeCell = SmudgeCell {
    type_id: None,
    frame_offset: 0,
};

impl SmudgeGrid {
    pub fn from_map_entries(
        entries: &[MapSmudgeEntry],
        registry: &SmudgeTypeRegistry,
        terrain: &ResolvedTerrainGrid,
        overlay: &OverlayGrid,
        width: u16,
        height: u16,
    ) -> Self {
        let mut grid = Self::new(width, height);
        for entry in entries {
            let Some(type_id) = registry.find_by_name(&entry.type_name) else {
                log::warn!(
                    "[Smudge] entry references unknown SmudgeType '{}', skipping",
                    entry.type_name
                );
                continue;
            };
            let Some(def) = registry.get(type_id) else {
                continue;
            };
            let origin = (entry.rx as i16, entry.ry as i16);
            // Map load has no occupancy grid yet, so `allow_building` is moot.
            if !grid.passes_placement_gates(
                origin, def.width, def.height, terrain, overlay, None, false,
            ) {
                continue;
            }
            grid.write_footprint(origin, type_id, def.width, def.height, terrain);
        }
        // Keep native construction invalidation visible; app initialization
        // publishes this queue synchronously after installing the grid.
        grid
    }
}

impl SmudgeGrid {
    /// `SmudgeTypeClass::CanPlace @ 0x006B5F80`. Each footprint cell, y outer
    /// and x inner, is `origin + (x, y)` in 16-bit sums resolved by
    /// `MapClass::GetCell @ 0x005657A0`: a real cell, or the shared dummy with
    /// its coordinate stamped. After that lookup the cell fails unless the
    /// origin is In_Bounds, the cell is unsloped and free of smudge and
    /// overlay, holds no building (skipped when `allow_building`), and its
    /// current tile is Morphable (an index outside the theater, the dummy's
    /// 0xFFFF included, reads tile 0). The first failing cell ends the check,
    /// so later cells are not looked up.
    ///
    /// `allow_building` is gamemd's force argument: when set, the building
    /// lookup is skipped entirely and a smudge may land under a structure. The
    /// spawners pass their `forceBig` flag straight through, so a
    /// building-destruction centre mark is exempt while ordinary anim and
    /// survivor marks are not.
    ///
    /// A footprint running off the Size diamond reads the dummy, and passes
    /// while the dummy is unsloped, unmarked and free of overlay, and tile 0 is
    /// Morphable (as in the retail theaters). `write_footprint` then marks the
    /// dummy, so no later footprint touching it passes until the dummy is
    /// constructed again.
    ///
    /// Residual: the dummy's ground object list (+0xE4) has no Rust owner, so
    /// the building lookup finds nothing there. Trigger: a building on that
    /// list (whether a foundation running off the diamond links one there is
    /// not traced). Effect: native refuses a non-forced mark touching the
    /// dummy; here it passes. Frequency: such a building plus a mark over one
    /// cell wide or tall on the diamond's right or bottom edge.
    fn passes_placement_gates(
        &self,
        origin: (i16, i16),
        w: i32,
        h: i32,
        terrain: &ResolvedTerrainGrid,
        overlay: &OverlayGrid,
        occupancy: Option<&OccupancyGrid>,
        allow_building: bool,
    ) -> bool {
        // CanPlace6B5F95/6B5FA9 succeeds without any cell lookup for an
        // empty signed footprint, even when its origin would be blocked.
        if w <= 0 || h <= 0 {
            return true;
        }
        let in_bounds = origin_in_bounds(terrain, origin);
        for dy in 0..h {
            for dx in 0..w {
                let cell = terrain.native_cell_identity((
                    origin.0.wrapping_add(dx as i16),
                    origin.1.wrapping_add(dy as i16),
                ));
                if !in_bounds || terrain.native_cell_ground_fields(cell).1 != 0 {
                    return false;
                }
                let clear = match cell {
                    NativeCellIdentity::Real(_) => {
                        let (x, y) = terrain.native_cell_coord(cell);
                        let (x, y) = (x as u16, y as u16);
                        self.cell(x, y).type_id.is_none()
                            && overlay.cell(x, y).overlay_id.is_none()
                            && (allow_building
                                || occupancy.is_none_or(|occ| {
                                    // 6B6011: only absence of the first ground Building admits.
                                    occ.first_building_on_layer(
                                        x,
                                        y,
                                        crate::sim::movement::locomotor::MovementLayer::Ground,
                                    )
                                    .is_none()
                                }))
                    }
                    NativeCellIdentity::Dummy => {
                        let dummy = terrain.shared_cell_dummy();
                        dummy.smudge_identity_data().0 == -1
                            && dummy.overlay_identity_state().0 == -1
                    }
                };
                if !clear || !terrain.native_cell_accepts_smudge(cell) {
                    return false;
                }
            }
        }
        true
    }

    /// `SmudgeTypeClass::Place @ 0x006B6080`: each footprint cell, in
    /// CanPlace's order and through GetCell again, takes the type (+0x48) and
    /// SmudgeData `y * Width + x` in byte arithmetic (+0x11F). The dummy's
    /// slot belongs to [`SharedCellDummy`](crate::map::resolved_terrain::SharedCellDummy);
    /// a later dummy cell of the same footprint overwrites an earlier one.
    fn write_footprint(
        &mut self,
        origin: (i16, i16),
        type_id: u16,
        w: i32,
        h: i32,
        terrain: &ResolvedTerrainGrid,
    ) {
        // Place6B6090/6B60A4 has no writes for either nonpositive bound.
        if w <= 0 || h <= 0 {
            return;
        }
        for dy in 0..h {
            for dx in 0..w {
                let data = (dy as u8).wrapping_mul(w as u8).wrapping_add(dx as u8);
                let cell = terrain.native_cell_identity((
                    origin.0.wrapping_add(dx as i16),
                    origin.1.wrapping_add(dy as i16),
                ));
                if cell == NativeCellIdentity::Dummy {
                    terrain
                        .shared_cell_dummy()
                        .write_smudge_identity_data(i32::from(type_id), data);
                    continue;
                }
                let (x, y) = terrain.native_cell_coord(cell);
                let (x, y) = (x as u16, y as u16);
                let Some(index) = self.index_of(x, y) else {
                    continue;
                };
                self.cells[index] = SmudgeCell {
                    type_id: Some(type_id),
                    frame_offset: data,
                };
                self.dirty_cells.push((x, y));
            }
        }
    }
}

/// `MapClass::In_Bounds @ 0x00568300` on CanPlace's origin. Map load
/// allocates a CellClass for exactly the Size diamond's cells (the terrain
/// grid's allocation plane), so an origin in the diamond is an allocated
/// slot; an x outside 0..512 is excluded because the 512-wide stride would
/// alias it onto another row's slot.
fn origin_in_bounds(terrain: &ResolvedTerrainGrid, origin: (i16, i16)) -> bool {
    (0..terrain.cell_grid().side() as i16).contains(&origin.0)
        && terrain
            .native_fixed_cell_index(origin.0, origin.1)
            .is_some()
}

impl SmudgeGrid {
    /// Try to place a smudge of the given kind at `coord` (lepton-space).
    ///
    /// Mirrors the two-pass selection both gamemd smudge spawners share.
    /// Pass 1 walks every SmudgeType carrying the requested Crater/Burn flag
    /// and runs the placement check (`CanPlaceHere`) on each candidate *at the
    /// target cell*, keeping only the types whose W×H footprint actually fits —
    /// this is the *placeable* list. Pass 2 applies the size preference over
    /// that placeable list. The random pick then runs over a list every entry
    /// of which is already known to fit, so the pick can never fail: if any
    /// type fits, a smudge is placed.
    ///
    /// Two consequences of that ordering, both load-bearing:
    /// - a cell that already carries one smudge, or sits under a structure on
    ///   the `force_big` path, still receives a mark whenever *some* smaller or
    ///   offset-free type fits, instead of silently dropping the mark because
    ///   the drawn type happened not to fit;
    /// - when nothing fits at all the function returns before touching the RNG,
    ///   so the shared scenario cursor does not advance on a no-op.
    ///
    /// `force_big` doubles as gamemd's `allowBuilding` argument to the
    /// placement check, so building-destruction centre marks skip the
    /// building-occupancy gate.
    ///
    /// Returns true if a smudge was placed, false otherwise. Native execution
    /// of both placers over MapClass's cell table, through Place's writes:
    /// `tools/spatial_oracle/smudge_can_place.py` (`placer`).
    /// Ore mutation is caller-specific: `AnimClass::Middle @ 0x00424F00`
    /// reduces tiberium before its crater attempt, even on placement failure;
    /// direct `BuildingClass::DestructionEffects @ 0x004415F0` and
    /// `BuildingClass::SpawnSurvivors @ 0x00442D90` callers do not.
    pub(crate) fn try_place(
        &mut self,
        kind: SmudgeKind,
        coord: SimCoord,
        dmg: i32,
        dmg2: i32,
        force_big: bool,
        registry: &SmudgeTypeRegistry,
        terrain: &ResolvedTerrainGrid,
        overlay: &OverlayGrid,
        occupancy: &OccupancyGrid,
        rng: &mut SimRng,
        construction: Option<&mut SmudgeConstruction<'_>>,
    ) -> bool {
        // The placers' cell: the coordinate over 256 toward zero (`cdq; and edx,
        // 0xFF; add; sar 8`) in 16-bit words. Cell (0, 0), the sentinel
        // `0x00B0B788` (zeroed by `0x006B5210`), places nothing without a draw;
        // a cell off the map, negative included, fails every candidate's origin
        // check after its lookups.
        let origin = ((coord.x / 256) as i16, (coord.y / 256) as i16);
        if origin == (0, 0) {
            return false;
        }

        // Pass 1 — flag filter and per-candidate placement check.
        let mut placeable: Vec<(u16, i32, i32)> = Vec::new();
        for (id, def) in registry.iter_with_id() {
            let flagged = match kind {
                SmudgeKind::Burn => def.burn,
                SmudgeKind::Crater => def.crater,
            };
            if !flagged {
                continue;
            }
            if self.passes_placement_gates(
                origin,
                def.width,
                def.height,
                terrain,
                overlay,
                Some(occupancy),
                force_big,
            ) {
                placeable.push((id, def.width, def.height));
            }
        }
        let Some(chosen_id) = pick_smudge_candidate(&placeable, dmg, dmg2, force_big, rng) else {
            return false;
        };
        let chosen = registry.get(chosen_id).unwrap();
        if let Some(construction) = construction {
            // Actual constructor assigns/registers ID before Mark6B4BE0.
            // Its Mark1 repeats CanPlace6B5F80 with allowBuilding1, unless
            // the shared Scenario-init priority bracket skips that check.
            construction.construct(self, chosen_id, coord);
            if !construction.scenario_init_priority
                && !self.passes_placement_gates(
                    origin,
                    chosen.width,
                    chosen.height,
                    terrain,
                    overlay,
                    Some(occupancy),
                    true,
                )
            {
                return false;
            }
        } else {
            // Existing primitive oracles hook the full constructor and check
            // only numeric placement. Production always owns its lifetime.
            #[cfg(not(any(test, feature = "test-support")))]
            panic!("runtime Smudge requires the shared ID owners");
        }
        self.write_footprint(origin, chosen_id, chosen.width, chosen.height, terrain);
        true
    }
}

/// The pick of `0x006B59A0` / `0x006B5C90` over the `placeable` candidates
/// (type id, width, height, in registry order):
/// - nothing placeable: no pick and no draw;
/// - the preferred list: with `force_big`, types at least 2x2; otherwise 1x1
///   types, or every type when the anim frame is wider than 0x3C and taller
///   than 0x32;
/// - one `RandomRanged(0, n - 1)` over the preferred list, or over the whole
///   placeable list when none is preferred (no draw when `n` is 1).
///
/// Native execution: `tools/spatial_oracle/anim_middle.py` and
/// `smudge_can_place.py` (`placer`, `centre_mark`).
pub(crate) fn pick_smudge_candidate(
    placeable: &[(u16, i32, i32)],
    width: i32,
    height: i32,
    force_big: bool,
    rng: &mut SimRng,
) -> Option<u16> {
    if placeable.is_empty() {
        return None;
    }
    let preferred: Vec<u16> = placeable
        .iter()
        .filter(|&&(_, w, h)| {
            if force_big {
                w >= 2 && h >= 2
            } else {
                (w == 1 && h == 1) || crate::rules::art_data::smudge_frame_is_large(width, height)
            }
        })
        .map(|&(id, _, _)| id)
        .collect();
    let all: Vec<u16> = placeable.iter().map(|&(id, _, _)| id).collect();
    let pool = if preferred.is_empty() {
        &all
    } else {
        &preferred
    };
    Some(pool[rng.next_range_u32(pool.len() as u32) as usize])
}

/// Lepton-space coord (256 leptons = 1 cell, matches gamemd's CoordStruct).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct SimCoord {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

/// `tools/spatial_oracle/smudge_can_place.json`: native CanPlace, placer and
/// DestructionEffects step 7 rows over a synthetic MapClass cell table, and
/// that table rebuilt in the Rust owners.
impl SmudgeGrid {
    /// Bring `mirror`, the presentation copy of the world's grid, up to
    /// this one (docs/en/sim-thread.md).
    pub(crate) fn sync_into(&mut self, mirror: &mut Self) {
        let Self {
            width,
            height,
            cells,
            objects,
            dirty_cells,
        } = self;
        mirror.width = *width;
        mirror.height = *height;
        cells.sync_into(&mut mirror.cells);
        objects.sync_into(&mut mirror.objects);
        mirror.dirty_cells.clone_from(dirty_cells);
    }
}
