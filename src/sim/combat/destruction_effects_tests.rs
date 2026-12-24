//! Rust regression tests for the death-anim producers. Expected draws are
//! replayed on a clone of the Scenario stream in the native order recorded on
//! each producer; they are not native goldens. The retail Dustbowl test is the
//! exception: it compares a building death against native execution
//! (`tools/spatial_oracle/building_death_anims.py`).

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::sim::combat::{EntityDamageEvent, RAD_NO_ATTACKER, ReceiverCallFlags};
use crate::sim::house_state::HouseState;
use crate::sim::rng::SimRng;
const RULES: &str = "\
[General]
AlliedCrew=E1
Engineer=ENGINEER
AlliedSurvivorDivisor=500
RefundPercent=50%
[InfantryTypes]
0=E1
1=ENGINEER
[VehicleTypes]
0=PLAIN
1=APOC
2=VETBOOM
3=AMMOBOOM
4=EMPTYBOOM
5=SHIP
6=SKIFF
7=SUB
[AircraftTypes]
0=JET
[BuildingTypes]
0=PLANT
1=HALL
2=SHED
3=DEPOT
4=STATUE
[Warheads]
0=KILLWH
1=Super
[E1]
Strength=125
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[ENGINEER]
Strength=75
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[PLAIN]
Strength=100
Explosion=EXPA,EXPB,EXPC
DestroyAnim=DESTA
[APOC]
Strength=100
Explodes=yes
Explosion=EXPA,EXPB,EXPC
[VETBOOM]
Strength=100
VeteranAbilities=EXPLODES
Explosion=EXPA,EXPB,EXPC
[AMMOBOOM]
Strength=100
Explodes=yes
Ammo=3
Explosion=EXPA,EXPB,EXPC
[EMPTYBOOM]
Strength=100
Explodes=yes
Ammo=0
Explosion=EXPA,EXPB,EXPC
[SHIP]
Strength=100
Naval=yes
Speed=6
SpeedType=Float
MovementZone=Water
Locomotor={2BEA74E1-7CCA-11d3-BE14-00104B62A16C}
Weight=4
Explosion=EXPA,EXPB,EXPC
[SKIFF]
Strength=100
Naval=yes
Speed=6
SpeedType=Float
MovementZone=Water
Locomotor={2BEA74E1-7CCA-11d3-BE14-00104B62A16C}
Weight=1
Explosion=EXPA,EXPB,EXPC
[SUB]
Strength=100
Naval=yes
Speed=6
SpeedType=Float
MovementZone=Water
Locomotor={2BEA74E1-7CCA-11d3-BE14-00104B62A16C}
Underwater=yes
Weight=4
Explosion=EXPA,EXPB,EXPC
[JET]
Strength=100
Explosion=EXPA,EXPB
DestroyAnim=DESTA
[PLANT]
Strength=100
Explosion=EXPA,EXPB
DestroyAnim=DESTA
[HALL]
Strength=100
DestroyAnim=DESTA
[SHED]
Strength=100
[STATUE]
Strength=100
DestroyAnim=DESTA
[DEPOT]
Strength=100
Cost=800
Crewed=yes
Explosion=EXPA,EXPB
DestroyAnim=DESTA
[KILLWH]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
[Super]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
Tiberium=yes
ProneDamage=100%
Sparky=no
InfDeath=2
PenetratesBunker=yes
AnimList=XGRYSML1,XGRYSML2,EXPLOSML,XGRYMED1,XGRYMED2,EXPLOMED,EXPLOLRG,TWLT070
";

const ART: &str = "\
[PLANT]
Foundation=2x2
[HALL]
Foundation=1x1
[SHED]
Foundation=1x1
[STATUE]
Foundation=1x1
Palette=lib
[DEPOT]
Foundation=2x2
[EXPA]
End=10
[EXPB]
End=10
[EXPC]
End=10
[DESTA]
End=10
";

fn rules() -> RuleSet {
    rules_from(RULES)
}

fn rules_from(text: &str) -> RuleSet {
    rules_with_art(text, ART)
}

