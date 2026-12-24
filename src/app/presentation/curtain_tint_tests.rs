//! Native comparisons for the curtain's tint on buildings, SHP vehicles and
//! voxel aircraft, from `tools/superweapon_oracle.py`'s sections
//! `drawshp_curtain_arm`, `draw_curtain_arm`, `building_anim_light`,
//! `building_colour_word`, `anim_colour_word`, `blit_pickers` and `blitters`.

use super::*;
use crate::app::presentation::frame::{ObjectRecord, PresentationFrame};
use crate::map::bridge_facts::{BRIDGE_FLAG_DIRECTION_ZERO, BRIDGE_FLAG_STRUCTURAL};
use crate::map::entities::EntityCategory;
use crate::map::lighting::CellLightGrid;
use crate::map::resolved_terrain::{NativeCellQuery, ResolvedTerrainGrid, test_flat_cell};
use crate::render::palette_light::PaletteLight;
use crate::rules::ini_parser::IniFile;
use crate::rules::locomotor_type::LocomotorKind;
use crate::sim::components::DriveCoord;
use crate::sim::game_entity::GameEntity;
use crate::sim::movement::locomotor::LocomotorState;
use crate::sim::scenario_session::ScenarioLightProfileUnits;
use crate::sim::superweapon::invulnerability::{InvulnKind, InvulnerabilityState};
use crate::sim::timer::CdTimer;
const TINT: [f32; 3] = [0.6, 0.9, 1.2];

/// Phobos `BuildingClass_Draw_TintColor` (`0x0043D386`) calls
/// `TechnoExt::GetTintColor(pThis, true, true, false)`: the active Force Shield
/// or Iron Curtain word (chosen by `ForceShielded`), then the strike owner's
/// word, then the custom tint. The stock building word has no Iron Curtain
/// part and keeps the native multi-format Force Shield conversion.
#[test]
fn phobos_building_colour_word_rebuilds_the_curtain_and_airstrike_parts() {
    fn rules(extra: &str) -> RuleSet {
        let mut rules = RuleSet::from_ini(&IniFile::from_str(&format!(
            "[ColorAdd]\n0=0,0,0\n1=31,0,0\n2=0,0,31\n3=15,0,15\n\
             [AudioVisual]\nIronCurtainColor=1\nForceShieldColor=2\nLaserTargetColor=3\n{extra}"
        )))
        .unwrap();
        rules.set_phobos_for_test(true);
        rules
    }
    fn building(kind: InvulnKind, marked: bool) -> GameEntity {
        let mut entity = GameEntity::test_default_of_category(
            1,
            "GAPOWR",
            "Americans",
            10,
            10,
            EntityCategory::Structure,
        );
        entity.invulnerability = Some(InvulnerabilityState::new(
            CdTimer::from_raw(1000, 100),
            kind,
        ));
        if marked {
            entity.seldom.airstrike.set_test_link(Some(99));
        }
        entity
    }
    let mut sim = Simulation::new();
    sim.session_mut_for_test().set_binary_frame_for_test(1050);
    let rules = rules("");
    let word = |kind, marked| {
        shp_colour_word(
            &ObjectRecord::of_test_in(&building(kind, marked), None, &rules),
            &sim,
            &rules,
            || false,
        )
    };
    assert_eq!(
        word(InvulnKind::IronCurtain, false),
        rules.color_add.phobos_word(1, false)
    );
    assert_eq!(
        word(InvulnKind::ForceShield, false),
        rules.color_add.phobos_word(2, false)
    );
    assert_eq!(
        word(InvulnKind::IronCurtain, true),
        rules.color_add.phobos_word(1, false) | rules.color_add.phobos_word(3, false)
    );

    let mut stock = RuleSet::from_ini(&IniFile::from_str(
        "[ColorAdd]\n1=31,0,0\n2=0,0,31\n[AudioVisual]\nIronCurtainColor=1\nForceShieldColor=2\n",
    ))
    .unwrap();
    stock.set_phobos_for_test(false);
    assert_eq!(
        shp_colour_word(
            &ObjectRecord::of_test_in(&building(InvulnKind::IronCurtain, false), None, &stock),
            &sim,
            &stock,
            || false
        ),
        0,
        "stock keeps no Iron Curtain colour word"
    );
}

