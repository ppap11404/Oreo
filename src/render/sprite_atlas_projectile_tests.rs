use super::*;
use crate::rules::ini_parser::IniFile;
fn rules(rules: &str, art: &str) -> RuleSet {
    let art = IniFile::from_str(art);
    let mut rules =
        RuleSet::from_ini_with_fixed_art_for_test(&IniFile::from_str(rules), &art).unwrap();
    rules.install_art_data(ArtRegistry::from_ini(&art));
    rules
}

/// An Ares mod gives `[SeitaadMissileP] Image=NANOBALLSM` an AnimType with
/// `CustomPalette=`. Hook 0x468379 gives the bullet that palette in every
/// bullet context, but only when its Image is an AnimType (Find 1000D3E0);
/// hook 0x4232CE gives an anim its own only when it has no scheme of its own
/// and no AltPalette (0x4232AB, 0x4232D8). The name opens with its first
/// `~~~` as the theater extension and no `.pal` added
/// (CustomPalette::LoadFromINI 10076160).
#[test]
fn ares_custom_palette_reaches_bullets_and_plain_anims_only() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = rules(
        "[Animations]\n0=NANOBALLSM\n1=ALTANIM\n\
         [VehicleTypes]\n0=SEITAAD\n\
         [SEITAAD]\nPrimary=SeitaadMissile\nSecondary=LooseMissile\n\
         [SeitaadMissile]\nProjectile=SeitaadMissileP\n\
         [SeitaadMissileP]\nImage=NANOBALLSM\n\
         [LooseMissile]\nProjectile=LooseP\n[LooseP]\nImage=LOOSE\n",
        "[NANOBALLSM]\nCustomPalette=axes~~~.pal\nShouldUseCellDrawer=no\n\
         [ALTANIM]\nCustomPalette=alt~~~~~~\nAltPalette=yes\n\
         [LOOSE]\nCustomPalette=axes~~~.pal\n",
    );
    let key = |palette_context, type_id: &str| ShpSpriteKey {
        palette_context,
        type_id: type_id.into(),
        facing: 0,
        frame: 0,
        house_color: crate::rules::house_colors::NO_REMAP,
    };
    let bullets = [
        ShpPaletteContext::BulletDefault,
        ShpPaletteContext::BulletAnim,
        ShpPaletteContext::BulletFirer,
    ]
    .map(|context| key(context, "SeitaadMissileP"));
    let anim = key(ShpPaletteContext::GlobalAnim, "NANOBALLSM");
    let config = rules.art().anim_runtime_config("NANOBALLSM");
    let attached = key(attached_anim_palette_context(config), "NANOBALLSM");
    let frozen = key(frozen_anim_palette_context(config), "NANOBALLSM");
    let schemed = key(ShpPaletteContext::AnimScheme, "NANOBALLSM");
    let alt = key(ShpPaletteContext::GlobalAnim, "ALTANIM");
    let loose = key(ShpPaletteContext::BulletDefault, "LooseP");
    let mut ares = AresCustomPalettes::default();
    let mut opened = Vec::new();
    for key in bullets.iter().chain([&anim, &attached, &frozen, &schemed, &alt, &loose]) {
        ares.register(key, Some(&rules), Some(rules.art()), "sno", &mut |file| {
            opened.push(file.to_owned());
            true
        });
    }
    assert_eq!(opened, ["axessno.pal", "axessno.pal", "altsno~~~"]);
    let empty = HashSet::new();
    let choose = |key| sprite_palette_for_key(key, Some(rules.art()), &empty, &empty, None, &ares);
    for key in &bullets {
        assert_eq!(
            choose(key),
            SpritePaletteChoice::AresCustom,
            "{:?}",
            key.palette_context
        );
    }
    assert_eq!(choose(&anim), SpritePaletteChoice::AresCustom);
    assert_eq!(choose(&attached), SpritePaletteChoice::AresCustom);
    assert_eq!(choose(&frozen), SpritePaletteChoice::AresCustom);
    assert_eq!(choose(&schemed), SpritePaletteChoice::Unit);
    assert_eq!(choose(&alt), SpritePaletteChoice::Unit);
    assert_eq!(choose(&loose), SpritePaletteChoice::Bullet);
}

#[test]
fn firer_registration_covers_each_house_scheme_and_lookup_uses_the_supplied_one() {
    let rules = rules(
        "[VehicleTypes]\n0=MTNK\n[MTNK]\nPrimary=105mm\n[105mm]\nProjectile=Cannon\n[Cannon]\nImage=120MM\nFirersPalette=yes\n",
        "",
    );
    let projectile = rules.projectile("Cannon").unwrap();
    let assets = AssetManager::from_loose_root_for_test(&std::env::temp_dir());
    // Already bound two-frame asset. The draw selects the retained Bullet+114
    // House's scheme or the local player's (`0x004683A1..0x004683D1`), so
    // every House colour of the match is registered, and no ANIM.PAL key.
    let mut files = HashMap::from([("CANNON".to_string(), ("120MM.SHP".to_string(), 2))]);
    let house_colors = HouseColorMap::from([
        ("Russians".to_string(), HouseColorIndex(4)),
        ("Americans".to_string(), HouseColorIndex(2)),
        ("Neutral".to_string(), crate::rules::house_colors::NO_REMAP),
    ]);
    let mut needed = HashSet::new();
    register_projectile_frames(
        &mut needed,
        &mut files,
        &assets,
        Some(&rules),
        &house_colors,
        "tem",
        "TEMPERATE",
        None,
    );
    let expected: HashSet<_> = (0..2)
        .flat_map(|frame| {
            house_colors
                .values()
                .map(move |&color| projectile_key("Cannon", projectile, frame, color))
        })
        .collect();
    assert_eq!(needed, expected);
    assert!(
        needed
            .iter()
            .all(|key| key.palette_context == ShpPaletteContext::BulletFirer)
    );
    let entry = |page| ShpSpriteEntry {
        uv_origin: [0.0; 2],
        uv_size: [1.0; 2],
        pixel_size: [4.0; 2],
        offset_x: -2.0,
        offset_y: -2.0,
        canvas_rect: [-12.0, -12.0, 24.0, 24.0],
        extended: false,
        page,
        source_palette: 1,
    };
    for frame in 0..2 {
        let russian = projectile_key("Cannon", projectile, frame, HouseColorIndex(4));
        let american = projectile_key("Cannon", projectile, frame, HouseColorIndex(2));
        let atlas = SpriteAtlas::new(
            Vec::new(),
            HashMap::from([(russian, entry(0)), (american, entry(1))]),
            ShpPalettes::default(),
        );
        for (scheme, page) in [(HouseColorIndex(4), 0), (HouseColorIndex(2), 1)] {
            assert_eq!(
                atlas
                    .projectile_sprite("Cannon", projectile, frame, scheme)
                    .unwrap()
                    .page,
                page
            );
        }
        assert!(
            atlas
                .projectile_sprite("Cannon", projectile, 2, HouseColorIndex(4))
                .is_none()
        );
    }
}