fn rules_with_art(text: &str, art_text: &str) -> RuleSet {
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(text),
        &IniFile::from_str(art_text),
    )
    .expect("death anim rules");
    let mut art = crate::rules::art_data::ArtRegistry::from_ini(&IniFile::from_str(art_text));
    for name in ["EXPA", "EXPB", "EXPC", "DESTA"] {
        art.bind_anim_frame_count_for_test(name, 10);
    }
    rules.install_art_fixture(art);
    rules
}

fn sim(seed: u64) -> Simulation {
    let mut sim = Simulation::with_seed(seed);
    let owner = sim.interner.intern("Americans");
    sim.houses
        .register(HouseState::new(owner, 0, None, false, 0, 10));
    sim
}

fn spawn(sim: &mut Simulation, rules: &RuleSet, kind: &str, rx: u16, ry: u16) -> u64 {
    sim.spawn_object_at_height(kind, "Americans", rx, ry, 0, 0, rules)
        .unwrap_or_else(|| panic!("{kind} spawns"))
}

/// Every anim in creation order: (type, coordinate, delay, flags, zAdjust).
fn anims(sim: &Simulation) -> Vec<(String, AnimWorldCoord, i32, u32, i32)> {
    sim.substrate
        .anims
        .iter()
        .map(|(_, anim)| {
            (
                sim.interner.resolve(anim.type_id()).to_string(),
                anim.world_coord(),
                anim.runtime().delay_remaining,
                anim.draw_flags(),
                anim.z_adjust(),
            )
        })
        .collect()
}

fn pick(rng: &mut SimRng, list: &[&str]) -> String {
    list[(rng.next_u32() % list.len() as u32) as usize].to_string()
}

/// The Aircraft death arm plays one Explosion= anim and no DestroyAnim=.
#[test]
fn a_dying_aircraft_plays_one_explosion_and_no_destroy_anim() {
    let rules = rules();
    let mut sim = sim(3);
    let jet = spawn(&mut sim, &rules, "JET", 12, 12);
    let mut replay = sim.scenario_rng.clone();
    let mut recorded = Vec::new();
    aircraft_death_explosion(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.lifecycle_test_events,
        &sim.receiver_fixture,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &mut sim.houses,
        &sim.effect_anims,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &mut sim.alpha_shapes,
        &rules,
        jet,
        &mut recorded,
    );
    let explosion = pick(&mut replay, &["EXPA", "EXPB"]);
    let played: Vec<_> = anims(&sim).into_iter().map(|anim| anim.0).collect();
    assert_eq!(played, vec![explosion]);
    assert_eq!(sim.scenario_rng.state(), replay.state());
}

fn kill(sim: &mut Simulation, rules: &RuleSet, id: u64) {
    kill_with(sim, rules, id, "KILLWH", RAD_NO_ATTACKER, None);
}

fn kill_with(
    sim: &mut Simulation,
    rules: &RuleSet,
    id: u64,
    warhead: &str,
    attacker: u64,
    house: Option<InternedId>,
) {
    let warhead = sim.interner.intern(warhead);
    let hit = EntityDamageEvent::direct_receiver(
        id,
        100_000,
        0,
        attacker,
        house,
        warhead,
        ReceiverCallFlags {
            ignore_defenses: false,
            arg6: false,
        },
    );
    sim.commit_noncombat_aoe_hits(
        rules,
        None,
        &[hit],
        &mut crate::sim::world::FrameEffects::default(),
    );
}

