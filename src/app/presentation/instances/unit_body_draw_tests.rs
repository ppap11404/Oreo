//! Voxel type -> production constructor -> body draw -> the layers the unit
//! atlas seeds for the drawn model.
//!
//! `UnitClass::DrawVoxelBody` (`0x0073B470`) takes its turret arm on the draw
//! type's `Turret=` (`0x0073B7A3`), and `UnitClass::DrawIt` makes a
//! `Harvester=` unit's `UnloadingClass=` the draw type while `Unit+0x6D1` is
//! set (`0x0073D29C..0x0073D2C4`). `AircraftClass::Draw_It` (`0x004144B0`)
//! draws the main voxel alone.
use super::*;
use crate::app::presentation::frame::ObjectRecord;
use crate::assets::asset_manager::AssetManager;
use crate::map::source::test_support::TestDirectory;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::rules::voxel_frame_catalog::{draws_turret_parts, seed_layers_for, unit_atlas_variants};
use crate::sim::world::Simulation;

/// One body draw of `id`: its model, and whether it asks the atlas for
/// separate hull and turret sprites. A model the atlas does not seed for the
/// object's type, or seeds without the sprite asked for, is an `Err`.
fn body_draw_against_seed(
    sim: &Simulation,
    assets: &AssetManager,
    rules: &RuleSet,
    id: u64,
) -> Result<Option<(String, bool)>, String> {
    let entity = sim.entities().get(id).expect("the object was just built");
    let base_type = sim.interner().resolve(entity.type_ref());
    let record = ObjectRecord::of_test_sim(sim, rules, id);
    let Some((model, body)) = unit_body_draw(
        &record,
        sim.interner(),
        Some(rules),
        EntityDrawBand::Ground,
        sim.session().binary_frame(),
        crate::render::draw_state::ObserverDrawContext::default(),
        None,
    ) else {
        return Ok(None);
    };
    if !unit_atlas_variants(base_type, Some(rules)).contains(&model.to_string()) {
        return Err(format!(
            "{base_type} draws {model}, which the atlas never seeds"
        ));
    }
    let seeded = seed_layers_for(assets, &model, Some(rules));
    let (asked, parts) = match body {
        BodyDraw::Turret { .. } => (VxlLayer::Body, true),
        BodyDraw::Composite => (
            if draws_turret_parts(&model, Some(rules), 0) {
                VxlLayer::Body
            } else {
                VxlLayer::Composite
            },
            false,
        ),
        BodyDraw::Pose(_) => return Err(format!("{base_type} takes a locomotor pose")),
    };
    if !seeded.iter().any(|&(layer, _)| layer == asked) {
        return Err(format!(
            "{base_type} draws {model} from its {asked:?} sprite, but the atlas seeds {seeded:?}"
        ));
    }
    Ok(Some((model.into_owned(), parts)))
}

/// The dock latch's presentation write (`refinery_dock::set_unload_latch`).
fn latch_unloading_image(sim: &mut Simulation, id: u64, image: &str) {
    let image = sim.intern(image);
    sim.entity_mut_for_test(id)
        .expect("the object was just built")
        .seldom
        .display_type_override
        .set_for_test(Some(image));
}

