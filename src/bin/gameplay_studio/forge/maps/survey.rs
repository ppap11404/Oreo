//! Rebuild navigation and local economy from the saved map. This is a
//! conservative, static wheel graph, not a replay or a dynamic pathfinder.
use super::*;
use base64::Engine as _;
use image::{ImageEncoder, codecs::png::PngEncoder};
use rmg::preview::PreviewImage;
use std::collections::VecDeque;

#[derive(Clone, Copy)]
struct Cell {
    tile: i32,
    sub: u8,
    z: u8,
    slope: u8,
    inside: bool,
    land: LandType,
    walk: bool,
    build: bool,
    sea: bool,
    overlay: Option<(u8, u8)>,
    ore: u8,
    deck: bool,
    item: Option<Item>,
}
#[derive(Clone, Copy, PartialEq)]
enum Item {
    Tree,
    Building,
    Unit,
    Other,
}
const VOID: Cell = Cell {
    tile: -1,
    sub: 0,
    z: 0,
    slope: 0,
    inside: false,
    land: LandType::Clear,
    walk: false,
    build: false,
    sea: false,
    overlay: None,
    ore: 0,
    deck: false,
    item: None,
};

pub(super) struct Grid {
    side: usize,
    width: i32,
    height: i32,
    cells: Vec<Cell>,
    warnings: BTreeSet<String>,
    snow: bool,
}

impl Grid {
    pub(super) fn from_map(map: &MapFile, stock: Option<&Catalog>) -> Result<Self> {
        let (w, h) = (map.header.width, map.header.height);
        ensure!(
            w >= 4
                && h >= 4
                && u64::from(w) + u64::from(h) <= 1024
                && map.header.local_width <= w
                && map.header.local_height <= h,
            "invalid or unsupported map extent"
        );
        ensure!(
            map.entities.len() <= 32768 && map.terrain_objects.len() <= 262144,
            "too many objects for static inspection"
        );
        let field = PlayfieldBounds::from_map_header(&map.header);
        ensure!(
            field.off_104 > 0 && field.off_108 > 0,
            "empty playable area"
        );
        let side = (w + h + 2) as usize;
        let mut g = Self {
            width: w as i32,
            height: h as i32,
            side,
            cells: vec![VOID; side * side],
            warnings: BTreeSet::new(),
            snow: map.header.theater.eq_ignore_ascii_case("SNOW"),
        };
        let mut seen = vec![false; g.cells.len()];
        for c in &map.cells {
            let p = [c.rx, c.ry];
            let k = g.index(p)?;
            ensure!(!seen[k], "duplicate tile at {p:?}");
            seen[k] = true;
            ensure!(c.z <= 31, "invalid level at {p:?}");
            let (land, slope) = catalog::material(c, stock)?;
            let inside =
                field.contains_height_aware_packed(c.rx.into(), c.ry.into(), c.z as i8, slope);
            let (walk, build) = stock.map_or((true, true), |d| d.ground(land));
            g.cells[k] = Cell {
                tile: c.tile_index,
                sub: c.sub_tile,
                z: c.z,
                slope,
                land,
                inside,
                walk: inside && walk,
                build: inside && build && slope == 0,
                sea: inside && land == LandType::Water,
                ..VOID
            };
        }
        // Unrecorded clear cells receive tile zero. For Fill=Water the
        // production selector draws an index in 0..3, not a guaranteed
        // WaterSet tile. It cannot be reconstructed from the INI alone.
        let missing = (2 * w - 1) as usize * h as usize - map.cells.len();
        if missing > 0 {
            ensure!((0..=31).contains(&map.header.level), "invalid fill level");
            ensure!(
                map.header.fill.trim().eq_ignore_ascii_case("Clear"),
                "sparse {} fill is not deterministic from map bytes. Supply explicit terrain records",
                map.header.fill
            );
            let z = map.header.level as u8;
            let land = LandType::Clear;
            let (walk, build) = stock.map_or((true, true), |d| d.ground(land));
            for y in 1..g.height + g.width {
                for x in 1..g.width + g.height {
                    if !size_diamond_contains(g.width, g.height, (x as i16, y as i16)) {
                        continue;
                    }
                    let k = x as usize + y as usize * side;
                    if seen[k] {
                        continue;
                    }
                    let inside = field.contains_height_aware_packed(x, y, z as i8, 0);
                    g.cells[k] = Cell {
                        land,
                        inside,
                        z,
                        walk: inside && walk,
                        build: inside && build,
                        ..VOID
                    };
                }
            }
            g.warnings
                .insert(format!("{missing} cells use map Fill at level {z}"));
        }
        g.overlays(map)?;
        for t in &map.terrain_objects {
            let Ok(k) = g.index([t.rx, t.ry]) else {
                continue;
            };
            g.occupy(k, Item::Tree);
        }
        let mut area = 0usize;
        for e in &map.entities {
            let structure = e.category == EntityCategory::Structure;
            if e.owner.starts_with("<Player @ ") || structure && e.owner == "<human player>" {
                g.warnings.insert(
                    "Skirmish may skip player-slot object owners and local human structures."
                        .into(),
                );
            }
            if structure && layout::foundation(&map.ini, stock, &e.type_id).is_none() {
                g.warnings.insert(
                    "Some foundations are unknown. Their anchor cells alone are blocked.".into(),
                );
            }
            let size = layout::entity_rect(e, &map.ini, stock);
            area += usize::from(size[0]) * usize::from(size[1]);
            ensure!(area <= 1_048_576, "too many foundation cells");
            for p in layout::rect([e.cell_x, e.cell_y], size) {
                let Ok(k) = g.index(p) else { continue };
                g.occupy(
                    k,
                    if structure {
                        Item::Building
                    } else {
                        Item::Unit
                    },
                );
            }
        }
        Ok(g)
    }