/// A 20x20 open map whose cell (12, 12) stands two levels up, on Water or
/// Clear.
fn water_cell_sim(rules: &RuleSet, water: bool) -> Simulation {
    use crate::map::resolved_terrain::{ResolvedTerrainGrid, test_flat_cell};
    use crate::rules::terrain_rules::SpeedCostProfile;

    let open = SpeedCostProfile {
        foot: Some(crate::util::native_x87::NativeF32Bits::ONE),
        track: Some(crate::util::native_x87::NativeF32Bits::ONE),
        wheel: Some(crate::util::native_x87::NativeF32Bits::ONE),
        float: Some(crate::util::native_x87::NativeF32Bits::ONE),
        amphibious: Some(crate::util::native_x87::NativeF32Bits::ONE),
        float_beach: Some(crate::util::native_x87::NativeF32Bits::ONE),
        hover: Some(crate::util::native_x87::NativeF32Bits::ONE),
        winged: Some(crate::util::native_x87::NativeF32Bits::ONE),
    };
    let mut sim = sim(9);
    let cells = (0..20_u16)
        .flat_map(|y| (0..20_u16).map(move |x| (x, y)))
        .map(|(x, y)| {
            let mut cell = test_flat_cell(x, y);
            cell.speed_costs = open;
            cell.base_speed_costs = open;
            if (x, y) == (12, 12) {
                cell.level = 2;
                cell.land_type = if water {
                    LandType::Water.as_index()
                } else {
                    LandType::Clear.as_index()
                };
                cell.base_land_type = cell.land_type;
            }
            cell
        })
        .collect();
    sim.install_resolved_terrain_for_new_map(ResolvedTerrainGrid::from_cells(20, 20, cells));
    sim.set_playfield_bounds_for_test(Some(crate::sim::cell_rect::PlayfieldBounds {
        base: 20,
        off_fc: -128,
        off_100: -128,
        off_104: 256,
        off_108: 256,
    }));
    sim.set_playfield_size_height_for_test(Some(20));
    assert!(sim.rebuild_dynamic_navigation(rules));
    sim
}

/// Puts `id` `height` leptons above cell (12, 12)'s two ground levels and,
/// for a bomb, lands it from a DropAsBomb fall (the +8F byte persists).
fn drop_at_height(sim: &mut Simulation, id: u64, bomb: bool, height: i32) {
    let entity = sim.substrate.entities.get_mut(id).unwrap();
    // Two ground levels exercise a raw world Z rather than a floor-Z
    // substitute. Native GetHeight still sees the given height.
    entity.position.set_exact_z_leptons_for_test(Some(
        2 * crate::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS + height,
    ));
    if bomb {
        entity.begin_bomb_fall();
        entity.finish_fall();
        assert!(entity.was_dropped_as_bomb(), "landing retains +8F");
    }
}

