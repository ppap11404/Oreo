//! Tests for SHP sprite atlas key collection and deduplication.

use super::*;
use crate::assets::asset_manager::MediaArchiveMode;
use crate::util::save_codec;

/// Whether `atlas` covers every live anim's colour remap, asked as the atlas
/// check asks it of the anims whose look changed.
fn atlas_covers_anim_remaps(
    atlas: Option<&SpriteAtlas>,
    sim: &crate::sim::world::Simulation,
    colors: &HouseColorMap,
) -> bool {
    let anims: Vec<_> = sim.anims().map(|(_, anim)| anim).collect();
    atlas_covers_changes(
        atlas,
        &[],
        &anims,
        std::iter::empty(),
        sim.interner(),
        None,
        colors,
    )
}

struct StoredFrameTestDirectory(std::path::PathBuf);

impl StoredFrameTestDirectory {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "vera20k-shp-stored-frame-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir(&path).expect("create SHP loader fixture directory");
        Self(path)
    }
}

impl Drop for StoredFrameTestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn make_shp_key(type_id: &str, facing: u8) -> ShpSpriteKey {
    ShpSpriteKey {
        palette_context: crate::render::sprite_atlas::ShpPaletteContext::Legacy,
        type_id: type_id.into(),
        facing,
        frame: 0,
        house_color: HouseColorIndex::default(),
    }
}

/// One placed object of `type_id` owned by "Americans", and the interner
/// that resolves it.
fn one_object_world(
    type_id: &str,
    category: EntityCategory,
) -> (
    crate::sim::entity_store::EntityStore,
    crate::sim::intern::StringInterner,
) {
    let mut entity =
        crate::sim::game_entity::GameEntity::test_default(1, type_id, "Americans", 5, 5);
    entity.set_category_for_test(category);
    entity.set_is_voxel_for_test(false);
    let mut store = crate::sim::entity_store::EntityStore::new();
    store.insert(entity);
    (store, crate::sim::intern::test_interner())
}

#[test]
#[ignore = "requires the retail archives and a headless wgpu adapter"]
fn retail_gapowr_atlas_registers_native_embedded_shadow_frames() {
    let root = std::path::PathBuf::from(
        std::env::var("RA2_DIR").expect("set RA2_DIR to the retail game directory"),
    );
    let scenario = crate::headless_scenario::load(&root, "Dustbowl.mmx", 0x0B21_D6E5)
        .expect("retail TEMPERATE scenario loads");
    let mut assets =
        AssetManager::new(&root, MediaArchiveMode::STOCK_DIGITAL).expect("retail archives load");
    let theater_name = scenario.map.header.theater.clone();
    let theater = crate::map::theater::load_theater(&mut assets, &theater_name)
        .expect("retail theater loads");
    let rules = &scenario.runtime.resources.rules;
    let art = rules.art();
    let source = load_shp_source(
        &assets,
        "GAPOWR",
        None,
        theater.extension,
        &theater_name,
        Some(rules),
        Some(art),
        ShpImageKind::Object,
    )
    .expect("retail GAPOWR SHP resolves through its rules and theater image");
    assert_eq!(source.found_name, "GGPOWR.SHP");
    assert_eq!(source.shp.frames.len(), 6);

    let gpu = crate::render::terrain_draw_gpu_tests::Gpu::new();
    let batch = BatchRenderer::new_with_device(
        &gpu.device,
        &gpu.queue,
        wgpu::TextureFormat::Bgra8UnormSrgb,
    );
    let house_colors = HouseColorMap::from([("Americans".to_string(), HouseColorIndex(2))]);
    let remaps = HashSet::new();
    let cell_drawers = HashSet::new();
    let extra_building_types = ["GAPOWR"];
    let frozen_body = ShpSpriteKey {
        palette_context: ShpPaletteContext::SelectedScheme,
        type_id: "GAPOWR".into(),
        facing: 0,
        frame: 1,
        house_color: HouseColorIndex(2),
    };
    let frozen_keys = HashSet::from([frozen_body.clone()]);
    let sprites = build_sprite_atlas(
        &gpu.device,
        &gpu.queue,
        &batch,
        scenario.runtime.simulation.entities(),
        &assets,
        &theater.unit_palette,
        theater.extension,
        &theater_name,
        Some(rules),
        Some(art),
        &house_colors,
        &extra_building_types,
        &remaps,
        &cell_drawers,
        &frozen_keys,
        Some(&theater.iso_palette),
        None,
        Some(scenario.runtime.simulation.interner()),
    )
    .expect("the production object atlas builds from retail rules, ART, theater and SHPs");
    assert_eq!(sprites.object_shp_frame_count("GAPOWR"), Some(6));

    let key = |frame| ShpSpriteKey {
        palette_context: ShpPaletteContext::Legacy,
        type_id: "GAPOWR".into(),
        facing: 0,
        frame,
        house_color: HouseColorIndex(2),
    };
    assert!(
        sprites.get(&key(0)).is_some(),
        "retail body frame 0 is resident"
    );
    assert!(
        sprites.get(&key(1)).is_some(),
        "retail body frame 1 is resident"
    );
    for (body_frame, shadow_frame) in [(0, 3), (1, 4)] {
        assert!(
            sprites.get(&key(shadow_frame)).is_some(),
            "native body frame {body_frame} requires retail GGPOWR shadow frame {shadow_frame}"
        );
    }
    assert!(sprites.get(&frozen_body).is_some());
    assert!(
        sprites
            .get(&ShpSpriteKey {
                frame: 4,
                ..frozen_body
            })
            .is_some()
    );
    assert!(atlas_covers_sprite_keys(
        Some(&sprites),
        &frozen_keys,
        Some(rules)
    ));
}

