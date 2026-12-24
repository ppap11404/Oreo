//! Tests for art.ini parsing and art-resolution layering.

use super::*;

#[test]
fn pcx_cameos_read_only_the_rules_image_art_section() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let ini = IniFile::from_str(
        "[TYPE]\nCameoPCX=wrong-type.pcx\n\
         [IMAGE]\nImage=BODY\nCameoPCX=Normal.PCX\nAltCameoPCX=Elite.PCX\n\
         [BODY]\nCameoPCX=wrong-body.pcx\n",
    );
    let registry = ArtRegistry::from_ini(&ini);
    assert_eq!(
        registry.resolve_declared_pcx_cameos("TYPE", "IMAGE"),
        [Some("normal.pcx"), Some("elite.pcx")]
    );
    assert_eq!(
        registry.resolve_declared_pcx_cameos("TYPE", "MISSING"),
        [None, None]
    );
}

#[test]
fn exact_foundation_sections_preserve_folded_visual_lookup_and_mutation() {
    let ini = IniFile::from_str(
        "[HUT]\nFoundation=2x2\nYDrawOffset=4\n[hut]\nFoundation=3x3\nYDrawOffset=9\n",
    );
    let mut registry = ArtRegistry::from_ini(&ini);
    assert_eq!(registry.read_foundation("HUT", 0), 3);
    assert_eq!(registry.read_foundation("hut", 0), 6);
    assert_eq!(registry.read_foundation("HuT", 1), 1);
    assert_eq!(
        registry.len(),
        1,
        "visual aliases retain the former folded count"
    );
    assert_eq!(registry.get("HuT").unwrap().y_draw_offset, 9);
    registry.get_mut("HUT").unwrap().y_draw_offset = 12;
    let entries: Vec<_> = registry.iter_entries().collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, "HUT");
    assert_eq!(entries[0].1.y_draw_offset, 12);
    assert_eq!(registry.get("hut").unwrap().y_draw_offset, 12);
    assert_eq!(registry.read_foundation("HUT", 0), 3);
}

static NEXT_ANIM_DIM_TEST_ROOT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct AnimDimTestRoot(std::path::PathBuf);

impl AnimDimTestRoot {
    fn new() -> Self {
        let serial = NEXT_ANIM_DIM_TEST_ROOT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "vera20k-anim-dim-bind-{}-{serial}",
            std::process::id()
        ));
        std::fs::create_dir(&path).expect("create anim-dim test root");
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for AnimDimTestRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn ra2_constructor_binds_comment_only_impact_images_on_start_and_restore() {
    use crate::rules::{native_processing::RulesLayerStack, ruleset::RuleSet};

    let root = AnimDimTestRoot::new();
    let mut shp = vec![0; 8 + 3 * 24];
    shp[..8].copy_from_slice(&[0, 0, 8, 0, 6, 0, 3, 0]);
    for (index, width) in [2, 5, 5].into_iter().enumerate() {
        let header = 8 + index * 24;
        shp[header + 4] = width;
        shp[header + 6] = 2;
    }
    std::fs::write(root.path().join("impact.shp"), shp).unwrap();
    let frame = |width: u32| ([0, 0, width, 2], 0b11, vec![255; width as usize * 2 * 4]);
    let picture =
        crate::assets::picture_file::test_webp([8, 6], &[frame(2), frame(6), frame(4), frame(6)]);
    std::fs::write(root.path().join("frames.webp"), picture).unwrap();
    let assets = crate::assets::asset_manager::AssetManager::from_loose_root_for_test(root.path());
    let art = IniFile::from_str("[IMPACT]\n; no ART keys\n[PICTURE]\nPicture=frames.webp\n");
    let types = IniFile::from_str("[Animations]\n0=IMPACT\n1=PICTURE\n2=MISSING\n");
    let names = ["IMPACT".into(), "PICTURE".into(), "MISSING".into()];
    for ra2 in [false, true] {
        crate::util::ra2_launch::set_override(ra2);
        for restored in [false, true] {
            let mut processed = RulesLayerStack::new(types.clone())
                .process_with_fixed_art(&art)
                .unwrap();
            if restored {
                processed
                    .restore_object_image_loads_for_test("TEMPERATE")
                    .unwrap();
            }
            let mut rules = RuleSet::from_processed_rules(&processed).unwrap();
            rules.install_art_data(ArtRegistry::from_ini(&art));
            assert_eq!(
                rules.bind_anim_class_assets(&names, &assets, "TEM", "TEMPERATE"),
                0
            );
            for (name, end, middle) in [("IMPACT", 3, 1), ("PICTURE", 4, 1), ("MISSING", 0, 0)] {
                let config = rules.art().anim_runtime_config(name).unwrap();
                assert!(!config.art_body_read);
                assert_eq!(
                    (
                        config.end,
                        config.loop_end,
                        config.middle_frame.unwrap_or(0)
                    ),
                    if ra2 { (end, end, middle) } else { (0, 0, 0) },
                    "{name} ra2={ra2} restored={restored}"
                );
            }
        }
    }
    crate::util::ra2_launch::clear_override();
}