/// Rust regression through the production damage receiver. Instruction
/// evidence: Techno702232, Unit737E78 and Infantry5181B5 (retail gamemd).
/// Both water branches retain Location Z and construct Wake before the
/// selected splash, with no selection draws. The low bomb gate alone skips
/// Techno's debris; high bombs and ordinary water deaths still consume it.
#[test]
fn low_dropped_bombs_use_class_water_splashes_without_debris() {
    let text = RULES
        .replace("[General]\n", "[General]\nWake=EXPA\n")
        .replace("1=ENGINEER\n", "1=ENGINEER\n2=ROCKET\n")
        .replace(
            "[PLAIN]\nStrength=100\nExplosion=EXPA,EXPB,EXPC\nDestroyAnim=DESTA",
            "[PLAIN]\nStrength=100\nExplosion=DESTA\nMaxDebris=2\nMinDebris=1\nDebrisAnims=DESTA",
        )
        + "\n[CombatDamage]\nSplashList=EXPC,EXPB\n\
           [ROCKET]\nStrength=100\nJumpJet=yes\nCrashable=yes\nSpeed=4\n\
           Locomotor={92612C46-F71F-11d1-AC9F-006008055BB5}\n";
    let rules = rules_from(&text);
    for (kind, bomb, height, water, splash) in [
        ("PLAIN", true, 10, true, Some(("EXPB", 5))),
        ("PLAIN", true, 0, true, Some(("EXPB", 5))),
        ("PLAIN", false, 0, true, None),
        ("PLAIN", true, 11, true, None),
        ("PLAIN", true, 0, false, None),
        ("E1", true, 10, true, Some(("EXPC", 3))),
        ("E1", true, 0, true, Some(("EXPC", 3))),
        ("ROCKET", true, 0, true, Some(("EXPC", 3))),
        ("ROCKET", true, 10, true, Some(("EXPC", 3))),
        ("SHIP", true, 0, true, None),
    ] {
        let mut sim = water_cell_sim(&rules, water);
        let id = spawn(&mut sim, &rules, kind, 12, 12);
        drop_at_height(&mut sim, id, bomb, height);
        let raw = position_world_coord(&sim.substrate.entities.get(id).unwrap().position);
        let before = sim.scenario_rng.state();
        kill(&mut sim, &rules, id);
        let played = anims(&sim);
        if let Some((name, lift)) = splash {
            assert_eq!(
                played,
                vec![
                    (
                        "EXPA".to_string(),
                        AnimWorldCoord {
                            x: raw.x,
                            y: raw.y,
                            z: raw.z
                        },
                        0,
                        0x600,
                        0,
                    ),
                    (
                        name.to_string(),
                        AnimWorldCoord {
                            x: raw.x,
                            y: raw.y,
                            z: raw.z + lift
                        },
                        0,
                        0x600,
                        0,
                    ),
                ],
                "{kind} bomb={bomb} height={height} water={water}",
            );
            // Jumpjet Stop_Driver legitimately consumes placement draws
            // before this concrete death arm. Plain foot/vehicle controls
            // isolate the splash selections' absence of RNG draws.
            if kind != "ROCKET" {
                assert_eq!(sim.scenario_rng.state(), before, "no selection draw");
            }
            if kind == "ROCKET" && height > 0 {
                let entity = sim.substrate.entities.get(id).unwrap();
                assert!(
                    entity.crash.is_crashing(),
                    "common Crashable tail follows splash"
                );
                assert!(entity.lifecycle.object_alive());
                assert_eq!(entity.health.current(), 0);
                assert!(!entity.death.is_dying());
                assert!(!sim.substrate.pending_delete.contains_object(&id));
                continue;
            }
            assert!(
                !sim.substrate
                    .entities
                    .get(id)
                    .unwrap()
                    .lifecycle
                    .object_alive()
            );
            assert!(sim.substrate.pending_delete.contains_object(&id));
        } else if kind == "SHIP" {
            assert!(played.is_empty(), "ship sinking precedes water splash");
            let ship = sim.substrate.entities.get(id).unwrap();
            assert!(ship.sinking.is_active());
            assert_eq!(ship.health.current(), 1);
        } else {
            assert!(
                played.len() >= 2,
                "debris plus ordinary explosion: {played:?}"
            );
            assert!(played.iter().all(|anim| anim.0 == "DESTA"));
            assert_ne!(sim.scenario_rng.state(), before, "debris/explosion draw");
        }
    }
}

/// Through the production receiver: an infantryman's InfDeath anim is built
/// inline at its Location with the death producers' `0x600`/0 arguments
/// (InfDeath 3 at `0x00518693`), and only InfDeath 8's `InfantryVirus=`
/// takes an owner (`0x0051887B..0x005188A9`): the killing source's house,
/// else the receiver's house argument.
#[test]
fn infantry_death_anims_are_built_inline_and_the_virus_takes_the_killers_house() {
    let text = RULES
        .replace(
            "[General]\n",
            "[General]\nInfantryExplode=EXPA\nInfantryVirus=EXPB\n",
        )
        .replace("1=Super\n", "1=Super\n2=BLASTWH\n3=VIRUSWH\n")
        + "[BLASTWH]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\nInfDeath=3\n\
[VIRUSWH]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\nInfDeath=8\n";
    let rules = rules_from(&text);
    let owners = |sim: &Simulation| -> Vec<Option<String>> {
        sim.substrate
            .anims
            .iter()
            .map(|(_, anim)| {
                anim.owner_house()
                    .map(|house| sim.interner.resolve(house).to_string())
            })
            .collect()
    };
    let world = || {
        let mut sim = sim(5);
        let russians = sim.interner.intern("Russians");
        sim.houses
            .register(HouseState::new(russians, 1, None, false, 0, 10));
        (sim, russians)
    };

    let (mut sim, _) = world();
    let victim = spawn(&mut sim, &rules, "E1", 12, 12);
    let [x, y] = crate::sim::movement::ground_pose::position_world_xy(
        &sim.substrate.entities.get(victim).unwrap().position,
    );
    kill_with(&mut sim, &rules, victim, "BLASTWH", RAD_NO_ATTACKER, None);
    let location = AnimWorldCoord { x, y, z: 0 };
    assert_eq!(
        anims(&sim),
        vec![("EXPA".to_string(), location, 0, 0x600, 0)]
    );
    assert_eq!(owners(&sim), vec![None]);

    let (mut sim, _) = world();
    let victim = spawn(&mut sim, &rules, "E1", 12, 12);
    let killer = sim
        .spawn_object_at_height("E1", "Russians", 14, 12, 0, 0, &rules)
        .unwrap();
    kill_with(&mut sim, &rules, victim, "VIRUSWH", killer, None);
    assert_eq!(
        anims(&sim),
        vec![("EXPB".to_string(), location, 0, 0x600, 0)]
    );
    assert_eq!(owners(&sim), vec![Some("Russians".to_string())]);

    let (mut sim, russians) = world();
    let victim = spawn(&mut sim, &rules, "E1", 12, 12);
    kill_with(
        &mut sim,
        &rules,
        victim,
        "VIRUSWH",
        RAD_NO_ATTACKER,
        Some(russians),
    );
    assert_eq!(owners(&sim), vec![Some("Russians".to_string())]);
}