#[test]
fn registered_underscore_building_requests_make_frames_from_buildup_asset() {
    use crate::rules::ini_parser::IniFile;
    use crate::rules::object_type::ObjectCategory;

    let art_ini = IniFile::from_str(
        "[GAGATE_A]\nImage=GAGATE_A\nBuildup=GAGATE_A\nGateStages=9\n\
         [YAMOBILE]\nImage=YAMOBILE\nBuildup=GAGATE_A\n",
    );
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(
            "[BuildingTypes]\n0=GAGATE_A\n[VehicleTypes]\n0=YAMOBILE\n\
             [GAGATE_A]\nStrength=1000\n[YAMOBILE]\nStrength=100\n",
        ),
        &art_ini,
    )
    .expect("make-atlas rules");
    rules.install_art_data(ArtRegistry::from_ini(&art_ini));
    assert_eq!(
        rules.object("GAGATE_A").unwrap().category,
        ObjectCategory::Building
    );
    assert_eq!(
        rules.object("YAMOBILE").unwrap().category,
        ObjectCategory::Vehicle
    );

    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
    std::fs::create_dir_all(&root).expect("create workspace SHP fixture root");
    let directory = StoredFrameTestDirectory(root.join(format!(
        "gagate-make-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed),
    )));
    std::fs::create_dir(&directory.0).expect("create workspace SHP fixture directory");
    let frames: Vec<_> = (0..20).map(|frame| ([2, 2], (frame + 1) as u8)).collect();
    std::fs::write(directory.0.join("GTGATE_A.SHP"), raw_shp(&frames))
        .expect("write make SHP fixture");
    let assets = AssetManager::from_loose_root_for_test(&directory.0);
    let colors = HouseColorMap::from([("Americans".to_string(), HouseColorIndex(2))]);
    let (mut world, _) = one_object_world("GAGATE_A", EntityCategory::Structure);
    let mut vehicle =
        crate::sim::game_entity::GameEntity::test_default(2, "YAMOBILE", "Americans", 6, 5);
    vehicle.set_category_for_test(EntityCategory::Unit);
    vehicle.set_is_voxel_for_test(false);
    world.insert(vehicle);
    let interner = crate::sim::intern::test_interner();
    let new_objects: HashSet<_> = object_pairs(&world, &colors, &[], Some(&interner))
        .map(|(type_id, color)| (type_id.to_owned(), color))
        .collect();

    let mut needed = HashSet::new();
    let mut make_frame_counts = HashMap::new();
    let mut object_shp_frame_counts = HashMap::new();
    let mut shp_files = HashMap::new();
    collect_building_make_asset_requests(
        &mut needed,
        &mut make_frame_counts,
        &mut object_shp_frame_counts,
        &mut shp_files,
        &new_objects,
        &assets,
        Some(&rules),
        rules.art(),
        "TEMPERATE",
        None,
    );

    assert_eq!(make_frame_counts.get("GAGATE_A_MAKE"), Some(&10));
    assert_eq!(object_shp_frame_counts.get("GAGATE_A_MAKE"), Some(&20));
    assert_eq!(
        shp_files
            .get(&(ShpImageKind::Object, "GAGATE_A_MAKE".to_owned()))
            .map(String::as_str),
        Some("GTGATE_A.SHP")
    );
    for frame in 0..20 {
        assert!(needed.contains(&ShpSpriteKey {
            palette_context: ShpPaletteContext::Legacy,
            type_id: "GAGATE_A_MAKE".into(),
            facing: 0,
            frame,
            house_color: HouseColorIndex(2),
        }));
    }
    assert!(!make_frame_counts.contains_key("YAMOBILE_MAKE"));
}