    fn index(&self, [x, y]: Point) -> Result<usize> {
        ensure!(
            x < 1024
                && y < 1024
                && size_diamond_contains(self.width, self.height, (x as i16, y as i16)),
            "cell {x},{y} outside allocated map diamond"
        );
        Ok(usize::from(y) * self.side + usize::from(x))
    }

    fn xy(&self, k: usize) -> Point {
        [(k % self.side) as u16, (k / self.side) as u16]
    }

    fn occupy(&mut self, k: usize, item: Item) {
        let c = &mut self.cells[k];
        if item != Item::Unit {
            c.walk = false;
            c.sea = false;
        }
        c.build = false;
        c.item = Some(item);
    }

    fn overlays(&mut self, map: &MapFile) -> Result<()> {
        let mut decks = Vec::new();
        for o in &map.overlays {
            let Ok(k) = self.index([o.rx, o.ry]) else {
                continue;
            };
            let c = &mut self.cells[k];
            ensure!(
                c.overlay.replace((o.overlay_id, o.frame)).is_none(),
                "overlapping overlays at {},{}",
                o.rx,
                o.ry
            );
            c.build = false;
            match o.overlay_id {
                27..=38 | 102..=113 => {
                    ensure!(o.frame < 12, "bad ore frame at {},{}", o.rx, o.ry);
                    c.ore = (o.frame + 1) * if o.overlay_id < 39 { 2 } else { 1 };
                }
                0x4A..=0x4D | 0x53..=0x56 | 0x5C | 0x5E | 0x60 | 0x62 => {
                    c.walk = false;
                    c.sea = false;
                    decks.push(k);
                }
                _ => {
                    self.occupy(k, Item::Other);
                    self.warnings.insert("Other overlays, including high or damaged bridges, are treated as obstacles.".into());
                }
            }
        }
        // Admit traversable low decks only if all three transverse frames
        // are present from the entrance through the opposite end cap.
        for &k in &decks {
            let Some((id @ (0x5E | 0x60), 0)) = self.cells[k].overlay else {
                continue;
            };
            let (step, lane, mid, exit) = if id == 0x5E {
                (1, self.side, 0x4A, 0x5C)
            } else {
                (self.side, 1, 0x53, 0x62)
            };
            let mut deck = Vec::new();
            let mut i = k;
            for _ in 0..self.side {
                let Some((part, 0)) = self.cells.get(i).and_then(|c| c.overlay) else {
                    break;
                };
                if (i != k && !(mid..mid + 4).contains(&part) && part != exit)
                    || !(0..3).all(|j| {
                        self.cells.get(i + j * lane).and_then(|c| c.overlay)
                            == Some((part, j as u8))
                    })
                {
                    break;
                }
                deck.extend([i, i + lane, i + lane * 2]);
                if part == exit {
                    for &v in &deck {
                        self.cells[v].deck = true;
                        self.cells[v].walk = self.cells[v].inside;
                    }
                    break;
                }
                i += step;
            }
        }
        if decks.iter().any(|&k| !self.cells[k].deck) {
            self.warnings
                .insert("Incomplete low bridge sections are blocked.".into());
        }
        Ok(())
    }

