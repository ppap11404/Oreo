//! Ordinary retail firing and original Techno6FD620 copied mode0/1 births.
//! The native component supplies declared inputs and independent expected
//! fields; the production FLH/depth owners remain the only implementation.

use crate::rules::ini_parser::IniFile;
use crate::rules::retail_ini_fixture::RetailBattleRules;
use crate::rules::ruleset::RuleSet;
use crate::sim::command::Command;
use crate::sim::projectile::ProjectileTarget;
use crate::sim::vision::FogState;
use crate::sim::world::{LifecycleOutput, Simulation};
use super::radiation_beam::CopiedBeamMode;
use crate::sim::world::intern_rule_type_ids;
use crate::sim::world::path_grid_snapshot;

fn eruption_rules() -> Option<RetailBattleRules> {
    crate::rules::retail_ini_fixture::retail_battle_rules_with_map_patch(&IniFile::from_str(
        "[DESO]\nPrimary=RadEruptionWeapon\n\n[RadEruptionWeapon]\nIsRadEruption=yes\nAreaFire=no\n",
    ))
}

/// SpawnRadEruption @ 0x006FD800 through FireAt (`0x006FF5EE`). Retail
/// sets `IsRadEruption=no`; this map layer turns it on and makes the weapon
/// an ordinary attack, not AreaFire's own-cell shot.
#[test]
#[ignore = "slow; CI runs it"]
fn an_eruption_shot_creates_eight_kind2_beams_around_the_firer() {
    let Some(patched) = eruption_rules() else {
        return;
    };
    let rules = &patched.rules;
    let weapon = rules.weapon("RadEruptionWeapon").unwrap();
    assert!(weapon.is_rad_eruption && !weapon.is_rad_beam);
    let warhead = rules.warhead(weapon.warhead.as_deref().unwrap()).unwrap();
    assert_eq!(warhead.cell_spread_f64, 10.0);

    let mut sim = crate::sim::arena_fixture::rival_arena(rules, 0xC29D_E500);
    sim.fog = FogState::new(32, 32);
    let owner = sim.interner.intern("Americans");
    sim.session.set_current_house_for_test(Some(owner));
    intern_rule_type_ids(&mut sim.interner, rules);
    sim.resolve_type_handles(rules);
    let source = sim
        .spawn_object("DESO", "Americans", 16, 16, 64, rules)
        .unwrap();
    let target = sim
        .spawn_object("MTNK", "Russians", 18, 16, 192, rules)
        .unwrap();
    sim.fog.mark_visible_for_owner(owner, 18, 16);
    assert!(sim.apply_command(
        "Americans",
        &Command::Attack {
            attacker_id: source,
            target_id: target
        },
        Some(rules),
    ));
    sim.lifecycle_outputs.clear_for_test();
    let grid = path_grid_snapshot(&sim.map.path_grid).unwrap();
    for _ in 0..32 {
        sim.advance_tick(&[], Some(rules), Some(&grid), None, 67);
        if !sim
            .fire_events
            .iter()
            .any(|shot| shot.attacker_id == source)
        {
            continue;
        }
        let from = super::world_fire::object_get_coords(
            &sim.substrate.entities,
            &sim.substrate.voxel_anims,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            source,
        )
        .unwrap();
        let births: Vec<_> = sim
            .lifecycle_outputs
            .iter()
            .filter_map(|output| match output {
                LifecycleOutput::RadiationBeamCreated(birth) => Some(*birth),
                _ => None,
            })
            .collect();
        assert_eq!(births.len(), 8);
        for birth in &births {
            assert!(birth.eruption);
            assert_eq!(
                (birth.from, birth.z_adjust, birth.color),
                (from, 0, [0, 255, 0])
            );
        }
        return;
    }
    panic!("the eruption DESO did not fire within 32 ticks");
}