#[test]
fn the_turret_split_follows_the_drawn_model_not_the_objects_turret() {
    // The atlas seeds what the voxel catalog binds (`seed_layers_for`): a type
    // whose Rules section gamemd reads (an empty one never is, 0x00712194)
    // and whose ART says Voxel=yes, from its files. Each has a one-limb body,
    // the turreted ones a turret beside it.
    let art = IniFile::from_str(
        "[MINER]\nVoxel=yes\n[EMPTY]\nVoxel=yes\n[PLAIN]\nVoxel=yes\n\
         [GUNNED]\nVoxel=yes\n[JET]\nVoxel=yes\n",
    );
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(
            "\
[VehicleTypes]
0=MINER
1=EMPTY
2=PLAIN
3=GUNNED
[AircraftTypes]
0=JET
[MINER]
Harvester=yes
Turret=yes
UnloadingClass=EMPTY
[EMPTY]
Turret=no
[PLAIN]
Harvester=yes
UnloadingClass=GUNNED
[GUNNED]
Turret=yes
[JET]
Turret=yes
",
        ),
        &art,
    )
    .expect("the draw-type rules parse");
    rules.install_art_fixture(crate::rules::art_data::ArtRegistry::from_ini(&art));
    let directory = TestDirectory::new("unit-body-draw");
    for model in [
        "MINER",
        "MINERTUR",
        "EMPTY",
        "PLAIN",
        "GUNNED",
        "GUNNEDTUR",
        "JET",
    ] {
        let file = |ext: &str| directory.path().join(format!("{model}.{ext}"));
        std::fs::write(file("VXL"), crate::assets::vxl_file::minimal_test_vxl()).unwrap();
        std::fs::write(file("HVA"), crate::assets::hva_file::minimal_test_hva()).unwrap();
    }
    let assets = AssetManager::from_loose_root_for_test(directory.path());
    let mut sim = Simulation::new();
    let spawn = |sim: &mut Simulation, type_id: &str| {
        sim.spawn_object_limbo_at_height(type_id, "Americans", 10, 10, 0x40, 0, &rules)
            .unwrap_or_else(|| panic!("build {type_id}"))
    };
    let draw = |sim: &Simulation, id: u64| body_draw_against_seed(sim, &assets, &rules, id);

    // A turreted miner draws its turret until it unloads as a turretless type.
    let miner = spawn(&mut sim, "MINER");
    assert!(sim.entities().get(miner).unwrap().barrel_facing.is_some());
    assert_eq!(draw(&sim, miner), Ok(Some(("MINER".to_string(), true))));
    latch_unloading_image(&mut sim, miner, "EMPTY");
    assert_eq!(draw(&sim, miner), Ok(Some(("EMPTY".to_string(), false))));

    // An aircraft keeps a Secondary facing and draws one voxel, `Turret=` or not.
    let jet = spawn(&mut sim, "JET");
    assert!(sim.entities().get(jet).unwrap().barrel_facing.is_some());
    assert_eq!(draw(&sim, jet), Ok(Some(("JET".to_string(), false))));

    // RESIDUAL pinned: an object with no turret facing of its own draws a
    // turreted model's turret at its hull's facing.
    let plain = spawn(&mut sim, "PLAIN");
    assert!(sim.entities().get(plain).unwrap().barrel_facing.is_none());
    assert_eq!(draw(&sim, plain), Ok(Some(("PLAIN".to_string(), false))));
    latch_unloading_image(&mut sim, plain, "GUNNED");
    assert_eq!(draw(&sim, plain), Ok(Some(("GUNNED".to_string(), true))));
    let entity = sim.entities().get(plain).unwrap();
    let frame = sim.session().binary_frame();
    let ground = EntityDrawBand::Ground;
    let record = ObjectRecord::of_test_sim(&sim, &rules, plain);
    let (_, body) = unit_body_draw(
        &record,
        sim.interner(),
        Some(&rules),
        ground,
        frame,
        crate::render::draw_state::ObserverDrawContext::default(),
        None,
    )
    .expect("the miner is not in a deploy transition");
    let hull = entity.body_facing_current(frame);
    assert!(matches!(body, BodyDraw::Turret { turret, .. } if turret == hull));
}

/// The selected gun's HVA count belongs to its index, rather than the base
/// gun's count. Arithmetic/control vectors remain in the native frame test
/// above; this regression checks its catalogue binding at presentation.
#[test]
fn indexed_turret_animation_uses_its_selected_hva_count() {
    let entity = crate::sim::game_entity::GameEntity::test_default(1, "FV", "Americans", 10, 10);
    let mut record = ObjectRecord::of_test(&entity);
    record.turret_anim_frame.set_for_test(1);
    let frames = std::collections::BTreeMap::from([
        (("FV".into(), VxlLayer::Body, 0), 1),
        (("FV".into(), VxlLayer::Turret, 0), 1),
        (("FV".into(), VxlLayer::Turret, 1), 2),
    ]);
    assert_eq!(unit_animation_frames(&record, "FV", 0, &frames), (0, 0));
    assert_eq!(unit_animation_frames(&record, "FV", 1, &frames), (0, 1));
}