/// A completed `Gate=yes` body is frame 0 above ConditionYellow and
/// `GateStages + 1` at or below it (`GetCurrentFrame @ 0x0043EF90`,
/// `0x0043F0BD..0x0043F0F5`); DrawBody's Mission Open arm
/// (`0x0043D546..0x0043D68F`) draws stages `0..GateStages - 1`, plus
/// `GateStages + 1` when damaged. Every one of those frames, and its embedded
/// shadow, must be admitted with the type: a key the atlas lacks draws
/// nothing, which hid the whole retail GAGATE_A once its health dropped
/// (#3592). Before this coverage only frames 0/1 and their shadows were.
#[test]
fn gate_structure_keys_cover_every_stage_and_damaged_stage_frame() {
    use crate::rules::ini_parser::IniFile;

    let art_ini = IniFile::from_str("[GAGATE_A]\nImage=GAGATE_A\nGateStages=9\n");
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str("[BuildingTypes]\n0=GAGATE_A\n[GAGATE_A]\nStrength=100\nGate=yes\n"),
        &art_ini,
    )
    .expect("gate atlas rules");
    rules.install_art_data(ArtRegistry::from_ini(&art_ini));
    assert!(rules.object("GAGATE_A").unwrap().gate);
    assert_eq!(
        rules
            .art()
            .resolve_metadata_entry("GAGATE_A", "GAGATE_A")
            .unwrap()
            .building_gate_stages,
        9
    );

    // Retail G?GATE_A: 42 physical frames, 21 bodies then their 21 shadows.
    let directory = StoredFrameTestDirectory::new();
    let frames: Vec<_> = (0..42).map(|frame| ([2, 2], (frame + 1) as u8)).collect();
    std::fs::write(directory.0.join("GTGATE_A.SHP"), raw_shp(&frames))
        .expect("write gate body SHP fixture");
    let assets = AssetManager::from_loose_root_for_test(&directory.0);
    let (world, interner) = one_object_world("GAGATE_A", EntityCategory::Structure);
    let color = HouseColorIndex(2);
    let pairs = HashSet::from([("GAGATE_A".to_string(), color)]);
    let mut needed = HashSet::new();
    let sources = insert_new_object_keys(
        &mut needed,
        &pairs,
        &world,
        Some(&interner),
        &assets,
        "tem",
        "TEMPERATE",
        Some(&rules),
        Some(rules.art()),
        None,
    );
    assert_eq!(
        sources[&(ShpImageKind::Object, "GAGATE_A".to_owned())]
            .as_ref()
            .expect("gate body SHP is the shadow half's owner")
            .shp
            .frames
            .len(),
        42
    );

    let frames: HashSet<u16> = needed
        .iter()
        .filter(|key| key.type_id == "GAGATE_A" && key.house_color == color)
        .map(|key| key.frame)
        .collect();
    // Bodies: stages 0..=8 and their damaged counterparts 10..=18; frame 9
    // is never selected. Shadows: each body plus half the physical count.
    let expected: HashSet<u16> = (0..=8)
        .chain(10..=18)
        .flat_map(|frame| [frame, frame + 21])
        .collect();
    assert_eq!(frames, expected);
}

/// Ares BuildingClass_GetStaticImageFrame (100149E0, hook 0x43EFB3): a
/// `Firestorm.Wall` body draws its connection frame (UpdateFirewall
/// 10013280), so the atlas holds each one its SHP has, with its shadow. With
/// only frames 0/1 a section joined to its neighbours drew nothing.
#[test]
fn an_ares_firestorm_wall_body_holds_every_connection_frame_its_shp_has() {
    use crate::rules::ini_parser::IniFile;

    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let art_ini = IniFile::from_str("[FSWALL]\nFoundation=1x1\n");
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(
            "[BuildingTypes]\n0=FSWALL\n[FSWALL]\nStrength=300\nFirestorm.Wall=yes\n",
        ),
        &art_ini,
    )
    .expect("firestorm wall rules");
    rules.install_art_data(ArtRegistry::from_ini(&art_ini));

    // 32 physical frames: the 16 unpowered bodies, then their shadows.
    let directory = StoredFrameTestDirectory::new();
    let frames: Vec<_> = (0..32).map(|frame| ([2, 2], (frame + 1) as u8)).collect();
    std::fs::write(directory.0.join("FSWALL.SHP"), raw_shp(&frames)).expect("write FSWALL.SHP");
    let assets = AssetManager::from_loose_root_for_test(&directory.0);
    let (world, interner) = one_object_world("FSWALL", EntityCategory::Structure);
    let color = HouseColorIndex(2);
    let mut needed = HashSet::new();
    insert_new_object_keys(
        &mut needed,
        &HashSet::from([("FSWALL".to_string(), color)]),
        &world,
        Some(&interner),
        &assets,
        "tem",
        "TEMPERATE",
        Some(&rules),
        Some(rules.art()),
        None,
    );
    let frames: HashSet<u16> = needed
        .iter()
        .filter(|key| key.type_id == "FSWALL" && key.house_color == color)
        .map(|key| key.frame)
        .collect();
    // A section joined north and south draws frame 5, east and west 10; the
    // powered frames 32..=47 lie past this SHP.
    let expected: HashSet<u16> = (0..=15).flat_map(|frame| [frame, frame + 16]).collect();
    assert_eq!(frames, expected);
}