#[test]
fn blank_ra2_anim_image_keeps_only_the_constructors_numeric_bounds() {
    use crate::rules::{native_processing::RulesLayerStack, ruleset::RuleSet};
    use crate::util::ra2_launch;

    let root = AnimDimTestRoot::new();
    let mut shp = vec![0; 8 + 6 * 24];
    shp[..8].copy_from_slice(&[0, 0, 8, 0, 6, 0, 6, 0]);
    for (index, width) in [2, 4, 7, 5, 6, 3].into_iter().enumerate() {
        let header = 8 + index * 24;
        shp[header + 4] = width;
        shp[header + 6] = 2;
    }
    std::fs::write(root.path().join("impact.shp"), shp).unwrap();
    let assets = crate::assets::asset_manager::AssetManager::from_loose_root_for_test(root.path());
    let types = IniFile::from_str("[Animations]\n0=IMPACT\n");
    for (key, value, end, loop_end) in [
        ("Rate", "1", 6, 6),
        ("End", "4", 4, 6),
        ("LoopEnd", "2", 6, 2),
        ("Shadow", "yes", 3, 3),
    ] {
        // The text reader drops an empty RHS. Exercise an actual empty cache
        // entry, as in the native empty_image_skips_own_flags oracle.
        let mut section = IniSection::new("IMPACT".into());
        section.set("Image", "");
        section.set(key, value);
        let art = IniFile::from_sections([section]);
        for (old_writer, restore) in [(false, false), (false, true), (true, true)] {
            ra2_launch::set_override(!old_writer);
            let mut processed = RulesLayerStack::new(types.clone())
                .process_with_fixed_art(&art)
                .unwrap();
            ra2_launch::set_override(true);
            if restore {
                processed
                    .restore_object_image_loads_for_test("TEMPERATE")
                    .unwrap();
            }
            let mut rules = RuleSet::from_processed_rules(&processed).unwrap();
            rules.install_art_data(ArtRegistry::from_ini(&art));
            rules.bind_anim_class_assets(&["IMPACT".into()], &assets, "TEM", "TEMPERATE");
            let cfg = rules.art().anim_runtime_config("IMPACT").unwrap();
            assert!(cfg.art_body_read && cfg.image.is_empty());
            assert_eq!(cfg.raw_shp_frame_count, Some(0));
            assert_eq!(
                (cfg.end, cfg.loop_end, cfg.middle_frame),
                (end, loop_end, Some(2))
            );
            let draws = rules.art().anim_image_loads("IMPACT").unwrap();
            assert!(draws.iter().all(|load| load.image.is_empty()));
        }
    }
    ra2_launch::clear_override();
}