/// With `ColorAddUse8BitRGB=yes` Phobos runs `Drawing::RGB_To_Int`, so the
/// `[ColorAdd]` channels are 0..=255 and the RGB565 shifts downscale them.
#[test]
fn phobos_building_colour_word_reads_eight_bit_rgb_entries() {
    let mut rules = RuleSet::from_ini(&IniFile::from_str(
        "[ColorAdd]\n0=0,0,0\n1=248,4,8\n2=4,248,8\n\
         [AudioVisual]\nIronCurtainColor=1\nForceShieldColor=2\nColorAddUse8BitRGB=yes\n",
    ))
    .unwrap();
    rules.set_phobos_for_test(true);
    assert!(rules.general.color_add_use_8bit_rgb);
    let mut sim = Simulation::new();
    sim.session_mut_for_test().set_binary_frame_for_test(1050);
    for (kind, index, expected) in [
        (InvulnKind::IronCurtain, 1, 0xF821),
        (InvulnKind::ForceShield, 2, 0x07C1),
    ] {
        let mut entity = GameEntity::test_default_of_category(
            1,
            "GAPOWR",
            "Americans",
            10,
            10,
            EntityCategory::Structure,
        );
        entity.invulnerability = Some(InvulnerabilityState::new(
            CdTimer::from_raw(1000, 100),
            kind,
        ));
        assert_eq!(
            shp_colour_word(
                &ObjectRecord::of_test_in(&entity, None, &rules),
                &sim,
                &rules,
                || false,
            ),
            expected,
            "{kind:?}"
        );
        assert_eq!(rules.color_add.phobos_word(index, true), expected);
    }
}

/// Phobos `[AudioVisual] ColorAddUse8BitRGB=` is a Phobos reader's key: present
/// in a game's rules it turns the extension on, and an absent key keeps the
/// stock RGB565-magnitude path.
#[test]
fn phobos_building_colour_word_keeps_stock_for_an_absent_eight_bit_key() {
    let stock = RuleSet::from_ini(&IniFile::from_str(
        "[ColorAdd]\n1=31,0,0\n[AudioVisual]\nIronCurtainColor=1\n",
    ))
    .unwrap();
    assert!(!stock.general.color_add_use_8bit_rgb);
    let mut sim = Simulation::new();
    sim.session_mut_for_test().set_binary_frame_for_test(1050);
    let mut entity = GameEntity::test_default_of_category(
        1,
        "GAPOWR",
        "Americans",
        10,
        10,
        EntityCategory::Structure,
    );
    entity.invulnerability = Some(InvulnerabilityState::new(
        CdTimer::from_raw(1000, 100),
        InvulnKind::IronCurtain,
    ));
    assert_eq!(
        shp_colour_word(&ObjectRecord::of_test(&entity), &sim, &stock, || false),
        0
    );
}