    pub(super) fn check_tiles(&self, decoded: &MapFile) -> Result<()> {
        for c in &decoded.cells {
            let p = [c.rx, c.ry];
            let old = self.cells[self.index(p)?];
            ensure!(
                (old.tile, old.sub, old.z) == (c.tile_index, c.sub_tile, c.z),
                "tile changed at {p:?}"
            );
        }
        for o in &decoded.overlays {
            let p = [o.rx, o.ry];
            ensure!(
                self.cells[self.index(p)?].overlay == Some((o.overlay_id, o.frame)),
                "overlay changed at {p:?}"
            );
        }
        Ok(())
    }

    fn adjacent(&self, i: usize) -> [usize; 4] {
        [i - 1, i + 1, i - self.side, i + self.side]
    }

    fn can_step(&self, k: usize, j: usize) -> bool {
        let a = self.cells[k];
        let b = self.cells[j];
        if !b.walk {
            return false;
        }
        if a.slope == 0 && b.slope == 0 {
            return a.z == b.z;
        }
        // Cell corners ordered NW NE SE SW, units in one height level.
        const HEIGHTS: [[u8; 4]; 19] = [
            [0, 0, 0, 0],
            [0, 1, 1, 0],
            [0, 0, 1, 1],
            [1, 0, 0, 1],
            [1, 1, 0, 0],
            [0, 0, 1, 0],
            [0, 0, 0, 1],
            [1, 0, 0, 0],
            [0, 1, 0, 0],
            [0, 1, 1, 1],
            [1, 0, 1, 1],
            [1, 1, 0, 1],
            [1, 1, 1, 0],
            [0, 1, 2, 1],
            [1, 0, 1, 2],
            [2, 1, 0, 1],
            [1, 2, 1, 0],
            [0, 1, 0, 1],
            [1, 0, 1, 0],
        ];
        let (Some(from), Some(to)) = (HEIGHTS.get(a.slope as usize), HEIGHTS.get(b.slope as usize))
        else {
            return false;
        };
        let (f, t) = if k + 1 == j {
            ([1, 2], [0, 3])
        } else if k == j + 1 {
            ([0, 3], [1, 2])
        } else if k < j {
            ([3, 2], [0, 1])
        } else {
            ([0, 1], [3, 2])
        };
        (0..2).all(|i| a.z + from[f[i]] == b.z + to[t[i]])
    }

    fn search(&self, root: usize, skip: &[bool], stop: Option<usize>, sea: bool) -> Search {
        let mut out = Search {
            dist: vec![u32::MAX; self.cells.len()],
            prev: vec![usize::MAX; self.cells.len()],
        };
        if !(if sea {
            self.cells[root].sea
        } else {
            self.cells[root].walk
        }) {
            return out;
        }
        out.dist[root] = 0;
        let mut queue = VecDeque::from([root]);
        while let Some(k) = queue.pop_front() {
            if stop == Some(k) {
                break;
            }
            for j in self.adjacent(k) {
                if out.dist[j] == u32::MAX
                    && !skip[j]
                    && (if sea {
                        self.cells[j].sea && self.cells[j].z == self.cells[k].z
                    } else {
                        self.can_step(k, j)
                    })
                {
                    out.dist[j] = out.dist[k] + 1;
                    out.prev[j] = k;
                    queue.push_back(j);
                }
            }
        }
        out
    }