/// `0x00441D2F..0x00441D61`: a custom-palette type (`+0xDF0`) gives its
/// DestroyAnim GetRemapColour's scheme from that palette for its owner; the
/// same anim from an ordinary type gains a house remap only with Ares.
#[test]
fn a_custom_palette_building_gives_its_destroy_anim_the_palette_scheme() {
    use crate::assets::asset_manager::{AssetManager, test_support::TestDirectory};
    use crate::sim::anim_class::AnimRemap;
    let mut rules = rules();
    let palette_root = TestDirectory::new("destroy-anim-palette");
    std::fs::write(palette_root.path().join("LIBTEM.PAL"), [0u8; 768]).unwrap();
    let assets = AssetManager::from_loose_root_for_test(palette_root.path());
    rules.bind_effect_assets(&assets, "tem", "TEMPERATE");
    let remaps = |kind: &str| {
        let mut sim = sim(5);
        let building = spawn(&mut sim, &rules, kind, 10, 20);
        kill(&mut sim, &rules, building);
        let owner = sim.interner.intern("Americans");
        let remaps: Vec<_> = sim
            .substrate
            .anims
            .iter()
            .map(|(_, anim)| {
                (
                    sim.interner.resolve(anim.type_id()).to_string(),
                    anim.remap(),
                )
            })
            .collect();
        (remaps, owner, sim.interner.get("lib"))
    };
    let (statue, owner, palette) = remaps("STATUE");
    assert_eq!(
        statue,
        [(
            "DESTA".to_string(),
            Some(AnimRemap::ExtraBuildingScheme {
                house: owner,
                palette: palette.unwrap()
            })
        )]
    );
    let (hall, owner, _) = remaps("HALL");
    assert_eq!(
        hall,
        [(
            "DESTA".to_string(),
            rules.ares().then_some(AnimRemap::House(owner))
        )]
    );
}

/// A retained request with no loaded group keeps the original null remap;
/// Ares441D25->441D37 instead assigns the ordinary house conversion.
#[test]
fn palette_binding_missing_file_keeps_destroy_anim_unremapped() {
    use crate::assets::asset_manager::{AssetManager, test_support::TestDirectory};
    use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
    let art = IniFile::from_str(ART);
    let mut layers = RulesLayerStack::new(IniFile::from_str(RULES));
    layers.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[STATUE]\nImage=EMPTY\n"),
    );
    let processed = layers.process_with_fixed_art(&art).unwrap();
    let mut rules = RuleSet::from_processed_rules(&processed).unwrap();
    let mut registry = crate::rules::art_data::ArtRegistry::from_ini(&art);
    registry.bind_anim_frame_count_for_test("DESTA", 10);
    rules.install_art_data(registry);
    let root = TestDirectory::new("destroy-anim-missing-palette");
    let assets = AssetManager::from_loose_root_for_test(root.path());
    rules.bind_effect_assets(&assets, "tem", "TEMPERATE");
    assert_eq!(
        rules.object("STATUE").unwrap().custom_palette_name(),
        Some("lib")
    );
    let mut sim = sim(5);
    let building = spawn(&mut sim, &rules, "STATUE", 10, 20);
    kill(&mut sim, &rules, building);
    let remaps: Vec<_> = sim
        .substrate
        .anims
        .iter()
        .map(|(_, anim)| (sim.interner.resolve(anim.type_id()), anim.remap()))
        .collect();
    let owner = sim.interner.get("Americans").unwrap();
    assert_eq!(
        remaps,
        [(
            "DESTA",
            rules
                .ares()
                .then_some(crate::sim::anim_class::AnimRemap::House(owner))
        )]
    );
}