/// Phobos `IsControlledByCurrentPlayer_Wrapper` (`0x70EE5D`/`0x70EE70`,
/// `0x7062FB`): `DisguiseBlinkingVisibility` decides whether the viewer sees
/// through a disguise. The campaign arm of a human owner reads Owner and
/// Allies; an AI owner takes the `CanTargetHouse` arm.
#[cfg(feature = "phobos")]
#[test]
fn disguise_viewer_sees_through_per_disguise_blinking_visibility() {
    use crate::rules::ini_parser::IniFile;
    let rules_for = |flags: &str| {
        crate::rules::ruleset::RuleSet::from_ini(&IniFile::from_str(&format!(
            "[General]\n{flags}\
         [VehicleTypes]\n0=E1\n[E1]\nStrength=100\n"
        )))
        .expect("disguise visibility rules")
    };
    let visible = |rules: &crate::rules::ruleset::RuleSet, owner: &str| {
        let mut sim = crate::sim::arena_fixture::rival_arena(rules, 7);
        let americans = sim.intern("Americans");
        let id = sim.spawn_object("E1", owner, 5, 5, 0, rules).unwrap();
        let entity = sim.entities().get(id).unwrap();
        super::super::helpers::observer_draw_context(
            sim.client_world(),
            entity,
            Some("Americans"),
            Some(americans),
            Some(rules),
        )
        .disguise_owner_visible
    };

    let default = rules_for("");
    assert!(
        visible(&default, "Americans"),
        "Owner sees its own disguise"
    );
    assert!(!visible(&default, "Russians"), "an enemy does not");

    let enemies = rules_for("DisguiseBlinkingVisibility=enemies\n");
    assert!(
        !visible(&enemies, "Americans"),
        "a human owner's campaign arm ignores Enemies"
    );
    assert!(visible(&enemies, "Russians"), "an AI enemy is visible");

    let all = rules_for("DisguiseBlinkingVisibility=all\n");
    assert!(visible(&all, "Americans"));
    assert!(visible(&all, "Russians"));

    let none = rules_for("DisguiseBlinkingVisibility=none\n");
    assert!(!visible(&none, "Americans"));
    assert!(!visible(&none, "Russians"));
}

/// A `NoSpawnAlt=yes` type that reuses another type's art through `Image=`
/// must ask for that art's `%sWO` — the pair the loaders format from
/// ImageFile — and the atlas must seed the same name. Otherwise the empty rack
/// asks for a section-named model that no loader resolves and the unit draws
/// nothing until a spawn docks again.
#[test]
fn no_spawn_alt_wo_model_is_named_after_the_image() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "\
[VehicleTypes]
0=CLONE
1=DONOR
2=PLAIN
[CLONE]
Image=DONOR
NoSpawnAlt=yes
Turret=no
[DONOR]
NoSpawnAlt=yes
Turret=no
[PLAIN]
NoSpawnAlt=no
Turret=no
",
    ))
    .expect("rules for an Image= NoSpawnAlt clone");
    let clone = rules.object("CLONE").expect("clone type");
    assert_eq!(
        super::no_spawn_alt_type_id(Some(clone), Some(&rules), Some(0)).as_deref(),
        Some("DONORWO"),
        "the empty rack asks for the donor's WO art"
    );
    assert_eq!(
        super::no_spawn_alt_type_id(Some(clone), Some(&rules), Some(1)),
        None,
        "a docked spawn keeps the base body"
    );
    let variants = unit_atlas_variants("CLONE", Some(&rules));
    assert!(variants.contains(&"DONORWO".to_string()), "{variants:?}");
    assert!(!variants.contains(&"CLONEWO".to_string()), "{variants:?}");
    let plain = rules.object("PLAIN").expect("plain type");
    assert_eq!(
        super::no_spawn_alt_type_id(Some(plain), Some(&rules), Some(0)),
        None,
        "a section without the key never swaps"
    );
}
