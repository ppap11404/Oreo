use super::*;
use crate::rules::ini_parser::IniFile;
/// A Magnetron's `IsLocomotor=` Jumpjet lifts any vehicle, whose shadow
/// Unit73C1D2's suffix then draws at the slope of the cell below (base
/// Shadow_Matrix 0x0055A7D0): unmasked high above it, and in the grounded
/// entry (73C468) on the ground. A Hover victim and a Drive victim over a
/// ramp both need a resident native stencil for each.
#[test]
#[ignore = "slow; CI runs it"]
fn retail_lifted_vehicles_keep_native_shadow_stencils_on_their_cell_slope() {
    use crate::render::foot_depth::DepthCell;
    use crate::render::unit_shadow::{UnitShadowContext, pose};
    use crate::rules::retail_ini_fixture::{retail_assets, retail_battle_rules};
    let Some(battle) = retail_battle_rules() else {
        return;
    };
    let (_, assets) = retail_assets().expect("retail assets for the loaded rules");
    let [x, y] = [10 * 256 + 128; 2];
    for (type_id, ramp) in [("ROBO", 0), ("HTNK", 1)] {
        let demand = UnitAtlasDemand {
            ground: BTreeSet::from([type_id.to_string()]),
            ..Default::default()
        };
        let (keys, _) = needed_unit_keys(&demand, &assets, Some(&battle.rules));
        let model = UnitModel::load(&assets, type_id, Some(&battle.rules)).unwrap();
        let floor = crate::util::lepton::ground_height_leptons(0, ramp, x, y).unwrap();
        for height in [0, 500] {
            let key = pose(
                UnitShadowContext {
                    xyz: [x, y, floor + height],
                    on_bridge: false,
                    marked: true,
                    primary_facing: 0x4000,
                },
                |coord| DepthCell {
                    coord,
                    ramp,
                    ..Default::default()
                },
            )
            .unwrap()
            .key(type_id);
            assert!(keys.contains(&key), "{key:?} resident");
            let (_, bounds) = model.render(&key, None, None, &mut None, false).unwrap();
            assert!(bounds.is_some(), "{key:?} native stencil");
        }
    }
}

/// The eight retail building guns exercise B8+C0, B8-only, and C0-only
/// loader arms. The Grand Cannon's long gun is GTGCANBARL, while SAM itself
/// occupies C0 and must not be synthesized as a vehicle hull or B8 turret.
#[test]
#[ignore = "slow; CI runs it"]
fn retail_building_voxel_turrets_load_their_native_barrels() {
    use crate::rules::retail_ini_fixture::{retail_assets, retail_battle_rules};
    let Some(battle) = retail_battle_rules() else {
        return;
    };
    let (_, assets) = retail_assets().expect("the battle rules came from RA2_DIR");
    for (building, turret, barrel) in [
        ("GTGCAN", Some("GTGCANTUR"), Some("GTGCANBARL")),
        ("NAFLAK", Some("FLAKTUR"), None),
        ("YAREFN", Some("SMINTUR"), None),
        ("NASAM", None, Some("SAM")),
        ("NALASR", None, Some("LASER")),
        ("YAGGUN", None, Some("YAGGUN")),
        ("CAOUTP", None, Some("OUTP")),
        ("CAEAST02", None, Some("CAHEAD")),
    ] {
        let object = battle.rules.object(building).expect(building);
        assert!(object.turret_anim_is_voxel, "{building}");
        for image in turret.into_iter().chain(barrel) {
            for extension in ["VXL", "HVA"] {
                let file = format!("{image}.{extension}");
                assert!(assets.get_ref(&file).is_some(), "{file}");
            }
        }
        let model = UnitModel::load(&assets, building, Some(&battle.rules))
            .unwrap_or_else(|| panic!("{building} should load its TurretAnim model"));
        assert!(model.body.is_none(), "{building} has an SHP hull");
        assert_eq!(
            model.gun_parts(0).0.is_some(),
            turret.is_some(),
            "{building}"
        );
        assert_eq!(
            model.gun_parts(0).1.is_some(),
            barrel.is_some(),
            "{building}"
        );
        let layers = seed_layers_for(&assets, building, Some(&battle.rules));
        assert_eq!(layers.contains(&(VxlLayer::Turret, 0)), turret.is_some());
        assert_eq!(layers.contains(&(VxlLayer::Barrel, 0)), barrel.is_some());
        assert_eq!(
            layers.len(),
            usize::from(turret.is_some()) + usize::from(barrel.is_some())
        );
    }
}