/// Phobos `InfantryClass_Draw_TintColor` (`0x518FC8`) and
/// `TechnoClass_DrawObject_TintColor` (`0x706389`) rebuild the non-building
/// word: the active Force Shield or Iron Curtain word, the strike owner's
/// word, then the berserk word for Infantry and SHP Units (not Aircraft).
#[test]
fn phobos_non_building_shp_colour_words_rebuild_the_curtain_and_berserk_parts() {
    let make_rules = |phobos: bool| {
        let mut rules = RuleSet::from_ini(&IniFile::from_str(
            "[ColorAdd]\n0=0,0,0\n1=31,0,0\n2=0,0,31\n3=15,0,15\n4=0,15,0\n\
             [AudioVisual]\nIronCurtainColor=1\nForceShieldColor=2\nLaserTargetColor=3\n\
             BerserkColor=4\n",
        ))
        .unwrap();
        rules.set_phobos_for_test(phobos);
        rules
    };
    let rules = make_rules(true);
    let mut sim = Simulation::new();
    sim.session_mut_for_test().set_binary_frame_for_test(1050);
    let word = |category, kind, berserk, shield, marked| {
        let mut entity =
            GameEntity::test_default_of_category(1, kind, "Americans", 10, 10, category);
        entity.berserk.set_active_for_test(berserk);
        entity.invulnerability = Some(InvulnerabilityState::new(
            CdTimer::from_raw(1000, 100),
            shield,
        ));
        if marked {
            entity.seldom.airstrike.set_test_marker(Some(99));
        }
        shp_colour_word(
            &ObjectRecord::of_test_in(&entity, None, &rules),
            &sim,
            &rules,
            || false,
        )
    };
    let ic = rules.color_add.phobos_word(1, false);
    let fs = rules.color_add.phobos_word(2, false);
    let laser = rules.color_add.phobos_word(3, false);
    let berserk = rules.color_add.phobos_word(4, false);

    assert_eq!(
        word(
            EntityCategory::Infantry,
            "E1",
            false,
            InvulnKind::IronCurtain,
            false
        ),
        ic
    );
    assert_eq!(
        word(
            EntityCategory::Infantry,
            "E1",
            true,
            InvulnKind::IronCurtain,
            false
        ),
        ic | berserk
    );
    assert_eq!(
        word(
            EntityCategory::Infantry,
            "E1",
            true,
            InvulnKind::ForceShield,
            false
        ),
        fs | berserk
    );
    assert_eq!(
        word(
            EntityCategory::Unit,
            "MTNK",
            true,
            InvulnKind::IronCurtain,
            false
        ),
        ic | berserk
    );
    assert_eq!(
        word(
            EntityCategory::Aircraft,
            "BPLN",
            true,
            InvulnKind::IronCurtain,
            false
        ),
        ic,
        "SHP Aircraft takes no berserk part"
    );
    assert_eq!(
        word(
            EntityCategory::Unit,
            "MTNK",
            true,
            InvulnKind::IronCurtain,
            true
        ),
        ic | laser | berserk
    );

    let stock = make_rules(false);
    let stock_word = |category, kind, shield| {
        let mut entity =
            GameEntity::test_default_of_category(1, kind, "Americans", 10, 10, category);
        entity.berserk.set_active_for_test(true);
        entity.invulnerability = Some(InvulnerabilityState::new(
            CdTimer::from_raw(1000, 100),
            shield,
        ));
        shp_colour_word(
            &ObjectRecord::of_test_in(&entity, None, &stock),
            &sim,
            &stock,
            || false,
        )
    };
    assert_eq!(
        stock_word(EntityCategory::Infantry, "E1", InvulnKind::IronCurtain),
        stock.color_add.rgb565_word(4),
        "stock Infantry keeps only its native berserk word"
    );
    assert_eq!(
        stock_word(EntityCategory::Unit, "MTNK", InvulnKind::IronCurtain),
        0,
        "stock SHP vehicles pass no word"
    );
    assert_eq!(
        stock_word(EntityCategory::Aircraft, "BPLN", InvulnKind::IronCurtain),
        0,
        "stock SHP aircraft pass no word"
    );

    let mut eight = RuleSet::from_ini(&IniFile::from_str(
        "[ColorAdd]\n0=0,0,0\n1=248,4,8\n\
         [AudioVisual]\nIronCurtainColor=1\nColorAddUse8BitRGB=yes\n",
    ))
    .unwrap();
    eight.set_phobos_for_test(true);
    let mut entity = GameEntity::test_default_of_category(
        1,
        "E1",
        "Americans",
        10,
        10,
        EntityCategory::Infantry,
    );
    entity.invulnerability = Some(InvulnerabilityState::new(
        CdTimer::from_raw(1000, 100),
        InvulnKind::IronCurtain,
    ));
    assert_eq!(
        shp_colour_word(
            &ObjectRecord::of_test_in(&entity, None, &eight),
            &sim,
            &eight,
            || false,
        ),
        0xF821,
        "the eight-bit reader reaches the non-building word"
    );
}

