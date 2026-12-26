//! Compile a bounded map recipe into an actual multiplayer map. All paths
//! belong to the host: a recipe can name a theater, never a file or directory.
//! Validation reads the *emitted* packs back through the game parser.
use super::*;
use serde::Deserialize;
use vera20k_core::{
    map::{
        entities::{EntityCategory, MapEntity},
        map_export::{ExportPreview, multiplayer_map_text},
        map_file::{MapCell, MapFile},
        overlay::{OverlayEntry, TerrainObject},
        playfield::{PlayfieldBounds, size_diamond_contains},
        preview::{PreviewSourceBounds, PreviewStartPoint},
        rmg::{self, RmgOptions},
        scenario_menu::preview_source_bounds_from_verified_source,
        waypoints::{Waypoint, multiplayer_start_waypoints_for_capacity, skirmish_player_capacity},
    },
    rules::{ini_parser::IniFile, terrain_rules::LandType},
};

mod catalog;
mod layout;
mod survey;
mod terrain;
#[cfg(test)]
mod tests;

use catalog::Catalog;
use layout::{Deposit, Lighting, Object, Trigger};
use terrain::{Patch, Road};

type Point = [u16; 2];
const MAX_BYTES: usize = 8 << 20;
const RANGE: &str = include_str!("../../../../examples/forge/maps/range.json");
const RANDOM: &str = include_str!("../../../../examples/forge/maps/random.json");
const STRAITS: &str = include_str!("../../../../examples/forge/maps/straits.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Recipe {
    version: u8,
    name: String,
    #[serde(default)]
    theater: Theater,
    #[serde(default)]
    seed: u16,
    players: u8,
    size: Option<Point>,
    random: Option<Random>,
    starts: Option<Vec<Point>>,
    home_ore: Option<bool>,
    #[serde(default)]
    terrain: Vec<Patch>,
    #[serde(default)]
    roads: Vec<Road>,
    #[serde(default)]
    deposits: Vec<Deposit>,
    #[serde(default)]
    objects: Vec<Object>,
    lighting: Option<Lighting>,
    #[serde(default)]
    triggers: Vec<Trigger>,
    #[serde(default)]
    constraints: Limits,
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "UPPERCASE")]
enum Theater {
    #[default]
    Temperate,
    Snow,
    Urban,
    Desert,
    NewUrban,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Random {
    map_type: u8,
    size: u8,
    hills: u8,
    water: u8,
    vegetation: u8,
    resources: u8,
    #[serde(default)]
    fair: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Limits {
    min_base_cells: Option<u16>,
    min_ore: Option<u32>,
    max_ore_spread: Option<u32>,
    min_routes: Option<u8>,
    #[serde(default)]
    shared_sea: bool,
    #[serde(default)]
    paths: Vec<PathCheck>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PathCheck {
    from: Point,
    to: Point,
    #[serde(default)]
    sea: bool,
    max_steps: Option<u32>,
}

fn recipe(v: &Value) -> Result<Recipe> {
    let s: Recipe = serde_json::from_value(v.clone()).context("map recipe")?;
    ensure!(s.version == 1, "map version must be 1");
    ensure!((2..=30).contains(&s.players), "players must be 2..30");
    ensure!(
        !s.name.trim().is_empty()
            && s.name.len() <= 96
            && !s.name.chars().any(|c| c.is_control() || ";[]=".contains(c)),
        "invalid map title"
    );
    ensure!(
        s.terrain.len() <= 128
            && s.roads.len() <= 128
            && s.deposits.len() <= 128
            && s.objects.len() <= 2048
            && s.triggers.len() <= 64,
        "too many map operations"
    );
    ensure!(
        s.constraints.min_routes.unwrap_or(1) <= 4,
        "minRoutes must be 0..4"
    );
    ensure!(
        s.constraints.min_base_cells.unwrap_or(0) <= 361,
        "minBaseCells must be 0..361"
    );
    ensure!(
        s.constraints.paths.len() <= 32
            && s.constraints
                .paths
                .iter()
                .all(|p| p.from != p.to && p.max_steps != Some(0)),
        "provide at most 32 paths with distinct endpoints and positive maxSteps"
    );
    if let Some(r) = &s.random {
        ensure!(
            s.starts.is_none()
                && s.size.is_none()
                && s.terrain.is_empty()
                && s.roads.is_empty()
                && s.home_ore.is_none(),
            "random owns terrain, roads, starts, size and home ore"
        );
        ensure!(
            s.players <= 8
                && r.map_type <= 4
                && r.size <= 3
                && r.hills <= 100
                && r.water <= 100
                && r.vegetation <= 100
                && r.resources <= 3,
            "invalid RMG options"
        );
    } else {
        ensure!(
            s.size
                .is_some_and(|[w, h]| (32..=224).contains(&w) && (32..=224).contains(&h)),
            "size must be two interior dimensions, 32..224"
        );
        ensure!(
            s.starts
                .as_ref()
                .is_none_or(|v| v.len() == usize::from(s.players)),
            "one start per player required"
        );
    }
    Ok(s)
}

fn initial(s: &Recipe, data: Option<&Catalog>) -> Result<MapFile> {
    let opts = RmgOptions {
        theater: s.theater as i32,
        seed: s.seed.into(),
        num_players: s.players.into(),
        ..Default::default()
    };
    if let Some(random) = &s.random {
        return data
            .context("random terrain requires --data")?
            .random_map(opts, random);
    }
    let [width, height] = s.size.context("size required")?;
    let mut map = rmg::emit::empty_map_file(&opts, width.into(), height.into());
    let [w, h] = [map.header.width as i32, map.header.height as i32];
    // Same diagonal order as the RMG emitter. The exterior border is real
    // terrain, never missing or replaced by a rectangular W x H array.
    for sum in w + 1..=w + 2 * h {
        for x in 1..w + h {
            let y = sum - x;
            if size_diamond_contains(w, h, (x as i16, y as i16)) {
                map.cells.push(MapCell {
                    rx: x as u16,
                    ry: y as u16,
                    tile_index: 0,
                    sub_tile: 0,
                    z: 0,
                    legacy_ice_byte: 0,
                });
            }
        }
    }
    terrain::paint(&mut map, s, data)?;
    layout::place_starts(&mut map, s)?;
    Ok(map)
}

pub(super) fn generate(spec: &Value) -> Result<(Vec<u8>, Value)> {
    compile(spec, None)
}

pub(super) fn generate_with_data(spec: &Value, data: Option<&Path>) -> Result<(Vec<u8>, Value)> {
    if data.is_none() {
        return generate(spec);
    }
    compile(spec, data)
}

fn compile(spec: &Value, data: Option<&Path>) -> Result<(Vec<u8>, Value)> {
    let s = recipe(spec)?;
    let theater = rmg::emit::theater_name(s.theater as i32);
    let stock = data.map(|path| Catalog::open(path, theater)).transpose()?;
    let mut map = initial(&s, stock.as_ref())?;
    layout::populate(&mut map, &s, stock.as_ref())?;

    let base = survey::Grid::from_map(&map, stock.as_ref())?;
    let starts = start_list(&map, s.players)?;
    let (preview, header) = base.preview(&starts, false)?;
    let text = multiplayer_map_text(
        &map,
        &s.name,
        2,
        s.players.into(),
        Some(ExportPreview {
            width: preview.width,
            height: preview.height,
            rgba: &preview.rgba,
        }),
        Some(&header),
    );
    let bytes = layout::link_transfers(&map, text)?;
    ensure!(
        bytes.len() <= MAX_BYTES,
        "map exceeds the lobby limit of 8 MiB"
    );
    let decoded = MapFile::from_bytes(&bytes).map_err(|e| anyhow!("reloading map: {e}"))?;
    ensure!(
        decoded.preview.decoded.is_some()
            && preview_source_bounds_from_verified_source(&decoded.ini).as_ref() == Some(&header),
        "map preview round trip failed"
    );
    ensure!(
        decoded.cells.len() == map.cells.len()
            && decoded.entities.len() == map.entities.len()
            && decoded.overlays.len() == map.overlays.len()
            && decoded.terrain_objects.len() == map.terrain_objects.len()
            && start_list(&decoded, s.players)? == starts,
        "map round trip lost positions"
    );
    let transfers = layout::transfer_slots(&s);
    let trigger_count = s.triggers.len() + transfers.len();
    ensure!(
        decoded.triggers.len() == trigger_count
            && decoded.actions.len() == trigger_count
            && decoded.events.len() == trigger_count
            && decoded.tags.len() == trigger_count,
        "map round trip lost trigger data"
    );
    layout::check_placements(&map, &decoded)?;
    base.check_tiles(&decoded)?;
    let mut report = inspect(&decoded, stock.as_ref(), &s.constraints, &bytes)?;
    ensure!(
        report["ok"] == true,
        "map constraints failed: {}",
        report["issues"]
    );
    report["seed"] = json!(s.seed);
    report["transfers"] = json!(transfers);
    report["generator"] = json!(if s.random.is_some() { "rmg" } else { "plan" });
    Ok((bytes, report))
}

fn start_list(map: &MapFile, n: u8) -> Result<Vec<Point>> {
    (0..u32::from(n))
        .map(|i| {
            let wp = map
                .waypoints
                .get(&i)
                .with_context(|| format!("missing start {i}"))?;
            Ok([wp.rx, wp.ry])
        })
        .collect()
}

fn inspect(map: &MapFile, stock: Option<&Catalog>, limits: &Limits, bytes: &[u8]) -> Result<Value> {
    let cap = skirmish_player_capacity(&map.ini);
    let points = multiplayer_start_waypoints_for_capacity(&map.waypoints, cap);
    ensure!(
        (2..=30).contains(&points.len()),
        "expected 2..30 start waypoints"
    );
    let starts = start_list(map, points.len() as u8)?;
    let grid = survey::Grid::from_map(map, stock)?;
    let mut report = grid.report(&starts, limits)?;
    report["theater"] = json!(map.header.theater);
    report["size"] = json!([map.header.local_width, map.header.local_height]);
    report["players"] = json!(starts.len());
    report["items"] = json!({"cells":map.cells.len(),"overlays":map.overlays.len(),"objects":map.entities.len(),
      "terrainObjects":map.terrain_objects.len(),"triggers":map.triggers.len(),"embeddedPreview":map.preview.decoded.is_some()});
    report["validation"] = json!(if stock.is_some() {
        "stock-theater"
    } else {
        "flat-only"
    });
    report["sha256"] = json!(sha256_hex(bytes));
    report["bytes"] = json!(bytes.len());
    Ok(report)
}

pub(super) fn analyze(bytes: &[u8]) -> Result<Value> {
    analyze_source(bytes, None)
}

pub(super) fn analyze_with_data(bytes: &[u8], data: Option<&Path>) -> Result<Value> {
    if data.is_none() {
        return analyze(bytes);
    }
    analyze_source(bytes, data)
}

fn analyze_source(bytes: &[u8], data: Option<&Path>) -> Result<Value> {
    ensure!(bytes.len() <= MAX_BYTES, "map exceeds 8 MiB");
    let map = MapFile::from_bytes(bytes).map_err(|e| anyhow!("loading map: {e}"))?;
    let theater = map.header.theater.to_ascii_uppercase();
    ensure!(
        matches!(
            theater.as_str(),
            "TEMPERATE" | "SNOW" | "URBAN" | "DESERT" | "NEWURBAN" | "LUNAR"
        ),
        "unsupported theater"
    );
    let stock = data.map(|path| Catalog::open(path, &theater)).transpose()?;
    inspect(&map, stock.as_ref(), &Limits::default(), bytes)
}

pub(super) fn describe() -> Value {
    json!({
        "version":1,
        "coordinates":"[rx,ry] in game cells. Rectangles [x,y,width,height] follow the two cell axes. Interior W,H has Size W+4,H+12 and LocalSize 2,5,W,H.",
        "required":["version","name","players","size OR random"],
        "theater":["TEMPERATE","SNOW","URBAN","DESERT","NEWURBAN"],
        "seed":"u16, default 0",
        "players":"2..30. Omit starts to generate slots clockwise, or supply exactly this many points.",
        "size":"[32..224,32..224] interior dimensions",
        "random":{"mapType":"0..4","size":"0..3","hills":"0..100","water":"0..100","vegetation":"0..100","resources":"0..3","fair":"bool, optional","limits":"2..8 players. Requires --data. Excludes size, terrain, roads, starts and homeOre."},
        "terrain":{"limit":128,"requires":"--data","rect":["water","pave","green","sand","rough","hill","plateau"],
            "hill":"levels 1..4","plateau":"ramps: one or more of N,E,S,W",
            "stamp":"kind template, at [rx,ry], tile integer and level 0..12"},
        "roads":"up to 128. from/to on one axis, 3 cells wide. bridge:true requires exactly one water crossing. Requires --data.",
        "homeOre":"default true. Each start receives one nearby field in plan mode.",
        "deposits":"up to 128. at, radius 1..12, density 1..12, gems (optional bool)",
        "objects":{"limit":2048,"kind":["unit","building","infantry","aircraft","tree","ship","shipyard"],"fields":["type","at","owner?","facing?","health?","footprint?","transferToSlot?"],"owner":"Neutral, computer or human (units only). transferToSlot grants a neutral building or shipyard to a zero-based start slot via a time-zero trigger. Multiple triggers can resolve on different simulation frames."},
        "lighting":"ambient, red, green, blue in 0..2, optional ground and level",
        "triggers":"up to 64. elapsed time (after in simulation seconds) with revealAll or setAmbient. Values use the engine's integer units.",
        "constraints":{"minBaseCells":"0..361 flat cells within 9","minOre":"units within 24 movement steps, gems count double","maxOreSpread":"max minus min","minRoutes":"0..4 conservative disjoint routes per pair. 0 allows islands.","sharedSea":"require a shared water component with 3x3 space near each start",
            "paths":"up to 32. from and to game cells. Optional sea:true for ships, maxSteps for a route budget"},
        "diagnostic":"Static planning only. Verify the actual map in simulations with the target mod and players.",
        "examples":{"range":serde_json::from_str::<Value>(RANGE).unwrap_or(Value::Null),
                    "random":serde_json::from_str::<Value>(RANDOM).unwrap_or(Value::Null),
                    "straits":serde_json::from_str::<Value>(STRAITS).unwrap_or(Value::Null)}
    })
}