#[test]
#[ignore = "slow; CI runs it"]
fn retail_building_gun_atlas_covers_frames_and_elevation_without_voxel_hulls() {
    use crate::rules::retail_ini_fixture::{retail_assets, retail_battle_rules};
    let Some(battle) = retail_battle_rules() else {
        return;
    };
    let (_, assets) = retail_assets().expect("the battle rules came from RA2_DIR");
    let buildings: BTreeSet<String> = battle
        .rules
        .building_ids
        .iter()
        .filter(|id| building_voxel_names(id, Some(&battle.rules)).is_some())
        .cloned()
        .collect();
    assert_eq!(buildings.len(), 8);
    let demand = UnitAtlasDemand {
        turrets: buildings,
        ..Default::default()
    };
    let (keys, frames) = needed_unit_keys(&demand, &assets, Some(&battle.rules));
    assert!(keys.iter().all(|key| key.slope_type == 0
        && key.turret_index == 0
        && matches!(key.layer, VxlLayer::Turret | VxlLayer::Barrel)));
    let cannon_barrels: Vec<_> = keys
        .iter()
        .filter(|key| key.type_id == "GTGCAN" && key.layer == VxlLayer::Barrel)
        .collect();
    assert_eq!(cannon_barrels.len(), 64);
    assert!(cannon_barrels.iter().all(|key| key.frame == 0));
    assert_eq!(
        cannon_barrels
            .iter()
            .map(|key| key.barrel_pitch)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([-1, 0])
    );
    let gattling_frames = frames[&("YAGGUN".into(), VxlLayer::Barrel, 0)];
    assert!(
        gattling_frames > 1,
        "retail Gattling Cannon has animated C0"
    );
    assert_eq!(
        keys.iter()
            .filter(|key| key.type_id == "YAGGUN")
            .map(|key| key.frame)
            .collect::<BTreeSet<_>>(),
        (0..gattling_frames).collect()
    );

    let model = UnitModel::load(&assets, "GTGCAN", Some(&battle.rules)).unwrap();
    let vpl = VplFile::from_bytes(assets.get_ref("VOXELS.VPL").unwrap()).unwrap();
    let mut pose = None;
    let key = UnitSpriteKey {
        type_id: "GTGCAN".into(),
        turret_index: 0,
        facing: 64,
        layer: VxlLayer::Barrel,
        frame: 0,
        slope_type: 0,
        barrel_pitch: 0,
    };
    let (level, _) = model
        .render(&key, Some(&vpl), None, &mut pose, false)
        .unwrap();
    let (raised, _) = model
        .render(
            &UnitSpriteKey {
                barrel_pitch: -1,
                ..key
            },
            Some(&vpl),
            None,
            &mut pose,
            false,
        )
        .unwrap();
    assert_ne!(
        (level.width, level.height, level.palette_indices),
        (raised.width, raised.height, raised.palette_indices),
        "the barrel really pitches"
    );
}

/// The IFV's four retail gun assemblies must all be resident before its
/// passenger changes. Its hull and shadow are shared across those assemblies.
#[test]
#[ignore = "slow; CI runs it"]
fn retail_ifv_atlas_covers_all_turrets_without_replicating_its_hull() {
    use crate::rules::retail_ini_fixture::{retail_assets, retail_battle_rules};
    let Some(battle) = retail_battle_rules() else {
        return;
    };
    let (_, assets) = retail_assets().expect("the battle rules came from RA2_DIR");
    let object = battle.rules.object("FV").expect("retail IFV");
    assert_eq!(object.turret_count, 4);
    assert!(!object.is_gattling);
    let demand = UnitAtlasDemand {
        ground: BTreeSet::from(["FV".to_string()]),
        ..UnitAtlasDemand::default()
    };
    let (keys, _) = needed_unit_keys(&demand, &assets, Some(&battle.rules));
    let count = |layer| keys.iter().filter(|key| key.layer == layer).count();
    assert_eq!(count(VxlLayer::Body), 32 * 17);
    // Flight and grounded stencils for the Magnetron's lift.
    assert_eq!(count(VxlLayer::Shadow), 2 * 32 * 17);
    assert_eq!(count(VxlLayer::Turret), 4 * 32 * 17);
    assert_eq!(
        keys.iter()
            .filter(|key| key.layer == VxlLayer::Turret)
            .map(|key| key.turret_index)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([0, 1, 2, 3])
    );
    assert!(
        keys.iter()
            .filter(|key| matches!(key.layer, VxlLayer::Body | VxlLayer::Shadow))
            .all(|key| key.turret_index == 0)
    );
}