    fn routes(&self, start: usize, end: usize, first: &Search, limit: u8) -> Vec<u32> {
        let mut lengths = Vec::new();
        if first.dist[end] == u32::MAX {
            return lengths;
        }
        lengths.push(first.dist[end]);
        if limit <= 1 || first.dist[end] < 2 {
            return lengths;
        }
        let mut skip = vec![false; self.cells.len()];
        first.exclude_path(end, &mut skip);
        for _ in 1..limit {
            let next = self.search(start, &skip, Some(end), false);
            if next.dist[end] == u32::MAX {
                break;
            }
            lengths.push(next.dist[end]);
            next.exclude_path(end, &mut skip);
        }
        lengths
    }

    fn water_components(&self) -> (Vec<usize>, Vec<usize>) {
        let mut labels = vec![0; self.cells.len()];
        let mut sizes = vec![0];
        for (i, c) in self.cells.iter().enumerate() {
            if !c.sea || labels[i] != 0 {
                continue;
            }
            let id = sizes.len();
            sizes.push(0);
            labels[i] = id;
            let mut queue = VecDeque::from([i]);
            while let Some(k) = queue.pop_front() {
                sizes[id] += 1;
                for j in self.adjacent(k) {
                    if self.cells[j].sea && self.cells[j].z == self.cells[k].z && labels[j] == 0 {
                        labels[j] = id;
                        queue.push_back(j);
                    }
                }
            }
        }
        (labels, sizes)
    }

    fn room(&self, k: usize, test: impl Fn(usize) -> bool) -> bool {
        [k - self.side, k, k + self.side]
            .into_iter()
            .all(|row| (row - 1..=row + 1).all(&test))
    }