#[test]
fn building_anim_shadow_frames_follow_each_attached_palette_context() {
    let directory = StoredFrameTestDirectory::new();
    std::fs::write(directory.0.join("YGTEST.SHP"), raw_shp(&[([2, 2], 1); 4]))
        .expect("write four physical animation frames");
    let assets = AssetManager::from_loose_root_for_test(&directory.0);
    for (cell_drawer, context) in [
        ("yes", ShpPaletteContext::AnimScheme),
        ("no", ShpPaletteContext::GlobalAnim),
    ] {
        let art = ArtRegistry::from_ini(&crate::rules::ini_parser::IniFile::from_str(&format!(
            "[YATEST]\nShadow=yes\nLoopEnd=2\nShouldUseCellDrawer={cell_drawer}\n"
        )));
        let mut needed = HashSet::new();
        let mut counts = HashMap::new();
        let mut files = HashMap::new();
        for color in [HouseColorIndex(1), HouseColorIndex(2)] {
            register_building_anim(
                &mut needed,
                &mut counts,
                &mut files,
                &assets,
                &art,
                "YATEST",
                2,
                color,
                "tem",
                "TEMPERATE",
                None,
            );
            for frame in 0..4 {
                assert!(needed.contains(&ShpSpriteKey {
                    palette_context: context,
                    type_id: "YATEST".into(),
                    facing: 0,
                    frame,
                    house_color: if context == ShpPaletteContext::GlobalAnim {
                        HouseColorIndex(0)
                    } else {
                        color
                    },
                }));
            }
        }
        assert_eq!(counts["YATEST"], (2, 4));
        assert_eq!(
            files[&(ShpImageKind::Animation, "YATEST".to_owned())],
            "YGTEST.SHP"
        );
        assert_eq!(needed.len(), if cell_drawer == "yes" { 8 } else { 4 });
    }
}

/// An SHP(TS) of raw frames at the canvas origin, each `size` filled with its
/// palette index; the canvas is the largest frame.
fn raw_shp(frames: &[([u32; 2], u8)]) -> Vec<u8> {
    let canvas = |axis: usize| frames.iter().map(|(size, _)| size[axis]).max().unwrap_or(0);
    let mut data = Vec::new();
    for word in [0, canvas(0), canvas(1), frames.len() as u32] {
        data.extend_from_slice(&(word as u16).to_le_bytes());
    }
    let mut offset = 8 + frames.len() * 24;
    for &([width, height], _) in frames {
        for word in [0, 0, width, height] {
            data.extend_from_slice(&(word as u16).to_le_bytes());
        }
        data.extend_from_slice(&[0u8; 12]);
        data.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
        offset += (width * height) as usize;
    }
    for &([width, height], index) in frames {
        data.extend(std::iter::repeat_n(index, (width * height) as usize));
    }
    data
}

#[test]
fn required_cell_drawer_keeps_valid_blank_frames_out_of_the_atlas() {
    let source = ShpSource::decode(
        SharedBytes::from(std::sync::Arc::<[u8]>::from(raw_shp(&[
            ([2, 2], 1),
            ([0, 0], 0),
        ]))),
        "CELLTEST.TEM".into(),
        (0, 0),
    )
    .unwrap();
    let mut key = make_shp_key("CELLTEST", 0);
    key.palette_context = ShpPaletteContext::AnimCell;
    let work = ShpRasterWork {
        keys: (0..=1)
            .map(|frame| ShpRasterKey {
                key: ShpSpriteKey {
                    frame,
                    ..key.clone()
                },
                source: 0,
                palette: 0,
                infantry: false,
                required: true,
            })
            .collect(),
        sources: vec![Some(ShpRasterSource::Decoded(source))],
        render_palettes: vec![Palette::from_rgb(|i| [i, i, i])],
        rows: ShpPalettes::default(),
        harvest_overlay: None,
        max_rows: 256,
    };
    let ShpRaster::Drawn {
        rendered,
        unrenderable,
        ..
    } = work.render().0
    else {
        panic!("a blank animation frame must not abandon the atlas");
    };
    assert_eq!(rendered.len(), 1);
    assert_eq!(rendered[0].key.frame, 0);
    assert_eq!(unrenderable, [ShpSpriteKey { frame: 1, ..key }]);
}

