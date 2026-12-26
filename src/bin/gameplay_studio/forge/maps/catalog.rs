//! Read the same theater templates, overlays and rules as the generator.
//! No embedded copies of map tiles and no guessed flat tile identifiers.
use super::*;
use rmg::{
    RmgSettings,
    build::{self, GenerationObjects, ResolvedTheaterInputs},
    phases::shore::{TileBlock, TileBlocks},
    theater_blocks::TheaterTileBlocks,
};
use vera20k_core::{
    assets::asset_manager::{AssetManager, MediaArchiveMode},
    map::theater::{self, TilesetLookup},
    rules::{
        overlay_types::OverlayTypeRegistry,
        terrain_rules::{TerrainRules, tmp_terrain_to_land_type},
    },
};

pub(super) struct Catalog {
    pub input: ResolvedTheaterInputs,
    templates: TheaterTileBlocks,
    lookup: TilesetLookup,
    settings: RmgSettings,
    land: TerrainRules,
    rules: IniFile,
    art: IniFile,
}

pub(super) fn entry<'a>(ini: &'a IniFile, section: &str, key: &str) -> Option<&'a str> {
    ini.section(section)?.read_name(key, 4096)
}

impl Catalog {
    pub(super) fn open(path: &Path, theater: &str) -> Result<Self> {
        let mut assets = AssetManager::new(path, MediaArchiveMode::STOCK_DIGITAL)
            .and_then(|a| a.with_ini_roots(&Default::default()))
            .map_err(|e| anyhow!("opening game archives: {e}"))?;
        let read = |name: &str| -> Result<IniFile> {
            let bytes = assets
                .get_ref(name)
                .with_context(|| format!("missing {name} in --data"))?;
            IniFile::from_bytes(bytes).map_err(|e| anyhow!("reading {name}: {e}"))
        };
        let rules = read("rulesmd.ini")?;
        let art = read("artmd.ini")?;
        let land = TerrainRules::from_ini(&rules);
        let overlays = OverlayTypeRegistry::from_ini(&rules, Some(&art));
        let back = rules
            .section("General")
            .map_or(0, |s| s.read_int("CliffBackImpassability", 0) as u8);
        let settings = RmgSettings::load(&assets);
        let td = theater::load_theater(&mut assets, theater)
            .with_context(|| format!("cannot load theater {theater}"))?;
        let input =
            ResolvedTheaterInputs::from_theater(&td, &land, &overlays, back, &settings.extras);
        let templates = TheaterTileBlocks::build(&td.lookup, |name| assets.get_ref(name));
        Ok(Self {
            input,
            templates,
            lookup: td.lookup,
            settings,
            land,
            rules,
            art,
        })
    }

    pub(super) fn random_map(&self, mut options: RmgOptions, r: &Random) -> Result<MapFile> {
        if let Some(missing) = self
            .templates
            .missing_cliff_tile(&self.lookup, self.input.ids.cliffs.cliff_set)
        {
            bail!("RMG missing cliff {}", missing.filename)
        }
        options.map_type = i32::from(r.map_type);
        options.width = i32::from(r.size);
        options.height = i32::from(r.size);
        options.water_amount = i32::from(r.water);
        options.ruggedness = i32::from(r.hills);
        options.vegetation = i32::from(r.vegetation);
        options.resources = i32::from(r.resources);
        options.tiberium = 50;
        options.fair_starts = r.fair;
        options.accessibility = 80;
        options.region_size = 50;
        options.normalize();
        let (generated, _) = build::generate_map(
            &options,
            &self.settings,
            &self.input,
            &self.templates,
            &GenerationObjects::tech(&[], false),
        )
        .into_parts();
        ensure!(
            generated.unfilled_start_slots == 0,
            "RMG could not fill all starts. Change seed or size."
        );
        Ok(generated.map_file)
    }

    pub(super) fn block(&self, tile: i32) -> Result<&TileBlock> {
        let b = self
            .templates
            .block(tile)
            .with_context(|| format!("missing TMP template {tile}"))?;
        ensure!(
            (1..=256).contains(&b.width)
                && (1..=256).contains(&b.height)
                && (b.width * b.height) as usize == b.subtiles.len()
                && b.subtiles.len() <= 256
                && b.subtiles.iter().any(Option::is_some),
            "invalid stamp template {tile}"
        );
        Ok(b)
    }

    pub(super) fn terrain(&self, c: &MapCell) -> Result<(LandType, u8)> {
        let tile = self.lookup.translate_legacy_map_tile_index(c.tile_index);
        if matches!(tile, 0 | -1 | 65535) {
            ensure!(
                c.sub_tile == 0,
                "invalid clear subtile at {},{}",
                c.rx,
                c.ry
            );
            return Ok((LandType::Clear, 0));
        }
        let sub = self
            .templates
            .block(tile)
            .and_then(|b| b.subtiles.get(usize::from(c.sub_tile)))
            .and_then(Option::as_ref)
            .with_context(|| format!("invalid TMP {tile}/{} at {},{}", c.sub_tile, c.rx, c.ry))?;
        Ok((tmp_terrain_to_land_type(sub.terrain), sub.slope))
    }

    pub(super) fn ground(&self, land: LandType) -> (bool, bool) {
        let walk = !self.input.wheel_impassable[land.as_index() as usize]
            && !self.land.row(land).ground_blocked;
        (walk, self.land.row(land).buildable)
    }

    pub(super) fn foundation(&self, name: &str) -> Option<Point> {
        let image = entry(&self.rules, name, "Image").unwrap_or(name);
        // Honor ART's second pass by type ID. Retain the enclosing extent
        // for a nonrectangular foundation, including 3x3Refinery's notch.
        let read = |id: &str| {
            let text = entry(&self.art, id, "Foundation")?;
            let def = vera20k_core::rules::foundation::foundation_def(text);
            (def.name.eq_ignore_ascii_case(text) && def.width > 0 && def.height > 0)
                .then_some([def.width, def.height])
        };
        let typed = read(name);
        typed
            .filter(|&dims| dims != [1, 1])
            .or_else(|| read(image))
            .or(typed)
    }
}

pub(super) fn material(c: &MapCell, data: Option<&Catalog>) -> Result<(LandType, u8)> {
    if let Some(stock) = data {
        return stock.terrain(c);
    }
    ensure!(
        matches!(c.tile_index, 0 | -1 | 65535) && c.sub_tile == 0,
        "non-flat map requires --data to resolve terrain"
    );
    Ok((LandType::Clear, 0))
}