/// Phobos `UnitClass_DrawAsVoxel_Tint` (`0x73BF95`) admits berserk, while
/// `TechnoClass_DrawVoxel_TintColor` (`0x706786`) gives an Aircraft the
/// curtain and airstrike words only. Stock Unit voxels keep the native
/// IronCurtainColor and berserk words.
#[test]
fn phobos_voxel_colour_words_rebuild_unit_and_aircraft_arms() {
    let make_rules = |phobos: bool| {
        let mut rules = RuleSet::from_ini(&IniFile::from_str(
            "[ColorAdd]\n0=0,0,0\n1=31,0,0\n2=0,0,31\n3=15,0,15\n4=0,15,0\n\
             [AudioVisual]\nIronCurtainColor=1\nForceShieldColor=2\nLaserTargetColor=3\n\
             BerserkColor=4\n",
        ))
        .unwrap();
        rules.set_phobos_for_test(phobos);
        rules
    };
    let rules = make_rules(true);
    let mut sim = Simulation::new();
    sim.session_mut_for_test().set_binary_frame_for_test(1050);
    let word = |category, kind, berserk, shield, marked| {
        let mut entity =
            GameEntity::test_default_of_category(1, kind, "Americans", 10, 10, category);
        entity.berserk.set_active_for_test(berserk);
        entity.invulnerability = Some(InvulnerabilityState::new(
            CdTimer::from_raw(1000, 100),
            shield,
        ));
        if marked {
            entity.seldom.airstrike.set_test_marker(Some(99));
        }
        let (_, light) = unit_voxel_effect_light(
            &ObjectRecord::of_test_in(&entity, None, &rules),
            [1.; 3],
            PaletteLight::color_scheme([1000; 3], 1000),
            Some(&rules),
            &sim,
            1050,
        );
        light.colour_word()
    };
    let ic = rules.color_add.phobos_word(1, false);
    let fs = rules.color_add.phobos_word(2, false);
    let laser = rules.color_add.phobos_word(3, false);
    let berserk = rules.color_add.phobos_word(4, false);

    assert_eq!(
        word(
            EntityCategory::Unit,
            "MTNK",
            true,
            InvulnKind::IronCurtain,
            false
        ),
        ic | berserk
    );
    assert_eq!(
        word(
            EntityCategory::Unit,
            "MTNK",
            true,
            InvulnKind::ForceShield,
            false
        ),
        fs | berserk
    );
    assert_eq!(
        word(
            EntityCategory::Aircraft,
            "BPLN",
            true,
            InvulnKind::IronCurtain,
            false
        ),
        ic,
        "voxel Aircraft takes no berserk part"
    );
    assert_eq!(
        word(
            EntityCategory::Aircraft,
            "BPLN",
            true,
            InvulnKind::ForceShield,
            false
        ),
        fs
    );
    assert_eq!(
        word(
            EntityCategory::Unit,
            "MTNK",
            true,
            InvulnKind::IronCurtain,
            true
        ),
        ic | laser | berserk
    );

    let stock = make_rules(false);
    let stock_word = |category, kind, shield| {
        let mut entity =
            GameEntity::test_default_of_category(1, kind, "Americans", 10, 10, category);
        entity.berserk.set_active_for_test(true);
        entity.invulnerability = Some(InvulnerabilityState::new(
            CdTimer::from_raw(1000, 100),
            shield,
        ));
        let (_, light) = unit_voxel_effect_light(
            &ObjectRecord::of_test_in(&entity, None, &stock),
            [1.; 3],
            PaletteLight::color_scheme([1000; 3], 1000),
            Some(&stock),
            &sim,
            1050,
        );
        light.colour_word()
    };
    assert_eq!(
        stock_word(EntityCategory::Unit, "MTNK", InvulnKind::IronCurtain),
        stock.color_add.rgb565_word(1) | stock.color_add.rgb565_word(4),
        "stock Unit voxels keep the native IronCurtainColor and berserk words"
    );
    assert_eq!(
        stock_word(EntityCategory::Aircraft, "BPLN", InvulnKind::IronCurtain),
        0,
        "stock voxel Aircraft pass no word"
    );
}

/// Phobos `GetTintColor` applies the strike owner's colour word to every
/// marked Techno. The non-building arm has no Techno+294 link, so the frame
/// reads its serialized `AirstrikeTargetingMe` marker instead.
#[test]
fn a_marked_non_building_target_gets_the_airstrike_colour_word() {
    use crate::rules::ini_parser::IniFile;

    let mut rules = RuleSet::from_ini(&IniFile::from_str(
        "[ColorAdd]\n4=0,0,31\n[AudioVisual]\nLaserTargetColor=4\n",
    ))
    .unwrap();
    rules.set_phobos_for_test(true);
    let mut sim = Simulation::new();
    let expected = rules.color_add.rgb565_word(4);
    for (id, category) in [
        (1, EntityCategory::Unit),
        (2, EntityCategory::Infantry),
        (3, EntityCategory::Aircraft),
    ] {
        let mut entity =
            GameEntity::test_default_of_category(id, "MTNK", "Americans", 10, 10, category);
        entity.seldom.airstrike.set_test_marker(Some(99));
        sim.entities_mut_for_test().insert(entity);
        let marked = ObjectRecord::of_test_sim(&sim, &rules, id);
        assert!(
            marked.place.airstrike_tint_active,
            "{category:?} carries the stored marker into the frame"
        );
        assert_eq!(
            shp_colour_word(&marked, &sim, &rules, || false),
            expected,
            "{category:?}"
        );
        let (_, light) = techno_effect_light(
            &marked,
            TINT,
            PaletteLight::color_scheme([1000; 3], 1000),
            &sim,
            None,
            TechnoDraw::Voxel,
        );
        assert_eq!(
            light.brightness(),
            1000,
            "{category:?} keeps the colour word but no building-only tint stage"
        );
        sim.entities_mut_for_test().remove(id);
    }
}