/// Retail Manhattan: the Statue of Liberty (`[CANEWY04] Palette=lib`) is the
/// one custom-palette type; every theater has its `LIB<suffix>.PAL`
/// (`0x00627590`), and the statue's body bakes against `LIBUBN.PAL` with the
/// house ramp over 16..31 (`0x0068C3B0`), not against the unit palette.
#[test]
#[ignore = "slow; CI runs it"]
fn retail_statue_bakes_against_the_theater_lib_palette() {
    let Some(battle) =
        crate::rules::retail_ini_fixture::retail_battle_rules_for_map("MANHATTA.MAP")
    else {
        return;
    };
    let rules = &battle.rules;
    let (_, assets) = crate::rules::retail_ini_fixture::retail_assets()
        .expect("Battle rules came from the explicit retail install");
    let custom: Vec<&str> = rules
        .all_objects()
        .filter(|o| o.custom_palette_name().is_some())
        .map(|o| o.id.as_str())
        .collect();
    assert_eq!(custom, ["CANEWY04"]);
    for suffix in ["tem", "sno", "urb", "des", "ubn", "lun"] {
        assert!(
            rules
                .load_extra_building_palette(&assets, suffix, None)
                .is_some(),
            "LIB{suffix}.PAL"
        );
    }

    let (name, lib) = rules
        .load_extra_building_palette(&assets, "ubn", None)
        .unwrap();
    assert_eq!(name, "lib");
    assert_eq!(
        lib.to_rgba_bytes(),
        Palette::from_bytes(assets.get_ref("LIBUBN.PAL").unwrap())
            .unwrap()
            .to_rgba_bytes(),
        "<name><theater suffix>.PAL"
    );
    let unit = Palette::from_bytes(assets.get_ref("unitubn.pal").unwrap()).unwrap();
    let key = ShpSpriteKey {
        palette_context: ShpPaletteContext::Legacy,
        type_id: "CANEWY04".into(),
        facing: 0,
        frame: 0,
        house_color: HouseColorIndex(3),
    };
    let choice = sprite_palette_for_key(
        &key,
        Some(rules.art()),
        &HashSet::new(),
        &HashSet::new(),
        Some(&HashSet::from(["CANEWY04".to_string()])),
        &AresCustomPalettes::default(),
    );
    assert_eq!(choice, SpritePaletteChoice::ExtraBuilding);
    let source = load_shp_source(
        &assets,
        "CANEWY04",
        None,
        "ubn",
        "NEWURBAN",
        Some(rules),
        Some(rules.art()),
        ShpImageKind::Object,
    )
    .expect("CGNEWY04.SHP");
    let mut palettes = ShpPalettes::default();
    let sprite = render_shp_key(&source, &lib, true, &key, Some(rules), &mut palettes)
        .expect("statue frame 0");
    let row = &palettes.colors[sprite.palette as usize];
    let ramp = rules.house_color_ramps.ramp(HouseColorIndex(3));
    assert_eq!(row, &lib.with_house_colors(ramp).to_rgba_bytes());
    assert_ne!(row, &unit.with_house_colors(ramp).to_rgba_bytes());
}