    pub(super) fn report(&self, starts: &[Point], limits: &Limits) -> Result<Value> {
        let mut issues = Vec::new();
        let mut slots = Vec::new();
        let mut pairs = Vec::new();
        let requested = limits.min_routes.unwrap_or(1);
        let n = starts.len();
        let work = (limits.paths.len()
            + n
            + n * (n - 1) / 2 * usize::from(requested.saturating_sub(1))) as u64
            * self.cells.len() as u64;
        ensure!(
            work <= 80_000_000,
            "too many independent route checks. Reduce players, size or minRoutes"
        );
        let indices = starts
            .iter()
            .copied()
            .map(|p| self.index(p))
            .collect::<Result<Vec<_>>>()?;
        let skip = vec![false; self.cells.len()];
        let mut paths = Vec::new();
        for (i, path) in limits.paths.iter().enumerate() {
            let root = self
                .index(path.from)
                .with_context(|| format!("paths[{i}].from"))?;
            let end = self
                .index(path.to)
                .with_context(|| format!("paths[{i}].to"))?;
            let search = self.search(root, &skip, Some(end), path.sea);
            let length = (search.dist[end] != u32::MAX).then_some(search.dist[end]);
            if length.is_none() {
                issues.push(format!(
                    "paths[{i}] {:?} to {:?} is unreachable",
                    path.from, path.to
                ));
            } else if let (Some(actual), Some(limit)) = (length, path.max_steps)
                && actual > limit
            {
                issues.push(format!("paths[{i}] requires {actual} steps, limit {limit}"));
            }
            let mut deck = 0;
            let mut slopes = 0;
            if length.is_some() {
                let mut cell = end;
                loop {
                    deck += u32::from(self.cells[cell].deck);
                    slopes += u32::from(self.cells[cell].slope != 0);
                    if cell == root {
                        break;
                    }
                    cell = search.prev[cell];
                }
            }
            paths.push(json!({"from":path.from,"to":path.to,"sea":path.sea,
                "steps":length,"bridgeCells":deck,"slopeCells":slopes}));
        }
        let (water, sizes) = self.water_components();
        let mut shared: Option<BTreeSet<usize>> = None;
        let mut low = u32::MAX;
        let mut high = 0;
        let mut min_room = u32::MAX;
        let mut max_room = 0;
        for (slot, &p) in starts.iter().enumerate() {
            let root = indices[slot];
            let spawn = self.cells[root];
            if !spawn.walk
                || spawn.slope != 0
                || spawn.deck
                || spawn.ore != 0
                || spawn.item.is_some()
            {
                issues.push(format!("slot {slot} {p:?} is not open flat ground"));
            }
            let search = self.search(root, &skip, None, false);
            let mut ore = 0u32;
            let mut nearest = u32::MAX;
            let mut sites = BTreeSet::new();
            let mut room = 0;
            let mut squares = 0;
            for (i, c) in self.cells.iter().enumerate() {
                if !c.inside {
                    continue;
                }
                if c.ore > 0 && search.dist[i] <= 24 {
                    nearest = nearest.min(search.dist[i]);
                    ore += u32::from(c.ore);
                }
                let [x, y] = self.xy(i);
                let dx = p[0].abs_diff(x);
                let dy = p[1].abs_diff(y);
                if dx.max(dy) <= 9 && c.build && search.dist[i] != u32::MAX && c.z == spawn.z {
                    room += 1;
                    if dx.max(dy) < 9
                        && self.room(i, |j| self.cells[j].build && self.cells[j].z == spawn.z)
                    {
                        squares += 1
                    }
                }
                if dx + dy <= 22 && water[i] != 0 && self.room(i, |j| water[j] == water[i]) {
                    sites.insert(water[i]);
                }
            }
            shared = Some(shared.map_or_else(
                || sites.clone(),
                |old| old.intersection(&sites).copied().collect(),
            ));
            low = low.min(ore);
            high = high.max(ore);
            min_room = min_room.min(room);
            max_room = max_room.max(room);
            if ore < limits.min_ore.unwrap_or(0) {
                issues.push(format!("slot {slot} has only {ore} local ore units"))
            }
            if room < u32::from(limits.min_base_cells.unwrap_or(0)) {
                issues.push(format!("slot {slot} has only {room} local buildable cells"))
            }
            slots.push(
                json!({"slot":slot,"at":p,"level":spawn.z,"buildable":room,"sites3x3":squares,
                "ore":ore,"nearestOre":(nearest!=u32::MAX).then_some(nearest),"seas":sites}),
            );
            for (other, &end) in indices.iter().enumerate().skip(slot + 1) {
                if root == end {
                    issues.push(format!("duplicate starts {slot} and {other}"))
                }
                let lengths = self.routes(root, end, &search, requested);
                if lengths.len() < usize::from(requested) {
                    issues.push(format!(
                        "slots {slot} and {other}: found {} of {requested} required land routes",
                        lengths.len()
                    ));
                }
                pairs.push(
                    json!({"slots":[slot,other],"lengths":lengths,"reachable":!lengths.is_empty()}),
                );
            }
        }
        let shared = shared.unwrap_or_default();
        if limits.shared_sea && shared.is_empty() {
            issues.push("no shared water area with nearby 3x3 space".into())
        }
        if limits
            .max_ore_spread
            .is_some_and(|limit| high - low > limit)
        {
            issues.push(format!("ore spread {} exceeds maximum", high - low));
        }
        let mut land = BTreeMap::new();
        let mut slopes = 0;
        let mut decks = 0;
        let mut level = 0;
        for c in self.cells.iter().filter(|c| c.inside) {
            *land.entry(c.land.section_name()).or_insert(0usize) += 1;
            if c.slope != 0 {
                slopes += 1
            }
            if c.deck {
                decks += 1
            }
            level = level.max(c.z);
        }
        let (preview, header) = self.preview(starts, true)?;
        let points = header
            .start_points
            .iter()
            .map(|p| [p.x, p.y])
            .collect::<Vec<_>>();
        let mut png = vec![];
        PngEncoder::new(&mut png).write_image(
            &preview.rgba,
            preview.width,
            preview.height,
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(
            json!({"ok":issues.is_empty(),"issues":issues,"warnings":self.warnings,
          "scope":"static wheel routes, four neighbors, intact low decks, occupied structures and trees blocked. No AI, simulation or mod validation.",
          "starts":slots,"paths":paths,"routes":pairs,"routesCheckedTo":requested.max(1),
          "economy":{"oreMin":low,"oreMax":high,"oreSpread":high-low,"buildableMin":min_room,"buildableMax":max_room},
          "terrain":{"cellsByLand":land,"maxLevel":level,"slopes":slopes,"bridgeCells":decks,
              "waterAreas":sizes.len()-1,"sharedSea":shared},
          "preview":{"width":preview.width,"height":preview.height,"starts":points,
            "pngBase64":base64::engine::general_purpose::STANDARD.encode(png)}}),
        )
    }
}

struct Search {
    dist: Vec<u32>,
    prev: Vec<usize>,
}
impl Search {
    fn exclude_path(&self, mut i: usize, skip: &mut [bool]) {
        while self.dist[i] > 1 {
            i = self.prev[i];
            skip[i] = true;
        }
    }
}

impl Grid {
    fn color(&self, c: Cell) -> [u8; 3] {
        if !c.inside {
            return [20, 27, 36];
        }
        if c.deck {
            return [230, 179, 117];
        }
        if c.ore > 0 {
            return if c.overlay.is_some_and(|(id, _)| id < 39) {
                [236, 118, 239]
            } else {
                [255, 218, 72]
            };
        }
        if let Some(item) = c.item {
            return match item {
                Item::Tree => [24, 64, 42],
                Item::Building => [214, 111, 84],
                Item::Unit => [99, 227, 241],
                Item::Other => [68, 53, 59],
            };
        }
        let rgb: [u8; 3] = match c.land {
            LandType::Road => [133, 139, 138],
            LandType::Water => [34, 89, 138],
            LandType::Beach => [174, 156, 110],
            LandType::Rock | LandType::Wall => [69, 67, 62],
            LandType::Rough => [76, 101, 63],
            _ if c.slope != 0 => [140, 160, 110],
            _ if self.snow => [155, 177, 199],
            _ => [90, 121, 78],
        };
        rgb.map(|v| v.saturating_add(8 * c.z))
    }