/// Phobos `AnimClass_Draw_TintColor` (`0x423420`) checks
/// `pUnit->DeployAnim == pThis`, not merely an Anim owned by a Unit, and lets
/// that branch take the Unit's curtain and Berserk words.
#[test]
fn phobos_only_the_units_deploy_anim_takes_its_tint_word() {
    use crate::rules::art_data::ArtRegistry;
    use crate::sim::anim_class::AnimWorldCoord;
    use crate::sim::components::AnimClassSpawnDescriptor;
    use crate::util::fixed_math::SIM_ZERO;

    let art = IniFile::from_str("[DEPLOY]\nEnd=2\n");
    let mut rules = RuleSet::from_ini_with_fixed_art_and_sounds_for_test(
        &IniFile::from_str(
            "[General]\n\
             [AudioVisual]\nIronCurtainColor=1\nBerserkColor=4\n\
             [ColorAdd]\n0=0,0,0\n1=31,0,0\n4=0,15,0\n\
             [Animations]\n0=DEPLOY\n",
        ),
        &art,
        &[],
    )
    .unwrap();
    let mut art_registry = ArtRegistry::from_ini(&art);
    art_registry.bind_anim_frame_count_for_test("DEPLOY", 2);
    rules.install_art_fixture(art_registry);
    rules.set_phobos_for_test(true);

    let mut sim = Simulation::new();
    sim.session_mut_for_test().set_binary_frame_for_test(1050);
    let mut unit =
        GameEntity::test_default_of_category(1, "MTNK", "Americans", 10, 10, EntityCategory::Unit);
    unit.invulnerability = Some(InvulnerabilityState::new(
        CdTimer::from_raw(1050, 1000),
        InvulnKind::IronCurtain,
    ));
    unit.berserk.set_active_for_test(true);
    sim.entities_mut_for_test().insert(unit);

    let type_id = sim.interner_mut_for_test().intern("DEPLOY");
    let descriptor = AnimClassSpawnDescriptor {
        owner: Some(1),
        ..AnimClassSpawnDescriptor::new(type_id, 10, 10, SIM_ZERO, SIM_ZERO, 0)
    };
    let anim = sim
        .spawn_anim_at_world(
            &rules,
            descriptor,
            AnimWorldCoord {
                x: 10 * 256,
                y: 10 * 256,
                z: 0,
            },
        )
        .unwrap();
    sim.entities_mut_for_test()
        .get_mut_for_test(1)
        .unwrap()
        .retain_deploy_anim_for_test(anim);
    let frame = PresentationFrame::of_test(&sim, &rules);
    let object = sim.anim(anim).unwrap();
    let unit_record = phobos_deploying_anim_unit(object, &frame, &sim, &rules)
        .expect("the retained DeployAnim is the Unit's");
    assert_eq!(
        shp_colour_word(unit_record, &sim, &rules, || false),
        rules.color_add.phobos_word(1, false) | rules.color_add.phobos_word(4, false)
    );

    // An owned Anim that is not the Unit's DeployAnim does not enter the
    // branch even though its Display owner is the same Unit.
    let other = sim
        .spawn_anim_at_world(
            &rules,
            AnimClassSpawnDescriptor {
                owner: Some(1),
                ..AnimClassSpawnDescriptor::new(type_id, 10, 10, SIM_ZERO, SIM_ZERO, 0)
            },
            AnimWorldCoord {
                x: 10 * 256,
                y: 10 * 256,
                z: 0,
            },
        )
        .unwrap();
    assert!(phobos_deploying_anim_unit(sim.anim(other).unwrap(), &frame, &sim, &rules).is_none());
    rules.set_phobos_for_test(false);
    assert!(
        phobos_deploying_anim_unit(sim.anim(anim).unwrap(), &frame, &sim, &rules).is_none(),
        "stock does not enter the Phobos Unit deployment branch"
    );
}

/// The native shroud clear runs after every Phobos tint hook, so a shrouded
/// SHP draw drops the whole colour word, including a module's custom tint.
/// Before that fix the Unit/Aircraft branch returned `class | custom` and the
/// Structure branch returned `custom` even while shrouded.
#[test]
fn shrouded_shp_draw_drops_custom_tint() {
    let rules = RuleSet::from_ini(&IniFile::from_str("[General]\nPhobos=yes\n")).unwrap();
    let unit =
        GameEntity::test_default_of_category(1, "MTNK", "Americans", 10, 10, EntityCategory::Unit);
    let mut record = ObjectRecord::of_test(&unit);
    record.set_module_tint_for_test(Some(([255, 0, 0], 1.0)));
    let sim = Simulation::new();
    assert_ne!(
        shp_colour_word(&record, &sim, &rules, || false),
        0,
        "the fixture's module tint must reach the unshrouded word"
    );
    assert_eq!(
        shp_colour_word(&record, &sim, &rules, || true),
        0,
        "native clears the whole word after the Phobos hook"
    );

    let building = GameEntity::test_default_of_category(
        2,
        "GAPOWR",
        "Americans",
        10,
        10,
        EntityCategory::Structure,
    );
    let mut building_record = ObjectRecord::of_test(&building);
    building_record.set_module_tint_for_test(Some(([255, 0, 0], 1.0)));
    assert_ne!(
        shp_colour_word(&building_record, &sim, &rules, || false),
        0,
        "the Structure branch must also expose its custom tint before shroud"
    );
    assert_eq!(
        shp_colour_word(&building_record, &sim, &rules, || true),
        0,
        "the Structure branch drops the custom tint while shrouded"
    );
}