/// A theater `Tile%02dAnim=` name that no AnimType holds and no ART section
/// reads is built by `AnimTypeClass::FindOrAllocate` (`0x00546538`) after the
/// ART read, with the constructor's values: the map loads, and its terrain anim
/// spawns and draws nothing (issue 4493). Its name folds as `_strcmpi` does,
/// ASCII letters only, so a Latin-1 `ä` keeps its case.
#[test]
fn a_theater_only_tile_anim_binds_as_an_unread_type_and_spawns() {
    use crate::rules::{native_processing::RulesLayerStack, ruleset::RuleSet};

    let root = AnimDimTestRoot::new();
    let assets = crate::assets::asset_manager::AssetManager::from_loose_root_for_test(root.path());
    let art_ini = IniFile::from_str("");
    let processed = RulesLayerStack::new(IniFile::from_str("[General]\n"))
        .process_with_fixed_art(&art_ini)
        .unwrap();
    let mut rules = RuleSet::from_processed_rules(&processed).unwrap();
    rules.install_art_data(ArtRegistry::from_ini(&art_ini));
    rules.bind_scheduler_anim_assets(
        &["CUSTOM_FALLS".into(), "CUSTOM_F\u{e4}LLS".into()],
        &assets,
        "TEM",
        "TEMPERATE",
    );
    let config = rules.art().anim_runtime_config("CUSTOM_FALLS").unwrap();
    assert!(!config.art_body_read);
    assert_eq!(config.raw_shp_frame_count, None, "no image");

    let mut sim = crate::sim::world::Simulation::new();
    let tile = |anim_name: &str| crate::map::resolved_terrain::TerrainTileAnimation {
        rx: 1,
        ry: 1,
        anim_name: anim_name.to_string(),
        world_x: 384,
        world_y: 384,
        world_z: 0,
        z_adjust: 0,
    };
    let ids = crate::sim::runtime::spawn_terrain_tile_animations(
        &mut sim,
        &rules,
        &[tile("custom_falls"), tile("custom_f\u{e4}lls")],
    );
    assert!(ids.iter().all(|&id| sim.anim(id).is_some()));
}

/// A `DamageFireOffset%d=` far past any building converts through the one
/// `IsometricPixelToWorld` port (`0x0043C152` calls `0x006D2070`), so it no
/// longer stops the map's animations binding (issue 4493).
#[test]
fn a_huge_damage_fire_offset_does_not_stop_animation_binding() {
    let root = AnimDimTestRoot::new();
    let assets = crate::assets::asset_manager::AssetManager::from_loose_root_for_test(root.path());
    let mut art = ArtRegistry::from_ini(&IniFile::from_str(
        "[GAPOWR]\nDamageFireOffset0=99999999,0\nDamageFireOffset1=-24,-1\n[FIRE01]\nRate=1\n",
    ));
    art.bind_scheduler_anim_assets(&["FIRE01".into()], &assets, "TEM", "TEMPERATE");
    let offsets = &art.exact_entry("GAPOWR").unwrap().damage_fire_offsets;
    assert_eq!(offsets.len(), 2);
    assert_eq!((offsets[1].world_dx, offsets[1].world_dy), (-110, 93));
    assert!(art.scheduler_anim_types().contains("FIRE01"));
}

/// A reached TechnoType reader binds the ART Palette under Rules Image,
/// not under the type's own ID. ART installation only projects other visuals.
#[test]
fn custom_palette_projects_through_the_rules_image() {
    let ini = IniFile::from_str(
        "[BuildingTypes]\n0=STATUE\n1=COPY\n2=PLAIN\n\
         [STATUE]\nStrength=10\n[COPY]\nStrength=10\nImage=STATUE\n\
         [PLAIN]\nStrength=10\nImage=OWN\n",
    );
    let art = IniFile::from_str("[STATUE]\nPalette=lib\n[PLAIN]\nPalette=other\n[OWN]\n");
    let mut rules = crate::rules::ruleset::RuleSet::from_ini_with_fixed_art_for_test(&ini, &art)
        .expect("rules");
    rules.install_art_data(ArtRegistry::from_ini(&art));
    let custom = |id: &str| rules.object(id).unwrap().custom_palette_name();
    assert_eq!(custom("STATUE"), Some("lib"));
    assert_eq!(custom("COPY"), Some("lib"), "Rules Image names the section");
    assert_eq!(custom("PLAIN"), None, "the type ID's section is not read");
}

