//! The Iron Curtain (`iron_curtain`): its native comparisons against
//! `tools/superweapon_oracle.json` (`iron_curtain_launch`,
//! `curtain_overrides`; `--check` regenerates them), and the launch's
//! consequences through the production receivers and frames.

use super::{OBSERVED, Observed, launch};
use crate::map::bridge_facts::BRIDGE_FLAG_STRUCTURAL;
use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
use crate::sim::combat::RAD_NO_ATTACKER;
use crate::sim::intern::InternedId;
use crate::sim::superweapon::chronosphere_tests::{charge_super, place, world_with};
use crate::sim::superweapon::invulnerability::InvulnKind;
use crate::sim::world::{SimSoundEvent, Simulation};
const IRON_CURTAIN: &str = "IronCurtainSpecial";

/// The keys the launch and its overrides read, with an Iron Curtain, a Foot
/// (MTNK), a Teleport Foot the warp latch can hold (CMIN), an Organic Foot
/// (DLPH, on land), a Terror Drone (DRON), an infantryman (E1) and a 1x1
/// building (GAPILL). `C4Warhead=Super` has retail's `InfDeath=2`, so a
/// curtained infantryman dies into a corpse.
const RULES: &str = "\
[General]\nIronCurtainInvokeAnim=IRONBLST\n\
[CombatDamage]\nC4Warhead=Super\nIronCurtainDuration=750\n\
[InfantryTypes]\n0=E1\n\
[VehicleTypes]\n0=MTNK\n1=CMIN\n2=DLPH\n3=DRON\n\
[AircraftTypes]\n[BuildingTypes]\n0=GAPILL\n\
[SuperWeaponTypes]\n0=IronCurtainSpecial\n\
[IronCurtainSpecial]\nType=IronCurtain\nRechargeTime=5\n\
[E1]\nStrength=125\nArmor=none\nSpeed=4\n\
[MTNK]\nStrength=300\nArmor=heavy\nSpeed=6\n\
Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\
[CMIN]\nStrength=1000\nArmor=heavy\nSpeed=6\n\
Locomotor={4A582747-9839-11d1-B709-00A024DDAFD1}\n\
[DLPH]\nStrength=200\nArmor=light\nSpeed=8\nOrganic=yes\n\
Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\
[DRON]\nPrimary=DroneJump\nStrength=100\nArmor=special_1\nSpeed=10\n\
Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\
[DroneJump]\nDamage=50\nROF=60\nRange=1.83\nProjectile=Invisible\nWarhead=Parasite\n\
[Invisible]\nInviso=yes\n\
[GAPILL]\nStrength=400\nArmor=concrete\n\
[Warheads]\n0=Super\n1=Parasite\n\
[Super]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\nInfDeath=2\n\
[Parasite]\nVerses=100%,100%,100%,100%,100%,100%,0%,0%,0%,0%,0%\nParasite=yes\n";

/// [`RULES`] with `extra` merged over it and the invoke anim bound (12
/// frames, its retail `Report=`).
fn rules(extra: &str) -> RuleSet {
    let mut ini = IniFile::from_str(RULES);
    ini.merge(&IniFile::from_str(extra));
    let mut rules = RuleSet::from_ini(&ini).expect("iron curtain fixture rules");
    let mut art = crate::rules::art_data::ArtRegistry::from_ini(&IniFile::from_str(
        "[IRONBLST]\nRate=450\nTranslucent=yes\n",
    ));
    art.bind_anim_frame_count_for_test("IRONBLST", 12);
    art.set_anim_sounds_for_test("IRONBLST", Some("IronCurtainBlast"), None);
    rules.replace_art_registry_for_test(art);
    rules
}

/// TAction109 at waypoint `waypoint`, with its notes applied right after the
/// call, as the action's arm applies them.
fn fire_at_waypoint(sim: &mut Simulation, rules: &RuleSet, waypoint: i32) -> bool {
    let fired = sim.trigger_iron_curtain_at_waypoint(rules, waypoint);
    sim.apply_call_follow_ups_for_test(rules);
    fired
}