#[test]
fn ares_indexed_model_draws_turret_and_barrel_126() {
    use crate::assets::{hva_file::minimal_test_hva, vxl_file::minimal_test_vxl};
    use crate::map::source::test_support::TestDirectory;
    use crate::rules::voxel_frame_catalog::detect_hva_frame_count;

    let directory = TestDirectory::new("ares-127-gun-slots");
    let base = minimal_test_vxl();
    let hva = minimal_test_hva();
    let write_pair = |name: &str, vxl: &[u8]| {
        std::fs::write(directory.path().join(format!("{name}.VXL")), vxl).unwrap();
        std::fs::write(directory.path().join(format!("{name}.HVA")), &hva).unwrap();
    };
    write_pair("FV", &base);
    for index in 0..127 {
        let mut voxels = base.clone();
        // The test VXL's three span colour bytes, after its offsets.
        for offset in [864, 866, 871] {
            voxels[offset] = if index == 126 { 126 } else { 18 };
        }
        write_pair(&voxel_gun_basename("FV", VxlLayer::Turret, index), &voxels);
    }
    let mut barrel = base.clone();
    for offset in [864, 866, 871] {
        barrel[offset] = 200;
    }
    write_pair(&voxel_gun_basename("FV", VxlLayer::Barrel, 126), &barrel);

    let assets = AssetManager::from_loose_root_for_test(directory.path());
    let art = IniFile::from_str("[FV]\nVoxel=yes\n");
    for (ares, count, loaded) in [(false, 127, 18), (true, 127, 127), (true, 128, 127)] {
        let _read_mode = crate::rules::ares_switch::read_ares_way(ares);
        let ini = IniFile::from_str(&format!(
            "[VehicleTypes]\n0=FV\n[FV]\nGunner=yes\nTurret=yes\nTurretCount={count}\n"
        ));
        let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
        rules.install_art_fixture(crate::rules::art_data::ArtRegistry::from_ini(&art));
        rules.bind_effect_assets(&assets, "TEM", "TEMPERATE");
        let model = UnitModel::load(&assets, "FV", Some(&rules)).unwrap();
        assert_eq!(model.guns.len(), loaded);
        assert!(model.gun_parts(127).0.is_none());
        let layers =
            crate::rules::voxel_frame_catalog::seed_layers_for(&assets, "FV", Some(&rules));
        for (layer, color) in [(VxlLayer::Turret, 126), (VxlLayer::Barrel, 200)] {
            let key = UnitSpriteKey {
                type_id: "FV".into(),
                turret_index: 126,
                facing: 64,
                layer,
                frame: 1,
                slope_type: 0,
                barrel_pitch: 0,
            };
            assert_eq!(layers.contains(&(layer, 126)), ares);
            let sprite = model.render(&key, None, None, &mut None, false);
            if ares {
                let (sprite, _) = sprite.expect("selected gun part is rendered");
                assert!(sprite.palette_indices.contains(&color), "{layer:?}");
                assert_eq!(
                    detect_hva_frame_count(&assets, "FV", layer, 126, Some(&rules)),
                    2
                );
            } else {
                assert!(sprite.is_none(), "{layer:?}");
            }
        }
    }
}

#[test]
fn indexed_model_loader_requires_turret_pairs_but_allows_absent_barrels() {
    use crate::map::source::test_support::TestDirectory;
    use crate::rules::retail_ini_fixture::retail_assets;
    let Some((_, assets)) = retail_assets() else {
        return;
    };
    for (name, turret, gattling, missing, bad_barrel, expected_guns) in [
        ("valid", true, false, None, false, Some(2)),
        // ObjectType5F827E/5F8287 branches before the indexed loop: a
        // Turret=no Unit never loads FVTUR1, regardless of TurretCount.
        ("no-turret-flag", false, false, None, true, Some(0)),
        (
            "missing-turret",
            true,
            false,
            Some("FVTUR1.VXL"),
            false,
            None,
        ),
        ("missing-hva", true, false, Some("FVTUR1.HVA"), false, None),
        ("bad-barrel", true, false, None, true, None),
        ("gattling", true, true, Some("FVTUR1.VXL"), false, Some(1)),
    ] {
        let directory = TestDirectory::new(&format!("indexed-voxel-{name}"));
        for file in [
            "FV.VXL",
            "FV.HVA",
            "FVTUR.VXL",
            "FVTUR.HVA",
            "FVTUR1.VXL",
            "FVTUR1.HVA",
        ] {
            if Some(file) != missing {
                std::fs::write(directory.path().join(file), assets.get_ref(file).unwrap()).unwrap();
            }
        }
        if bad_barrel {
            // A valid voxel with no companion HVA: the required-pair failure
            // is independent of which retail geometry supplies the VXL bytes.
            std::fs::write(
                directory.path().join("FVBARL1.VXL"),
                assets.get_ref("FVTUR1.VXL").unwrap(),
            )
            .unwrap();
        }
        let fixture = AssetManager::from_loose_root_for_test(directory.path());
        let art = IniFile::from_str("[FV]\nVoxel=yes\n");
        let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&IniFile::from_str(&format!(
            "[VehicleTypes]\n0=FV\n[FV]\nTurretCount=2\nTurret={turret}\nIsGattling={gattling}\n"
        )), &art)
        .unwrap();
        rules.install_art_fixture(crate::rules::art_data::ArtRegistry::from_ini(&art));
        assert_eq!(
            UnitModel::load(&fixture, "FV", Some(&rules)).map(|model| model.guns.len()),
            expected_guns,
            "{name}"
        );
    }
}