/// Regression: the image loader must not erase an invisible animation's real
/// constructor-time Middle/particle producer. Native null-image reader values
/// come from imageless_anim; particle arithmetic remains with its existing owner.
#[test]
fn imageless_retail_animation_reaches_existing_gas_particle_owner() {
    let Some(fixture) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let expected = fixture
        .fixed_art
        .section_or_empty("VIRUSD")
        .read_int("NumParticles", 0);
    assert!(expected > 0, "selected stock particle animation");
    let root = AnimDimTestRoot::new();
    let assets = crate::assets::asset_manager::AssetManager::from_loose_root_for_test(root.path());
    let mut rules = fixture.rules;
    rules.bind_scheduler_anim_assets(&["VIRUSD".to_string()], &assets, "TEM", "TEMPERATE");
    let config = rules.art().anim_runtime_config("VIRUSD").unwrap();
    assert_eq!(config.raw_shp_frame_count, Some(0));
    let particle = rules
        .p_type_id_by_name(config.spawns_particle.as_deref().unwrap())
        .unwrap();
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 7);
    sim.native_unique_ids =
        Some(crate::sim::native_identity::NativeUniqueIdCursor::test_at_current_value(1000));
    sim.construct_post_load_particle_system_id(&rules);
    let count = |sim: &crate::sim::world::Simulation| {
        sim.particle_systems()
            .iter()
            .flat_map(|(_, system)| system.particles())
            .filter(|p| p.type_id() == particle)
            .count()
    };
    let before = count(&sim);
    let kind = sim.interner.intern("VIRUSD");
    let anim = sim
        .spawn_combat_explosion_anim(
            &rules,
            kind,
            10,
            10,
            crate::util::fixed_math::SIM_ZERO,
            crate::util::fixed_math::SIM_ZERO,
            0,
            0,
        )
        .expect("missing image does not reject a real particle animation");
    assert_eq!(count(&sim) - before, expected as usize);
    sim.object_ai_visit_one(
        anim,
        Some(&rules),
        &mut crate::sim::world::ObjectAiCtx::default(),
    );
    assert!(sim.anim(anim).is_some(), "constructor first-AI guard");
    sim.session.set_binary_frame_for_test(1 << 16); // expire any u16 rate timer
    sim.object_ai_visit_one(
        anim,
        Some(&rules),
        &mut crate::sim::world::ObjectAiCtx::default(),
    );
    // AI UnInit conceals and queues the physical receiver. The ordinary
    // end-of-frame deletion owner, rather than AI itself, releases storage.
    sim.process_pending_delete();
    assert!(
        sim.anim(anim).is_none(),
        "zero-End animation retires through existing AI and deferred drain"
    );
}