/// Legal original one-successful-group case: A's failed request is retained
/// through an empty later ART read, while B's valid group must still bind.
/// A must neither shadow B's body/MAKE palette nor inherit B's DestroyAnim
/// scheme (717820 null-store,626F47..626F62 loaded-group count,441D25).
#[test]
fn palette_binding_failed_request_does_not_shadow_or_inherit_loaded_group() {
    use crate::assets::asset_manager::{AssetManager, test_support::TestDirectory};
    use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
    use crate::sim::anim_class::AnimRemap;
    let root_rules = RULES.replace(
        "[HALL]\nStrength=100\nDestroyAnim=DESTA",
        "[HALL]\nStrength=100\nDestroyAnim=DESTA\nImage=MISS",
    );
    let art = IniFile::from_str(&format!("{ART}\n[MISS]\nPalette=missing\n[EMPTY]\n"));
    let mut layers = RulesLayerStack::new(IniFile::from_str(&root_rules));
    layers.push(
        RulesLayerKind::Scenario,
        IniFile::from_str("[HALL]\nImage=EMPTY\n"),
    );
    let processed = layers.process_with_fixed_art(&art).unwrap();
    let mut rules = RuleSet::from_processed_rules(&processed).unwrap();
    let mut registry = crate::rules::art_data::ArtRegistry::from_ini(&art);
    registry.bind_anim_frame_count_for_test("DESTA", 10);
    rules.install_art_data(registry);
    let root = TestDirectory::new("retained-missing-plus-valid-palette");
    std::fs::write(root.path().join("LIBTEM.PAL"), [0u8; 768]).unwrap();
    let assets = AssetManager::from_loose_root_for_test(root.path());
    assert_eq!(rules.object("HALL").unwrap().image, "EMPTY");
    assert_eq!(
        rules.object("HALL").unwrap().custom_palette_name(),
        Some("missing")
    );
    assert_eq!(
        rules.object("STATUE").unwrap().custom_palette_name(),
        Some("lib")
    );
    // The public body/MAKE resolver skips A's missing file and names B's
    // actual group, instead of a first-request marker shared by every type.
    let (name, _palette) = rules
        .load_extra_building_palette(&assets, "tem", None)
        .unwrap();
    assert_eq!(name, "lib");
    rules.bind_effect_assets(&assets, "tem", "TEMPERATE");
    for (kind, loaded) in [("HALL", false), ("STATUE", true)] {
        assert_eq!(
            rules
                .loaded_custom_palette_name(rules.object(kind).unwrap())
                .is_some(),
            loaded
        );
        let mut sim = sim(5);
        let owner = sim.interner.intern("Americans");
        let building = spawn(&mut sim, &rules, kind, 10, 20);
        kill(&mut sim, &rules, building);
        let remaps: Vec<_> = sim
            .substrate
            .anims
            .iter()
            .map(|(_, anim)| (sim.interner.resolve(anim.type_id()), anim.remap()))
            .collect();
        assert_eq!(
            remaps,
            [(
                "DESTA",
                if loaded {
                    Some(AnimRemap::ExtraBuildingScheme {
                        house: owner,
                        palette: sim.interner.get("lib").unwrap(),
                    })
                } else {
                    rules.ares().then_some(AnimRemap::House(owner))
                }
            )],
            "{kind}"
        );
    }
}