/// Phobos `[General] ArtImageSwap=true`: a vehicle's own ART `Image=` names
/// its VXL, while `Voxel=` and the other flags stay on that own section.
/// Retail assets prove the renamed `SAPC` files actually load; the naming
/// assertions run even without a game directory.
#[test]
fn phobos_art_image_swap_names_vehicle_voxel_from_art() {
    let rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(
            "[General]\nArtImageSwap=true\n\
             [VehicleTypes]\n0=SAPCX\n\
             [SAPCX]\nName=Subterranean APC\nStrength=500\nSpeed=6\nTurret=no\n",
        ),
        &IniFile::from_str("[SAPCX]\nImage=SAPC\nVoxel=yes\nRemapable=yes\nCameo=sapicon\n"),
    )
    .unwrap();
    assert_eq!(rules.object("SAPCX").unwrap().image, "SAPCX");
    assert_eq!(
        rules.object("SAPCX").unwrap().voxel_image_load(),
        Some("SAPC")
    );
    assert_eq!(voxel_image_id("SAPCX", Some(&rules)), "SAPC");

    use crate::rules::retail_ini_fixture::retail_assets;
    let Some((_, assets)) = retail_assets() else {
        return;
    };
    let model = UnitModel::load(&assets, "SAPCX", Some(&rules)).expect("SAPC.VXL loads");
    assert_eq!(model.body.unwrap().identity().0, "SAPC");
}

#[test]
fn enabling_surface_upgrades_a_resident_body_only_once() {
    use crate::rules::retail_ini_fixture::retail_assets;
    let Some((_, assets)) = retail_assets() else { return };
    let mut atlas = UnitAtlas::new(8192);
    let key = UnitSpriteKey {
        type_id: "HTNK".into(),
        layer: VxlLayer::Body,
        turret_index: 0,
        facing: 32,
        frame: 0,
        slope_type: 0,
        barrel_pitch: 0,
    };
    let model = UnitModel::load(&assets, &key.type_id, None).unwrap();
    atlas.models.insert(key.type_id.clone(), model);
    atlas.resident.get_mut().undrawn.insert(key.clone());
    let native = atlas.get(&key).unwrap();
    assert!(atlas.resident.borrow().hd_uploads.is_empty());
    for enabled in [true, false, true] {
        atlas.set_hd_voxels(enabled, enabled);
        assert_eq!(atlas.get(&key), Some(native));
        let resident = atlas.resident.borrow();
        assert_eq!(resident.hd_uploads.len(), 1);
        assert_eq!(resident.hd_uploads[0].size, native.pixel_size.map(|n| n as u32 * 2));
    }
}

#[test]
fn ground_vehicles_get_shadow_models_without_jumpjet_locomotor_warheads() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=TNK\n1=SHP\n2=TUN\n\
         [TNK]\nStrength=100\nLocomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\
         [SHP]\nStrength=100\nLocomotor={2BEA74E1-7CCA-11d3-BE14-00104B62A16C}\n\
         [TUN]\nStrength=100\nLocomotor={4A582743-9839-11d1-B709-00A024DDAFD1}\n",
    ))
    .unwrap();
    for id in ["TNK", "SHP", "TUN"] {
        let shadow = ShadowModel::for_type(&rules, id)
            .unwrap_or_else(|| panic!("{id} must admit native shadow templates without Magnetron"));
        assert!(shadow.ground, "{id} should mark ground shadow support");
    }
}