/// A `Picture=NAME.png` that an art pack ships as `NAME.webp` takes the
/// WebP's frames and size and names the WebP; with both there the PNG wins
/// (docs/en/picture-model-art.md, "Files").
#[test]
fn a_png_picture_falls_back_to_its_webp_twin() {
    let root = AnimDimTestRoot::new();
    let frame = |value: u8| ([0, 0, 4, 2], 0b10, vec![value; 4 * 2 * 4]);
    let webp = crate::assets::picture_file::test_webp([4, 2], &[frame(1), frame(2), frame(3)]);
    std::fs::write(root.path().join("boom.webp"), &webp).unwrap();
    std::fs::write(root.path().join("both.webp"), &webp).unwrap();
    let png = crate::assets::picture_file::test_picture(8, 6, Some(5));
    std::fs::write(root.path().join("both.png"), &png).unwrap();
    let assets = crate::assets::asset_manager::AssetManager::from_loose_root_for_test(root.path());
    let art = ArtRegistry::from_ini(&IniFile::from_str(
        "[BOOM]\nPicture=boom.png\n[BOTH]\nPicture=both.png\n",
    ));
    let facts = |section: &str| {
        // A section of only `Picture=` is no art body to the simulation
        // (`sim_art_section`); its declaration is still found.
        let (_, decl) = art.resolve_declared_picture(section, section).unwrap();
        let decl = decl.clone();
        let facts = art
            .picture_header(section, &decl, &assets, "TEMPERATE")
            .unwrap();
        (facts.file, facts.frames, facts.size)
    };
    assert_eq!(facts("BOOM"), ("boom.webp".to_owned(), 3, [4, 2]));
    assert_eq!(facts("BOTH"), ("both.png".to_owned(), 5, [8, 6]));
}

/// A refused `PictureSize=` and a missing picture each become one line for
/// the player (`art_problems`), however often the art is read or the picture
/// looked up (docs/en/picture-model-art.md, "Keys").
#[test]
fn bad_picture_art_reports_one_line_per_problem() {
    let root = AnimDimTestRoot::new();
    let assets = crate::assets::asset_manager::AssetManager::from_loose_root_for_test(root.path());
    let ini = IniFile::from_str("[PMNOTICE]\nPicture=pmnotice.png\nPictureSize=0,30\n");
    let art = ArtRegistry::from_ini(&ini);
    let _read_again = ArtRegistry::from_ini(&ini);
    let decl = art
        .resolve_declared_picture("PMNOTICE", "")
        .unwrap()
        .1
        .clone();
    assert_eq!(decl.size, None, "the refused size");
    for _ in 0..2 {
        assert!(
            art.picture_header("PMNOTICE", &decl, &assets, "TEMPERATE")
                .is_none()
        );
    }

    let lines: Vec<String> = crate::rules::art_problems::lines()
        .into_iter()
        .filter(|line| line.starts_with("[PMNOTICE]"))
        .collect();
    assert_eq!(
        lines,
        [
            "[PMNOTICE] PictureSize=: needs two sizes from 1 to 4096; \
             the picture's own size is used.",
            "[PMNOTICE] Picture=pmnotice.png: the file is not found; it draws nothing.",
        ]
    );
}

/// VERA's drawing keys (`VERA_ART_KEYS`) do not count in the art INI's
/// multiplayer digest, its room CRC or the art part's differing sections,
/// nor does a section they leave empty; any other change still counts.
#[test]
fn the_art_digest_leaves_out_veras_drawing_keys() {
    let retail = IniFile::from_str("[GI]\nSequence=GISequence\n[EMPTY]\n");
    let pack = IniFile::from_str(
        "[GI]\nPicture=GI.png\nSequence=GISequence\nPictureSize=40,50\n\
         [EMPTY]\n[APMUZZLE]\nPicture=APMUZZLE.png\n\
         [HTNK]\nModel=HTNK.glb\nModelSize=256\nModelVoxels=24,12\n\
         CameoPicture=a.png\nAltCameoPicture=b.png\n",
    );
    assert_eq!(
        art_multiplayer_digest(&pack),
        art_multiplayer_digest(&retail)
    );
    assert_eq!(art_native_crc(&pack), retail.native_crc());
    assert_ne!(pack.native_crc(), retail.native_crc());
    assert_ne!(pack.multiplayer_digest(), retail.multiplayer_digest());
    assert!(
        pack.differing_sections_without(&retail, VERA_ART_KEYS)
            .is_empty()
    );
    let changed = IniFile::from_str("[GI]\nPicture=GI.png\nSequence=Other\n[EMPTY]\n");
    assert_ne!(
        art_multiplayer_digest(&changed),
        art_multiplayer_digest(&retail)
    );
    assert_ne!(art_native_crc(&changed), retail.native_crc());
}