    // Two pixels per cell at u = x-y+W-1, v = x+y-W-1 cover the exact
    // 2W x 2H diamond projection, including the final row and column.
    pub(super) fn preview(
        &self,
        starts: &[Point],
        markers: bool,
    ) -> Result<(PreviewImage, PreviewSourceBounds)> {
        let width = (2 * self.width) as u32;
        let height = (2 * self.height) as u32;
        let project = |[x, y]: Point| {
            let (x, y) = (i32::from(x), i32::from(y));
            PreviewStartPoint {
                x: x - y + self.width,
                y: x + y - self.width - 1,
            }
        };
        let mut rgba = [20, 27, 36, 255].repeat(width as usize * height as usize);
        let mut pixel = |x: i32, y: i32, rgb: [u8; 3]| {
            if x >= 0 && y >= 0 && x < width as i32 && y < height as i32 {
                let index = 4 * (x as usize + y as usize * width as usize);
                rgba[index..index + 3].copy_from_slice(&rgb);
            }
        };
        for (i, &c) in self.cells.iter().enumerate() {
            if !c.inside {
                continue;
            }
            let p = project(self.xy(i));
            let rgb = self.color(c);
            pixel(p.x - 1, p.y, rgb);
            pixel(p.x, p.y, rgb);
        }
        let mut start_points = Vec::new();
        for &start in starts {
            self.index(start)?;
            let p = project(start);
            if markers {
                for y in -3i32..=3 {
                    for x in -3i32..=3 {
                        let d = x.abs() + y.abs();
                        if d <= 3 {
                            pixel(
                                p.x + x,
                                p.y + y,
                                if d == 3 {
                                    [22, 32, 44]
                                } else {
                                    [255, 255, 255]
                                },
                            );
                        }
                    }
                }
            }
            start_points.push(p);
        }
        Ok((
            PreviewImage {
                width,
                height,
                rgba,
            },
            PreviewSourceBounds {
                origin_x: 0,
                origin_y: 0,
                width,
                height,
                start_points,
            },
        ))
    }
}