/// Ares441D25->441D37 assigns GetRemapColour for every DestroyAnim. Two
/// successful groups must remain distinct after their donor buildings leave
/// the world, including a TerrainPalette donor whose body uses the ISO palette.
#[test]
fn destroy_anim_retains_each_loaded_palette_and_house_fallback_after_save() {
    use crate::assets::asset_manager::{AssetManager, test_support::TestDirectory};
    use crate::rules::art_data::ArtRegistry;
    use crate::sim::anim_class::AnimRemap;
    let mut ini = IniFile::from_str(RULES);
    ini.merge(&IniFile::from_str(
        "[BuildingTypes]\n5=NORMAL\n[HALL]\nImage=FIRST\n\
         [SHED]\nImage=MISSING\nDestroyAnim=DESTA\n\
         [NORMAL]\nStrength=100\nDestroyAnim=DESTA\n",
    ));
    let art = IniFile::from_str(&format!(
        "{ART}\n[FIRST]\nPalette=first\nTerrainPalette=yes\nFoundation=1x1\n\
         [MISSING]\nPalette=absent\nFoundation=1x1\n[NORMAL]\nFoundation=1x1\n"
    ));
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
    let mut registry = ArtRegistry::from_ini(&art);
    registry.bind_anim_frame_count_for_test("DESTA", 10);
    rules.install_art_data(registry);
    let root = TestDirectory::new("destroy-anim-per-type-palettes");
    std::fs::write(root.path().join("FIRSTTEM.PAL"), [1u8; 768]).unwrap();
    let assets = AssetManager::from_loose_root_for_test(root.path());
    rules.bind_effect_assets(&assets, "tem", "TEMPERATE");
    let one_group_hash = rules.simulation_config_hash();
    std::fs::write(root.path().join("LIBTEM.PAL"), [2u8; 768]).unwrap();
    let assets = AssetManager::from_loose_root_for_test(root.path());
    rules.bind_effect_assets(&assets, "tem", "TEMPERATE");
    assert_eq!(
        one_group_hash != rules.simulation_config_hash(),
        rules.ares()
    );
    assert!(rules.art().get("FIRST").unwrap().terrain_palette);

    let mut sim = sim(5);
    let owner = sim.interner.get("Americans").unwrap();
    // The shared interner preserves first spelling; palette lookup is still
    // case-insensitive after this identity is frozen and later rendered.
    let first = sim.interner.intern("FIRST");
    let lib = sim.interner.intern("lib");
    let fallback = rules.ares().then_some(AnimRemap::House(owner));
    let expected = [
        Some(AnimRemap::ExtraBuildingScheme {
            house: owner,
            palette: first,
        }),
        if rules.ares() {
            Some(AnimRemap::ExtraBuildingScheme {
                house: owner,
                palette: lib,
            })
        } else {
            None
        },
        fallback,
        fallback,
    ];
    for (index, kind) in ["HALL", "STATUE", "SHED", "NORMAL"].into_iter().enumerate() {
        let building = spawn(&mut sim, &rules, kind, 10 + index as u16 * 3, 20);
        kill(&mut sim, &rules, building);
        sim.flush_pending_delete();
        assert!(
            sim.entities().get(building).is_none(),
            "donor {kind} retired"
        );
    }
    let remaps: Vec<_> = sim.anims().map(|(_, anim)| anim.remap()).collect();
    assert_eq!(remaps, expected);
    let bytes = crate::util::save_codec::serialize(&sim).unwrap();
    let restored: Simulation = crate::util::save_codec::deserialize(&bytes).unwrap();
    assert_eq!(
        restored
            .anims()
            .map(|(_, anim)| anim.remap())
            .collect::<Vec<_>>(),
        expected
    );
    assert_eq!(restored.interner.resolve(first), "FIRST");
    assert_eq!(restored.interner.resolve(lib), "lib");
    let id = *sim.anims().next().unwrap().0;
    let before = sim.state_hash();
    sim.substrate.anims.set_anim_remap(
        id,
        AnimRemap::ExtraBuildingScheme {
            house: owner,
            palette: lib,
        },
    );
    assert_ne!(
        sim.state_hash(),
        before,
        "the frozen palette enters simulation hashing"
    );
}