/// Execute1096E3769..6E37DA uses ABD490[0..9], not Launch's B0C038
/// ordering, and never selects +E8 or skips +27C. Alias input proves its
/// Cell GetCoords uses the receiver's canonical coordinate before +5.
#[test]
fn waypoint_curtain_uses_ground_spread_order_including_warped_foot() {
    for waypoint_cell in [(40, 40), (552, 39)] {
        let (rules, mut sim, _) = world_with(rules(""), 64, &[((40, 40), 2)]);
        let terrain = sim.map.resolved_terrain.as_mut().unwrap();
        let index = terrain.index(40, 40).unwrap();
        terrain.cells_mut_for_test()[index].bridge_facts.raw_flags = BRIDGE_FLAG_STRUCTURAL;
        let offsets = [
            (0, 0),
            (1, -1),
            (0, -1),
            (-1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ];
        let mut ordered = Vec::new();
        for &(dx, dy) in &offsets {
            let centre = dx == 0 && dy == 0;
            let id = place(
                &mut sim,
                &rules,
                if centre { "CMIN" } else { "MTNK" },
                ((40 + dx) as u16, (40 + dy) as u16),
                if centre { 2 } else { 0 },
                false,
                centre,
            );
            ordered.push(id);
        }
        let bridge = place(&mut sim, &rules, "MTNK", (40, 40), 2, true, false);
        sim.session
            .install_waypoints(&std::collections::HashMap::from([(
                1,
                crate::map::waypoints::Waypoint {
                    index: 1,
                    rx: waypoint_cell.0,
                    ry: waypoint_cell.1,
                },
            )]));
        sim.sound_events.clear_for_test();
        OBSERVED.set(Some(Vec::new()));
        assert!(fire_at_waypoint(&mut sim, &rules, 1));
        let called: Vec<_> = OBSERVED
            .take()
            .unwrap()
            .into_iter()
            .filter_map(|event| match event {
                Observed::Curtain(_, id) => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(called, ordered);
        for &id in &ordered {
            assert_eq!(curtain(&sim, id).unwrap().1, 750);
        }
        assert!(curtain(&sim, bridge).is_none());
        assert!(sim.entities().get(ordered[0]).unwrap().chrono_warp_latch());
        let anim = sim.substrate.anims.iter().next().unwrap().1;
        assert_eq!(
            [
                anim.world_coord().x,
                anim.world_coord().y,
                anim.world_coord().z
            ],
            [10368, 10368, 213]
        );
        assert_eq!((anim.draw_flags(), anim.z_adjust()), (0x600, 0));
        assert!(!sim.sound_events.iter().any(|event| matches!(
            event,
            SimSoundEvent::SuperWeaponLaunched { .. } | SimSoundEvent::RadarEvent { .. }
        )));
        let saved = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "Waypoint IC", 0);
        let restored = crate::sim::snapshot::GameSnapshot::load(&saved)
            .unwrap()
            .sim;
        for id in ordered {
            assert_eq!(curtain(&restored, id), curtain(&sim, id));
        }
    }
}

/// A saved slope byte past the 21-record table reads Z 0 at the waypoint, as
/// every cell looked up by coordinate does, instead of stopping the game.
#[test]
fn waypoint_curtain_on_a_slope_past_the_table_plays_at_ground_zero() {
    let (rules, mut sim, _) = world_with(rules(""), 64, &[]);
    let terrain = sim.map.resolved_terrain.as_mut().unwrap();
    let index = terrain.index(40, 40).unwrap();
    terrain.cells_mut_for_test()[index].slope_type = 21;
    sim.session
        .install_waypoints(&std::collections::HashMap::from([(
            1,
            crate::map::waypoints::Waypoint {
                index: 1,
                rx: 40,
                ry: 40,
            },
        )]));
    assert!(fire_at_waypoint(&mut sim, &rules, 1));
    let anim = sim.substrate.anims.iter().next().unwrap().1;
    let coord = anim.world_coord();
    assert_eq!([coord.x, coord.y, coord.z], [10368, 10368, 5]);
}

#[test]
fn waypoint_curtain_calls_existing_infantry_and_organic_receivers_with_null_house() {
    let (rules, mut sim, _) = world_with(rules(""), 64, &[]);
    let infantry = place(&mut sim, &rules, "E1", (40, 40), 0, false, false);
    let organic = place(&mut sim, &rules, "DLPH", (41, 40), 0, false, false);
    let building = place(&mut sim, &rules, "GAPILL", (39, 40), 0, false, false);
    sim.session
        .install_waypoints(&std::collections::HashMap::from([(
            1,
            crate::map::waypoints::Waypoint {
                index: 1,
                rx: 40,
                ry: 40,
            },
        )]));
    OBSERVED.set(Some(Vec::new()));
    assert!(fire_at_waypoint(&mut sim, &rules, 1));
    let damage: Vec<_> = OBSERVED
        .take()
        .unwrap()
        .into_iter()
        .filter_map(|event| match event {
            Observed::ReceiveDamage(event) => Some(event),
            _ => None,
        })
        .collect();
    assert_eq!(damage.len(), 2);
    for (event, id, strength, ignore_defenses) in [
        (&damage[0], infantry, 125, true),
        (&damage[1], organic, 200, false),
    ] {
        assert_eq!(event.target_id, id);
        assert_eq!(event.damage, strength);
        assert_eq!(event.attacker_id, RAD_NO_ATTACKER);
        assert_eq!(event.source_house, None);
        assert_eq!(event.receiver_flags.ignore_defenses, ignore_defenses);
        let entity = sim.entities().get(id).unwrap();
        assert_eq!(entity.health.current(), 0);
        assert!(entity.invulnerability.is_none());
    }
    // The infantryman is a corpse that keeps IsAlive; the dolphin's VERA-only
    // SHP death carries the dying mark.
    let corpse = sim.entities().get(infantry).unwrap();
    assert!(corpse.lifecycle.object_alive() && !corpse.death.is_dying());
    assert!(sim.entities().get(organic).unwrap().death.is_dying());
    assert_eq!(curtain(&sim, building).unwrap().1, 750);
}

/// The curtain's (start, duration, kind) on `id`.
fn curtain(sim: &Simulation, id: u64) -> Option<(i32, i32, InvulnKind)> {
    sim.substrate
        .entities
        .get(id)
        .and_then(|entity| entity.invulnerability.as_ref())
        .map(|state| {
            (
                state.timer().start_frame(),
                state.timer().duration(),
                state.kind(),
            )
        })
}

/// `SuperClass::Launch 0x006CCF09`: the invoke animation is a real
/// `AnimClass`, so its art `Report=` plays from `AnimClass::Start` (retail
/// `[IRONBLST] Report=IronCurtainBlast`, which no separate launch cue
/// carries).
#[test]
fn the_invoke_anim_plays_its_report() {
    let (rules, mut sim, owner) = world_with(rules(""), 64, &[]);
    let sw_type = charge_super(&mut sim, owner, IRON_CURTAIN);
    assert!(launch(
        &mut sim,
        &rules,
        owner,
        10,
        10,
        sw_type,
        &mut crate::sim::world::FrameEffects::default()
    ));
    assert!(sim.sound_events.iter().any(|event| matches!(
        event,
        SimSoundEvent::AnimationStarted { sound_id, .. }
            if sound_id.name_in(&rules).eq_ignore_ascii_case("IronCurtainBlast")
    )));
}

/// `InfantryClass::IronCurtain @ 0x00522632` kills through `ReceiveDamage`
/// (`+0x16C`, `C4Warhead=`), so the death reaches `Death_Announcement`
/// (`+0x3B8`): each human-owned kill publishes the radar type-7 request
/// (`0x004D98FE`) whose client-side 8-cell dedupe limits "Unit lost". The
/// tank beside them is curtained.
///
/// The launch's line (`0x006CCF21`) and radar event (`0x006CCF2F`) come
/// before the walk (`0x006CCF39`), so before its kills' "Unit lost" lines:
/// the critical `EVA_IronCurtainActivated` reaches VoxClass first.
#[test]
fn curtained_infantry_die_and_announce_each_loss() {
    let (rules, mut sim, owner) = world_with(rules(""), 64, &[]);
    let spawn = |sim: &mut Simulation, kind: &str, at: u16| {
        sim.spawn_object_at_height(kind, "Americans", at, at, 0, 0, &rules)
            .unwrap()
    };
    let first = spawn(&mut sim, "E1", 10);
    let second = spawn(&mut sim, "E1", 11);
    let tank = spawn(&mut sim, "MTNK", 9);
    let sw_type = charge_super(&mut sim, owner, IRON_CURTAIN);
    sim.sound_events.clear_for_test();
    assert!(launch(
        &mut sim,
        &rules,
        owner,
        10,
        10,
        sw_type,
        &mut crate::sim::world::FrameEffects::default()
    ));

    let lost: Vec<InternedId> = sim
        .sound_events
        .iter()
        .filter_map(|event| match event {
            SimSoundEvent::UnitLost { owner, .. } => Some(*owner),
            _ => None,
        })
        .collect();
    assert_eq!(lost, vec![owner, owner]);
    let position = |wanted: fn(&SimSoundEvent) -> bool| {
        sim.sound_events
            .iter()
            .position(wanted)
            .expect("the event was pushed")
    };
    let launched = position(|event| matches!(event, SimSoundEvent::SuperWeaponLaunched { .. }));
    let radar = position(|event| matches!(event, SimSoundEvent::RadarEvent { .. }));
    let first_loss = position(|event| matches!(event, SimSoundEvent::UnitLost { .. }));
    assert!(launched < radar && radar < first_loss);
    for id in [first, second] {
        let infantry = sim.substrate.entities.get(id).unwrap();
        assert!(infantry.lifecycle.object_alive() && infantry.health.current() == 0);
        assert!(infantry.invulnerability.is_none());
    }
    assert!(!sim.substrate.entities.get(tank).unwrap().death.is_dying());
    assert!(curtain(&sim, tank).is_some());
}

/// Phobos `IronCurtain.EffectOnOrganics`: the retail default kills an
/// infantryman and an Organic Foot with the curtain's kill warhead;
/// `invulnerable` curtains both; `ignore` leaves both untouched.
#[cfg(feature = "phobos")]
#[test]
fn iron_curtain_effect_on_organics_selects_kill_invulnerable_or_ignore() {
    for (effect, behaviour) in [
        ("", "kill"),
        ("invulnerable", "invulnerable"),
        ("ignore", "ignore"),
    ] {
        let extra = if effect.is_empty() {
            String::new()
        } else {
            format!("[CombatDamage]\nIronCurtain.EffectOnOrganics={effect}\n")
        };
        let (rules, mut sim, owner) = world_with(rules(&extra), 64, &[]);
        let spawn = |sim: &mut Simulation, kind: &str, x: u16| {
            sim.spawn_object_at_height(kind, "Americans", x, 10, 0, 0, &rules)
                .unwrap()
        };
        let infantry = spawn(&mut sim, "E1", 10);
        let dolphin = spawn(&mut sim, "DLPH", 11);
        let sw_type = charge_super(&mut sim, owner, IRON_CURTAIN);
        assert!(launch(
            &mut sim,
            &rules,
            owner,
            10,
            10,
            sw_type,
            &mut crate::sim::world::FrameEffects::default()
        ));
        for id in [infantry, dolphin] {
            let entity = sim.substrate.entities.get(id).unwrap();
            match behaviour {
                "kill" => {
                    assert_eq!(entity.health.current(), 0, "{effect}: killed");
                    assert!(entity.invulnerability.is_none(), "{effect}: not curtained");
                }
                "invulnerable" => {
                    assert!(entity.health.current() > 0, "{effect}: survived");
                    assert!(entity.invulnerability.is_some(), "{effect}: curtained");
                }
                _ => {
                    assert!(entity.health.current() > 0, "ignore: survived");
                    assert!(entity.invulnerability.is_none(), "ignore: untouched");
                }
            }
        }
    }
}