/// Ares TechnoClass_FireRadBeam1/2 (Ares.dll 10056010/10056080, hooks
/// 0x6FD64A/0x6FD79C): GetFLH takes FireAt's weapon index, and Beam.Color,
/// Beam.Duration and Beam.Amplitude replace the stock colour, 15 and 40;
/// Beam.IsHouseColor keeps the firer House's colour.
#[test]
fn ares_beam_keys_and_weapon_index_shape_the_copied_beam() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(
            "[InfantryTypes]\n0=BEAMER\n1=MARK\n[BEAMER]\nPrimary=TINT\nSecondary=HOUSE\n\
             [MARK]\n[Radiation]\nRadColor=0,255,0\n\
             [TINT]\nIsRadBeam=yes\nBeam.Color=10,20,30\nBeam.Duration=7\nBeam.Amplitude=12.5\n\
             [HOUSE]\nIsRadBeam=yes\nBeam.IsHouseColor=yes\n",
        ),
        &IniFile::from_str("[BEAMER]\nPrimaryFireFLH=0,0,0\nSecondaryFireFLH=200,0,100\n"),
    )
    .unwrap();
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 7);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let source = sim
        .spawn_object("BEAMER", "Americans", 16, 16, 64, &rules)
        .unwrap();
    let target = sim
        .spawn_object("MARK", "Russians", 20, 16, 0, &rules)
        .unwrap();
    let mut birth = |index: i32, weapon: &str| {
        sim.lifecycle_outputs.clear_for_test();
        super::radiation_beam::create(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            &mut sim.lifecycle_outputs,
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy,
            sim.session.binary_frame(),
            &rules,
            source,
            ProjectileTarget::Entity(target),
            CopiedBeamMode::Radiation,
            Some((index, rules.weapon(weapon).unwrap())),
            None,
        );
        let [LifecycleOutput::RadiationBeamCreated(birth)] = sim.lifecycle_outputs.as_slice()
        else {
            panic!("one copied beam");
        };
        *birth
    };
    let tinted = birth(0, "TINT");
    assert_eq!(tinted.color, [10, 20, 30]);
    assert_eq!(tinted.duration, 7);
    assert_eq!(f64::from_bits(tinted.amplitude.bits()), 12.5);
    assert_eq!(
        tinted.house_color,
        super::radiation_beam::BeamHouseColor::None
    );
    let house = birth(1, "HOUSE");
    assert_eq!((house.duration, house.color), (15, [0, 255, 0]));
    assert_eq!(
        house.house_color,
        super::radiation_beam::BeamHouseColor::House
    );
    assert_ne!(
        house.from,
        birth(0, "HOUSE").from,
        "FireAt's index picks the FLH"
    );
}

/// NPatch bug-fix item 14 (#2944): SpawnRadBeam's GetFLH reads FireAt's
/// weapon index, not the hardcoded primary. Stock keeps index 0.
#[test]
fn npatch_radiation_beam_anchor_reads_the_firing_index() {
    let ini = IniFile::from_str(
        "[VehicleTypes]\n0=SONIC\n\
         [SONIC]\nStrength=300\nPrimary=Ping\nSecondary=LoudPing\n\
         [WeaponTypes]\n0=Ping\n1=LoudPing\n\
         [Ping]\nDamage=0\nRange=1\n\
         [LoudPing]\nDamage=0\nRange=1\n",
    );
    let art = IniFile::from_str("[SONIC]\nPrimaryFireFLH=0,0,0\nSecondaryFireFLH=96,0,0\n");
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
    rules.install_art_data(crate::rules::art_data::ArtRegistry::from_ini(&art));
    rules.set_npatch_fixes_for_test(true);
    let mut sim = Simulation::new();
    crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
    let house = sim.intern("Americans");
    sim.houses_mut_for_test()
        .register(crate::sim::house_state::HouseState::new(
            house, 0, None, true, 1_000, 10,
        ));
    sim.intern_rule_type_ids(&rules);
    sim.resolve_type_handles(&rules);
    let source = sim
        .spawn_object("SONIC", "Americans", 10, 10, 0, &rules)
        .unwrap();
    let weapon = rules.weapon("LoudPing").unwrap();
    super::radiation_beam::create(
        &sim.substrate.entities,
        &sim.interner,
        &sim.terrain_objects,
        &mut sim.lifecycle_outputs,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        sim.session.binary_frame(),
        &rules,
        source,
        ProjectileTarget::Cell { rx: 14, ry: 10 },
        CopiedBeamMode::Radiation,
        Some((1, weapon)),
        None,
    );
    let birth = sim
        .lifecycle_outputs
        .as_slice()
        .iter()
        .find_map(|output| match output {
            LifecycleOutput::RadiationBeamCreated(birth) => Some(birth),
            _ => None,
        })
        .expect("the beam birth");
    let owner = sim.substrate.entities.get(source).unwrap();
    let object = sim.interner.object_type(owner.type_ref(), &rules).unwrap();
    let expected = crate::sim::combat::fire_coord::fire_coordinate(
        &sim.substrate.entities,
        &sim.interner,
        &sim.terrain_objects,
        sim.map.resolved_terrain.as_ref(),
        sim.session.binary_frame(),
        &rules,
        &crate::sim::combat::fire_coord::FireSource::of_entity(owner),
        object,
        1,
        0,
        crate::rules::flh::Flh::default(),
    )
    .coord;
    assert_eq!(birth.from, expected, "the beam anchors at the firing slot");
}