/// Production Rules layering, atlas load/refresh, texture growth and a real
/// indexed Batch sprite with a row beyond 255. Synthetic regression, not a
/// rendered retail/native parity claim. Actual mod resources are unnecessary.
#[test]
#[ignore = "requires a wgpu adapter; production indexed draw and palette texture readback"]
fn building_palette_groups_survive_refresh_and_palette_texture_growth() {
    use crate::render::{
        batch::{InstanceBufferPool, SpriteInstance},
        terrain_draw_gpu_tests::{Gpu, camera, clear, sprite},
    };
    use crate::rules::ini_parser::IniFile;
    use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
    for ares_way in [false, true] {
        let _ares = crate::rules::ares_switch::read_ares_way(ares_way);
        let directory = StoredFrameTestDirectory::new();
        let shp = raw_shp(&[([2, 2], 7), ([2, 2], 7)]);
        for name in [
            "A.SHP",
            "B.SHP",
            "MISS.SHP",
            "CELL.SHP",
            "AMK.SHP",
            "BMK.SHP",
            "WRECK.SHP",
        ] {
            std::fs::write(directory.0.join(name), &shp).unwrap();
        }
        for (name, rgb) in [
            ("FIRSTTEM.PAL", [63u8, 0, 0]),
            ("SECONDTEM.PAL", [0, 63, 0]),
        ] {
            let mut bytes = [0u8; 768];
            bytes[21..24].copy_from_slice(&rgb);
            std::fs::write(directory.0.join(name), bytes).unwrap();
        }
        let assets = AssetManager::from_loose_root_for_test(&directory.0);
        let art = IniFile::from_str(
            "[FIRST]\nPalette=first\nImage=A\nBuildup=AMK\n[EMPTY]\nImage=A\nBuildup=AMK\n\
         [B]\nPalette=second\nBuildup=BMK\n[MISS]\nPalette=absent\n[CELL]\nPalette=second\nTerrainPalette=yes\n[WRECK]\nEnd=2\n",
        );
        let mut layers = RulesLayerStack::new(IniFile::from_str(
            "[BuildingTypes]\n0=A\n1=B\n2=MISS\n3=CELL\n[A]\nImage=FIRST\nStrength=10\nDestroyAnim=WRECK\n[B]\nStrength=10\nDestroyAnim=WRECK\n[MISS]\nStrength=10\n[CELL]\nStrength=10\n[Animations]\n0=WRECK\n",
        ));
        layers.push(
            RulesLayerKind::Scenario,
            IniFile::from_str("[A]\nImage=EMPTY\n"),
        );
        let processed = layers.process_with_fixed_art(&art).unwrap();
        let mut rules = RuleSet::from_processed_rules(&processed).unwrap();
        let mut registry = ArtRegistry::from_ini(&art);
        registry.bind_anim_frame_count_for_test("WRECK", 2);
        rules.install_art_data(registry);
        assert_eq!(
            rules.object("A").unwrap().custom_palette_name(),
            Some("first")
        );
        let unit = Palette::from_rgb(|_| [0, 0, 252]);
        let cell = Palette::from_rgb(|_| [252, 252, 0]);
        let gpu = Gpu::new();
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;
        let batch = BatchRenderer::new_with_device(&gpu.device, &gpu.queue, format);
        let entities = crate::sim::entity_store::EntityStore::new();
        let colors =
            HouseColorMap::from([("Americans".to_owned(), crate::rules::house_colors::NO_REMAP)]);
        let no_remaps = HashSet::new();
        let no_cell_drawers = HashSet::new();
        let load = |types: &[&str], existing| {
            build_sprite_atlas(
                &gpu.device,
                &gpu.queue,
                &batch,
                &entities,
                &assets,
                &unit,
                "tem",
                "TEMPERATE",
                Some(&rules),
                Some(rules.art()),
                &colors,
                types,
                &no_remaps,
                &no_cell_drawers,
                &Default::default(),
                Some(&cell),
                existing,
                None,
            )
            .unwrap()
        };
        let key = |name: &str| ShpSpriteKey {
            house_color: crate::rules::house_colors::NO_REMAP,
            ..make_shp_key(name, 0)
        };
        let mut first = load(&["A"], None);
        let resident = *first.get(&key("A")).unwrap();
        let resident_unit_row = first.palettes.rows.get(&unit.to_rgba_bytes()).copied();
        let old_texture = first.palettes.texture.as_ref().unwrap().0.clone();
        let old_binding = first.pages[resident.page as usize]
            .texture
            .bind_group
            .clone();
        // Fill real atlas row storage before the late types arrive. B's distinct
        // Ares palette and CELL's terrain palette get high rows; OFF B correctly
        // reuses the already-resident Unit fallback row.
        let mut palettes = first.palettes.clone();
        for n in 0..300u16 {
            palettes
                .row(&Palette::from_rgb(|i| [i, n as u8, (n >> 8) as u8]))
                .unwrap();
        }
        first.append_sprites(&gpu.device, &gpu.queue, &batch, Vec::new(), palettes);
        assert_ne!(first.palettes.texture.as_ref().unwrap().0, old_texture);
        assert_ne!(
            first.pages[resident.page as usize].texture.bind_group,
            old_binding
        );
        let atlas = load(&["A", "B", "MISS", "CELL"], Some(first));
        assert_eq!(
            atlas.get(&key("A")).unwrap().source_palette,
            resident.source_palette
        );
        let red = Palette::from_rgb(|i| if i == 7 { [252, 0, 0] } else { [0; 3] });
        let green = Palette::from_rgb(|i| if i == 7 { [0, 252, 0] } else { [0; 3] });
        let b = if ares_way { &green } else { &unit };
        for (name, expected) in [
            ("A", &red),
            ("A_MAKE", &red),
            ("B", b),
            ("B_MAKE", b),
            ("MISS", &unit),
            ("CELL", &cell),
        ] {
            let row = atlas.get(&key(name)).unwrap().source_palette - 1;
            assert_eq!(
                atlas.palettes.colors[row as usize],
                expected.to_rgba_bytes(),
                "{name}"
            );
        }
        if !ares_way {
            assert_eq!(
                atlas.get(&key("B")).unwrap().source_palette,
                resident_unit_row.expect("the Unit fallback was already resident") + 1,
                "OFF B reuses the existing Unit palette row"
            );
        }
        let high_type = if ares_way { "B" } else { "CELL" };
        let high = *atlas.get(&key(high_type)).unwrap();
        assert!(
            high.source_palette > 256,
            "real sprite must reference a row beyond 255"
        );
        let reference = load(&[high_type], None);
        let low = *reference.get(&key(high_type)).unwrap();
        assert!(low.source_palette <= 256);
        // Exercise the real SpriteInstance u32 attribute, Batch shader and indexed
        // page binding, not just textureLoad at a manually selected high row.
        let draw = |atlas: &SpriteAtlas, entry: &ShpSpriteEntry| {
            let size = [2, 2];
            batch.write_camera(&gpu.queue, camera(size));
            let instance = SpriteInstance {
                uv_origin: entry.uv_origin,
                uv_size: entry.uv_size,
                source_palette: entry.source_palette,
                ..sprite([0.0; 2], entry.pixel_size, 0.0)
            };
            let mut pool = InstanceBufferPool::new();
            pool.upload_on_device(&gpu.device, &gpu.queue, "high_palette_row", &[instance]);
            let (buffer, count) = pool.get("high_palette_row").unwrap();
            let target = gpu.target(size, format);
            let color = target.create_view(&Default::default());
            let depth = gpu.target(size, wgpu::TextureFormat::Depth32Float);
            let depth_view = depth.create_view(&Default::default());
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            clear(
                &mut encoder,
                &color,
                &depth_view,
                65535,
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            );
            {
                let mut pass = crate::app::presentation::sidebar_render::begin_main_load_pass(
                    &mut encoder,
                    &color,
                    &depth_view,
                );
                batch.draw_with_buffer_no_depth(
                    &mut pass,
                    &atlas.page(entry.page as usize).unwrap().texture,
                    buffer,
                    count,
                );
            }
            let read = gpu.read(&mut encoder, &target);
            gpu.finish(encoder, &[read], size).remove(0)
        };
        let high_pixels = draw(&atlas, &high);
        let b_pixels = draw(&atlas, atlas.get(&key("B")).unwrap());
        assert_eq!(
            high_pixels,
            draw(&reference, &low),
            "high row indexed draw must match the same sprite at a low row"
        );
        assert!(
            high_pixels
                .chunks_exact(4)
                .any(|pixel| pixel[..3] != [0, 0, 0]),
            "the draw must cover a nonblack pixel"
        );
        let resident_pixels = draw(&atlas, atlas.get(&key("A")).unwrap());
        assert!(
            resident_pixels
                .chunks_exact(4)
                .any(|pixel| pixel[..3] != [0, 0, 0])
        );
        let resident_reference = load(&["A"], None);
        assert_eq!(
            resident_pixels,
            draw(
                &resident_reference,
                resident_reference.get(&key("A")).unwrap()
            ),
            "old resident page must still bind its colors after texture replacement"
        );

        // The same destroyed-building animation can need two palette groups for
        // one house. Only the surviving animations drive these refreshes; no donor
        // building or extra-building request remains in the world.
        use crate::sim::anim_class::AnimRemap;
        use crate::sim::components::AnimClassSpawnDescriptor;
        use crate::sim::world::Simulation;
        use crate::util::fixed_math::SimFixed;
        let mut sim = Simulation::new();
        let house = sim.intern("Americans");
        let first_palette = sim.intern("FIRST");
        let second_palette = sim.intern("second");
        let wreck = sim.intern("WRECK");
        let spawn = |sim: &mut Simulation| {
            sim.spawn_anim_object(
                &rules,
                AnimClassSpawnDescriptor::new(
                    wreck,
                    10,
                    10,
                    SimFixed::from_num(0),
                    SimFixed::from_num(0),
                    0,
                ),
            )
            .unwrap()
        };
        let first_anim = spawn(&mut sim);
        sim.anims_mut_for_test().set_anim_remap(
            first_anim,
            AnimRemap::ExtraBuildingScheme {
                house,
                palette: first_palette,
            },
        );
        let refresh = |sim: &Simulation, previous| {
            let remaps = collect_anim_remap_base_keys(sim, &colors);
            build_sprite_atlas(
                &gpu.device,
                &gpu.queue,
                &batch,
                sim.entities(),
                &assets,
                &unit,
                "tem",
                "TEMPERATE",
                Some(&rules),
                Some(rules.art()),
                &colors,
                &[],
                &remaps,
                &no_cell_drawers,
                &Default::default(),
                Some(&cell),
                previous,
                Some(sim.interner()),
            )
            .unwrap()
        };
        let first_remapped = refresh(&sim, Some(atlas));
        assert!(atlas_covers_anim_remaps(
            Some(&first_remapped),
            &sim,
            &colors
        ));
        let second_anim = spawn(&mut sim);
        sim.anims_mut_for_test().set_anim_remap(
            second_anim,
            if ares_way {
                AnimRemap::ExtraBuildingScheme {
                    house,
                    palette: second_palette,
                }
            } else {
                AnimRemap::House(house)
            },
        );
        assert!(!atlas_covers_anim_remaps(
            Some(&first_remapped),
            &sim,
            &colors
        ));
        let saved = save_codec::serialize(&sim).unwrap();
        let restored: Simulation = save_codec::deserialize(&saved).unwrap();
        let remapped = refresh(&restored, Some(first_remapped));
        assert!(atlas_covers_anim_remaps(
            Some(&remapped),
            &restored,
            &colors
        ));
        for (id, expected, pixels) in [
            (
                first_anim,
                &red,
                draw(
                    &resident_reference,
                    resident_reference.get(&key("A")).unwrap(),
                ),
            ),
            (second_anim, b, b_pixels),
        ] {
            let anim = restored.anim(id).unwrap();
            let anim_key = ShpSpriteKey {
                palette_context: anim_remap_context(anim),
                type_id: "WRECK".into(),
                facing: 0,
                frame: 0,
                house_color: crate::rules::house_colors::NO_REMAP,
            };
            let entry = remapped.get(&anim_key).unwrap();
            assert_eq!(
                remapped.palettes.colors[(entry.source_palette - 1) as usize],
                expected.to_rgba_bytes()
            );
            assert_eq!(
                draw(&remapped, entry),
                pixels,
                "surviving animation keeps its own palette"
            );
        }
    }
}