/// Ordinary Jumpjet and aircraft draws take the Phobos level-light hooks, not
/// only a deploying animation: Unit/Infantry use GetJumpjetIntensity with the
/// Jumpjet multiplier and bridge bonus, Aircraft uses GetLevelIntensity with
/// AircraftLevelLightMultiplier (default 1.0, not the stock /208 divisor).
///
/// These are Phobos-only paths: gamemd has no entry point that executes the
/// extension multipliers, so the expected words below are source-derived
/// regressions, not native goldens.
#[test]
fn ordinary_phobos_level_lights_reach_the_body_palette() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[General]\nPhobos=yes\n\
         [AudioVisual]\nJumpjetLevelLightMultiplier=50%\n\
         AircraftLevelLightMultiplier=50%\n",
    ))
    .unwrap();
    assert_eq!(
        RuleSet::from_ini(&IniFile::from_str("[General]\nPhobos=yes\n"))
            .unwrap()
            .general
            .aircraft_level_light_multiplier,
        1.0
    );

    let mut sim = Simulation::new();
    let mut profile = ScenarioLightProfileUnits::normal_default();
    profile.level_units = 10;
    sim.session_mut_for_test()
        .lighting_mut()
        .set_normal_for_test(profile);
    let mut lighting = CellLightGrid::new();
    lighting.insert_profiled_light((10, 10), [1.0, 1.0, 1.0], 0.8);

    let mut unit =
        GameEntity::test_default_of_category(1, "MTNK", "Americans", 10, 10, EntityCategory::Unit);
    unit.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Jumpjet));
    unit.position.put_location(DriveCoord {
        x: 10 * 256,
        y: 10 * 256,
        z: 800,
    });
    sim.entities_mut_for_test().insert(unit);
    let record = ObjectRecord::of_test_sim(&sim, &rules, 1);
    assert_eq!(
        body_palette_light(
            &lighting,
            (10, 10),
            body_extra_light(&record, &rules, &sim, None)
        )
        .brightness(),
        838,
        "Unit's ordinary Jumpjet draw uses 10 * 800/104 * .5 + cell 800"
    );

    let mut infantry = GameEntity::test_default_of_category(
        2,
        "E1",
        "Americans",
        10,
        10,
        EntityCategory::Infantry,
    );
    infantry.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Jumpjet));
    infantry.position.put_location(DriveCoord {
        x: 10 * 256,
        y: 10 * 256,
        z: 800,
    });
    let infantry_record = ObjectRecord::of_test_in(&infantry, None, &rules);
    assert!(phobos_jumpjet_level_light(&infantry_record, &rules));
    assert_eq!(
        body_palette_light(
            &lighting,
            (10, 10),
            body_extra_light(&infantry_record, &rules, &sim, None)
        )
        .brightness(),
        838,
        "Infantry's ordinary Jumpjet draw uses GetLevelIntensity plus ExtraInfantryLight"
    );

    let mut aircraft = GameEntity::test_default_of_category(
        3,
        "ORCA",
        "Americans",
        10,
        10,
        EntityCategory::Aircraft,
    );
    aircraft.position.put_location(DriveCoord {
        x: 10 * 256,
        y: 10 * 256,
        z: 1600,
    });
    let aircraft_record = ObjectRecord::of_test_in(&aircraft, None, &rules);
    assert_eq!(
        body_palette_light(
            &lighting,
            (10, 10),
            body_extra_light(&aircraft_record, &rules, &sim, None)
        )
        .brightness(),
        876,
        "Aircraft uses 10 * 1600/104 * .5 + cell 800, not the stock /208 term"
    );
}

/// Phobos `GetDeployingAnimIntensity` (`Hooks.Tint.cpp` 47-65) applies
/// `GetJumpjetIntensity` only to a Jumpjet Locomotor: the level term uses the
/// active scenario profile and `JumpjetLevelLightMultiplier`, the cell term
/// uses `Intensity_Normal`, and `IsOnBridge` adds four levels to the cell and
/// subtracts four from the height. A non-Jumpjet deployment uses only the
/// Unit's cell.
#[test]
fn jumpjet_deploy_anim_intensity_uses_level_cell_and_bridge() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[General]\nPhobos=yes\n\
         [AudioVisual]\nJumpjetLevelLightMultiplier=50%\n",
    ))
    .unwrap();
    // Phobos' Valueable<double> accepts the percentage form.
    assert_eq!(rules.general.jumpjet_level_light_multiplier, 0.5);

    let mut sim = Simulation::new();
    sim.session_mut_for_test().set_binary_frame_for_test(1050);
    let mut profile = ScenarioLightProfileUnits::normal_default();
    profile.level_units = 10;
    sim.session_mut_for_test()
        .lighting_mut()
        .set_normal_for_test(profile);
    let mut unit =
        GameEntity::test_default_of_category(1, "MTNK", "Americans", 10, 10, EntityCategory::Unit);
    unit.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Jumpjet));
    unit.position.put_location(DriveCoord {
        x: 10 * 256,
        y: 10 * 256,
        z: 800,
    });
    sim.entities_mut_for_test().insert(unit);
    let record = ObjectRecord::of_test_sim(&sim, &rules, 1);
    assert_eq!(record.place.flight_height, 800);
    assert!(!record.flashing.flashed());
    assert!(!record.place.airstrike_tint_active);
    assert_eq!(
        sim.session()
            .lighting()
            .profile(sim.lighting_cell_profile())
            .level_units,
        10
    );
    let mut lighting = CellLightGrid::new();
    lighting.insert_profiled_light((10, 10), [1.0, 1.0, 1.0], 0.8);
    let base = PaletteLight::color_scheme([1000; 3], 1000);
    let (_, light) =
        unit_deploy_anim_effect_light(&record, TINT, base, &sim, &lighting, None, &rules);
    // 10 * (800 / 104) * .5 + cell 800, truncated to 38 + 800.
    assert_eq!(light.brightness(), 838);

    // A Jumpjet's level term keeps `GetMapCoords`' physical cell even when
    // its navigation cell differs.
    let mut jumpjet_navigation_record = ObjectRecord::of_test_sim(&sim, &rules, 1);
    jumpjet_navigation_record.scene.radar.navigation_cell_words = Some((11, 10));
    let mut jumpjet_navigation_lighting = CellLightGrid::new();
    jumpjet_navigation_lighting.insert_profiled_light((10, 10), [1.0, 1.0, 1.0], 0.8);
    jumpjet_navigation_lighting.insert_profiled_light((11, 10), [1.0, 1.0, 1.0], 0.9);
    let (_, jumpjet_navigation_light) = unit_deploy_anim_effect_light(
        &jumpjet_navigation_record,
        TINT,
        base,
        &sim,
        &jumpjet_navigation_lighting,
        None,
        &rules,
    );
    assert_eq!(
        jumpjet_navigation_light.brightness(),
        838,
        "Jumpjet deployment uses GetMapCoords()'s physical cell"
    );

    // On a bridge, GetLevelIntensity removes four levels from the height and
    // adds four levels to the cell.
    let mut bridge_sim = Simulation::new();
    let mut bridge_profile = ScenarioLightProfileUnits::normal_default();
    bridge_profile.level_units = 8;
    bridge_sim
        .session_mut_for_test()
        .lighting_mut()
        .set_normal_for_test(bridge_profile);
    let mut cells: Vec<_> = (0..16)
        .flat_map(|y| (0..16).map(move |x| test_flat_cell(x, y)))
        .collect();
    let bridge_cell = 10usize * 16 + 10;
    cells[bridge_cell].bridge_facts.raw_flags = BRIDGE_FLAG_STRUCTURAL;
    cells[bridge_cell - 1].bridge_facts.raw_flags = BRIDGE_FLAG_STRUCTURAL;
    let terrain = ResolvedTerrainGrid::from_cells(16, 16, cells);
    let mut bridge_unit =
        GameEntity::test_default_of_category(1, "MTNK", "Americans", 10, 10, EntityCategory::Unit);
    bridge_unit.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Jumpjet));
    bridge_unit.position.put_location(DriveCoord {
        x: 10 * 256,
        y: 10 * 256,
        z: 1600,
    });
    let bridge_record = ObjectRecord::of_test_in(&bridge_unit, Some(&terrain), &rules);
    let bridge_cells = NativeCellQuery::canonical(&terrain);
    let (_, bridge_light) = unit_deploy_anim_effect_light(
        &bridge_record,
        TINT,
        base,
        &bridge_sim,
        &lighting,
        Some(&bridge_cells),
        &rules,
    );
    // 8 * (1600 / 104 - 4) * .5 + (800 + 4 * 8), truncated to 45 + 832.
    assert_eq!(bridge_light.brightness(), 877);
    assert_eq!(
        body_palette_light(
            &lighting,
            (10, 10),
            body_extra_light(&bridge_record, &rules, &bridge_sim, Some(&bridge_cells))
        )
        .brightness(),
        877,
        "the ordinary Unit draw takes the same bridge bonus"
    );

    // A Drive deployment takes no level term: its cell's top scalar is the
    // whole base.
    let mut drive =
        GameEntity::test_default_of_category(1, "MTNK", "Americans", 10, 10, EntityCategory::Unit);
    drive.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Drive));
    let mut drive_sim = Simulation::new();
    drive_sim.entities_mut_for_test().insert(drive);
    let drive_record = ObjectRecord::of_test_sim(&drive_sim, &rules, 1);
    let mut drive_lighting = CellLightGrid::new();
    drive_lighting.insert_profiled_light((10, 10), [1.0, 1.0, 1.0], 0.7);
    let (_, drive_light) = unit_deploy_anim_effect_light(
        &drive_record,
        TINT,
        base,
        &drive_sim,
        &drive_lighting,
        None,
        &rules,
    );
    assert_eq!(drive_light.brightness(), 700);

    // The non-Jumpjet arm uses `GetCell()`'s navigation cell, not the
    // physical `GetCoords` cell. Keep the unit at (10,10) and move only its
    // captured navigation cell to (11,10).
    let mut navigation_record = ObjectRecord::of_test_sim(&drive_sim, &rules, 1);
    navigation_record.scene.radar.navigation_cell_words = Some((11, 10));
    let mut navigation_lighting = CellLightGrid::new();
    navigation_lighting.insert_profiled_light((10, 10), [1.0, 1.0, 1.0], 0.7);
    navigation_lighting.insert_profiled_light((11, 10), [1.0, 1.0, 1.0], 0.9);
    let (_, navigation_light) = unit_deploy_anim_effect_light(
        &navigation_record,
        TINT,
        base,
        &drive_sim,
        &navigation_lighting,
        None,
        &rules,
    );
    assert_eq!(
        navigation_light.brightness(),
        900,
        "non-Jumpjet deployment uses GetCell()'s navigation cell"
    );
}