/// VERA-only, experimental (docs/en/zoom-one-pass.md, "picture streaming"): a
/// 4x picture's frames reach the atlas's pages at game pixels, one texel
/// each, and its file is handed on to stream at 4x while zoomed in.
#[test]
fn a_4x_picture_is_paged_at_game_pixels_and_streams_its_resolution() {
    use crate::rules::ini_parser::IniFile;
    let directory = StoredFrameTestDirectory::new();
    // 8x8 picture pixels on a 2x2 canvas: each game pixel drawn.
    let frames = vec![[200u8, 100, 50, 255].repeat(64); 2];
    let bytes = crate::assets::picture_file::encode_frames(8, 8, &frames).unwrap();
    std::fs::write(directory.0.join("PICBIG.png"), bytes).unwrap();
    let art_ini = IniFile::from_str("[PICBIG]\nPicture=PICBIG.png\nPictureSize=2,2\n");
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str("[BuildingTypes]\n0=PICBIG\n[PICBIG]\nStrength=100\n"),
        &art_ini,
    )
    .expect("rules");
    rules.install_art_data(ArtRegistry::from_ini(&art_ini));
    let assets = AssetManager::from_loose_root_for_test(&directory.0);
    let colors = HouseColorMap::from([("Americans".to_string(), HouseColorIndex(2))]);
    let entities = crate::sim::entity_store::EntityStore::new();
    let PreparedSpriteAtlas::Raster(_, upload) = prepare_sprite_atlas(
        8192,
        &entities,
        &assets,
        &Palette::from_rgb(|i| [i, i, i]),
        "tem",
        "TEMPERATE",
        Some(&rules),
        Some(rules.art()),
        &colors,
        &["PICBIG"],
        &Default::default(),
        &Default::default(),
        &Default::default(),
        None,
        None,
        None,
    ) else {
        panic!("the picture building's keys are prepared");
    };

    let pictures = &upload.pictures;
    assert!(!pictures.frames.is_empty());
    for (_, frame) in &pictures.frames {
        assert_eq!(frame.canvas, [2, 2]);
        assert_eq!(
            (frame.sprite.scale, frame.sprite.texel_size),
            (1, frame.sprite.size),
            "one texel a game pixel"
        );
    }
    assert_eq!(pictures.hd_sources.len(), 1, "one file streams");
    let (file, source) = &pictures.hd_sources[0];
    assert!(file.0.eq_ignore_ascii_case("PICBIG.png"));
    assert_eq!((source.canvas, source.scale), ([2, 2], 4));
}

#[cfg(tests_render_s_z)]
#[test]
fn growth_upload_keeps_shelves_intact() {
    let rows = [(4, 300), (4, 10), (305, 2), (309, 8)];
    let take = |rows: &[(u32, u32)]| shelf_band_len(rows.iter().copied(), 4096, 1024 * 1024);
    assert_eq!(take(&rows), 2);
    assert_eq!(take(&rows[2..]), 2);
    assert_eq!(take(&[(300, 1024)]), 1);
    assert_eq!(take(&[]), 0);
    assert_eq!(take(&[(40, 256), (297, 16)]), 1);
}