/// `IsOnBridge` is the hook's cell-flag test: either own `BridgeHead` or
/// `BridgeDir`, or a north `BridgeHead` admits the bridge, but an own
/// `BridgeHead` also requires the west neighbour's `BridgeHead`.
#[test]
fn jumpjet_bridge_test_matches_the_native_cell_flags() {
    let rules = RuleSet::from_ini(&IniFile::from_str("[General]\nPhobos=yes\n")).unwrap();
    let unit =
        GameEntity::test_default_of_category(1, "MTNK", "Americans", 4, 4, EntityCategory::Unit);
    let record = ObjectRecord::of_test_in(&unit, None, &rules);
    let bridge = |own: u32, north: u32, west: u32| {
        let mut cells: Vec<_> = (0..8)
            .flat_map(|y| (0..8).map(move |x| test_flat_cell(x, y)))
            .collect();
        let own_cell = 4usize * 8 + 4;
        cells[own_cell].bridge_facts.raw_flags = own;
        cells[own_cell - 8].bridge_facts.raw_flags = north;
        cells[own_cell - 1].bridge_facts.raw_flags = west;
        let terrain = ResolvedTerrainGrid::from_cells(8, 8, cells);
        let query = NativeCellQuery::canonical(&terrain);
        phobos_is_on_bridge(&record, None, &query)
    };

    assert!(!bridge(0, 0, 0));
    assert!(bridge(BRIDGE_FLAG_DIRECTION_ZERO, 0, 0));
    assert!(bridge(0, BRIDGE_FLAG_STRUCTURAL, 0));
    assert!(!bridge(BRIDGE_FLAG_STRUCTURAL, 0, 0));
    assert!(bridge(BRIDGE_FLAG_STRUCTURAL, 0, BRIDGE_FLAG_STRUCTURAL));
}

/// The disguise SHP path skips the curtain and airstrike intensity stages;
/// the native flash stage is not one of them.
#[test]
fn disguise_shp_light_skips_only_the_tint_stages() {
    let mut unit =
        GameEntity::test_default_of_category(1, "MTNK", "Americans", 10, 10, EntityCategory::Unit);
    unit.invulnerability = Some(InvulnerabilityState::with_tint(
        CdTimer::from_raw(1050, 1000),
        InvulnKind::IronCurtain,
        2,
        CdTimer::default(),
    ));
    let mut sim = Simulation::new();
    sim.session_mut_for_test().set_binary_frame_for_test(1050);
    let input = PaletteLight::color_scheme([1000; 3], 1000);
    let record = ObjectRecord::of_test(&unit);
    let (_, normal) = techno_effect_light(&record, TINT, input, &sim, None, TechnoDraw::Shape);
    let (_, disguise) = techno_effect_light_without_tint(&record, TINT, input, &sim);
    assert_ne!(normal.brightness(), 1000);
    assert_eq!(disguise.brightness(), 1000);
}
