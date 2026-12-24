//! The Spy Plane (`spy_plane`, `aircraft::spyplane_mission`): its native
//! comparisons against `tools/superweapon_oracle.json` (`spy_plane_launch`,
//! `send_spy_planes`, `spyplane_missions`; `--check` regenerates them), and
//! flights on retail rules through production frames.

use super::chronosphere_tests::{charge_super, click, retail_rules_binding, step, world_with};
use crate::map::playfield::PlayfieldBounds;
use crate::rules::ruleset::RuleSet;
use crate::rules::sound_ini::SoundRegistry;
use crate::sim::combat::TargetKind;
use crate::sim::intern::InternedId;
use crate::sim::mission::{MissionId, MissionType};
use crate::sim::world::{FrameEffects, SimSoundEvent, Simulation};
use serde_json::Value;

const SPY_PLANE: &str = "SpyPlaneSpecial";
const TARGET: (u16, u16) = (40, 40);

pub(super) fn int(value: &Value) -> i32 {
    i32::try_from(value.as_i64().unwrap()).unwrap()
}

/// Retail rules with their `[AudioVisual]` sounds resolved against retail
/// SOUNDMD, as the production rules owner binds them.
fn retail_rules() -> Option<RuleSet> {
    let mut rules = retail_rules_binding(&[])?;
    let (rules_ini, _) = crate::rules::retail_ini_fixture::retail_rules_and_art()?;
    let soundmd = crate::rules::retail_ini_fixture::retail_ini("soundmd.ini")?;
    rules.bind_type_sound_references(&rules_ini, &SoundRegistry::from_ini(&soundmd));
    Some(rules)
}

/// `rules` on a flat 64-cell map whose `Size=` is 32 by 32 with LocalSize
/// 2,4,28,22: the North edge runs along cells whose coordinates sum to 36,
/// the diamond ends at 96, and the target (40, 40) is well inside.
pub(super) fn world(rules: RuleSet) -> (RuleSet, Simulation, InternedId) {
    let (rules, mut sim, americans) = world_with(rules, 64, &[]);
    sim.set_playfield_bounds_for_test(Some(PlayfieldBounds::from_raw_local_size(
        32,
        32,
        [2, 4, 28, 22],
    )));
    sim.set_playfield_size_height_for_test(Some(32));
    sim.fog.set_width_for_test(64);
    sim.fog.set_height_for_test(64);
    (rules, sim, americans)
}

fn spy_planes(sim: &Simulation) -> Vec<u64> {
    sim.substrate
        .entities
        .values()
        .filter(|entity| {
            sim.interner.resolve(entity.type_ref()) == "SPYP" && !entity.death.is_dying()
        })
        .map(|entity| entity.stable_id())
        .collect()
}

/// The camera's sounds: `SpyPlaneCamera=` bound to its SOUNDMD entry, which
/// retail spells `SpyPlaneSnapShot` (`VocClass::FindIndex` ignores case).
fn camera_sounds(rules: &RuleSet, sim: &Simulation) -> usize {
    sim.sound_events
        .iter()
        .filter(|event| {
            matches!(event, SimSoundEvent::VocAt { sound_id, .. }
                if sound_id.name_in(rules).eq_ignore_ascii_case("SpyPlaneSnapshot"))
        })
        .count()
}

/// A real launch reaches its first camera before Foot's next sight refresh.
/// RevealArea visits the center before its neighbors; the camera's final
/// Map567DA0 call (4156D1) must then store the fully open ground frame there.
#[test]
fn retail_spy_plane_camera_finishes_its_ground_edge_frames() {
    let Some(rules) = retail_rules() else {
        return;
    };
    let (rules, mut sim, americans) = world(rules);
    sim.session.set_current_house_for_test(Some(americans));
    charge_super(&mut sim, americans, SPY_PLANE);
    click(&mut sim, &rules, americans, SPY_PLANE, TARGET);
    let [plane] = spy_planes(&sim)[..] else {
        panic!("one stock Spy Plane");
    };

    for _ in 0..3000 {
        sim.sound_events.clear_for_test();
        step(&mut sim, &rules);
        if camera_sounds(&rules, &sim) == 0 {
            continue;
        }
        let source = sim.fog.source_sight(plane, americans).unwrap();
        assert!(source.latched, "the first camera survives this Foot visit");
        assert_eq!(source.radius, 6, "stock camera Damage, not SPYP Sight=0");
        let center = crate::sim::vision::sight_border_cells(source.origin, 9, 0)[0];
        let cells = crate::map::resolved_terrain::NativeCellQuery::canonical(
            sim.map.resolved_terrain.as_ref().unwrap(),
        );
        assert_eq!(
            sim.fog
                .map_cell_edge_frame(americans, center, false, Some(&cells)),
            -1,
            "all eight neighbors opened during this camera"
        );
        assert_eq!(
            sim.fog.by_owner_mut_for_test()[&americans]
                .map_cell_edge_cache_for_test(center)
                .0[0],
            -1,
            "4156D1 must replace the center's early RevealArea edge frame"
        );
        return;
    }
    panic!("the stock Spy Plane never took a camera snapshot");
}

/// An enemy camera runs its border on the current client's map even though
/// RevealArea refuses that enemy's sight. Capture's UpdateReveal70187B has
/// no border suffix, so it supplies fresh ground with an early center frame.
#[test]
fn retail_enemy_spy_plane_refreshes_existing_player_ground_without_revealing() {
    let Some(rules) = retail_rules() else {
        return;
    };
    let (rules, mut sim, player) = world(rules);
    sim.session.set_current_house_for_test(Some(player));
    let computer = sim.interner.get("Russians").unwrap();
    sim.houses
        .get_mut(&computer)
        .unwrap()
        .set_enemy_house_for_test(Some(player));
    sim.houses
        .get_mut(&player)
        .unwrap()
        .set_base_center_for_test(Some(TARGET));
    charge_super(&mut sim, computer, SPY_PLANE);
    super::ai_fire::try_fire(
        &mut sim,
        &rules,
        computer,
        None,
        &mut FrameEffects::default(),
    );
    let [plane] = spy_planes(&sim)[..] else {
        panic!("one computer Spy Plane");
    };

    let mut center = None;
    for _ in 0..3000 {
        sim.sound_events.clear_for_test();
        step(&mut sim, &rules);
        // Leave time for the next 16-frame camera before Logic's periodic
        // 120-frame edge sweep can repair the newly captured tank's border.
        if camera_sounds(&rules, &sim) > 0 && sim.session.binary_frame() % 120 < 95 {
            let source = sim.fog.source_sight(plane, player).unwrap();
            assert_eq!(source.radius, 6);
            assert!(sim.fog.sight_admission(plane, player).is_none());
            center = Some(crate::sim::vision::sight_border_cells(source.origin, 9, 0)[0]);
            break;
        }
    }
    let center = center.expect("an Approach camera before the periodic sweep");
    assert!(!sim.fog.is_cell_revealed(player, center.0, center.1));
    let tank = sim
        .spawn_object("MTNK", "Russians", center.0, center.1, 0, &rules)
        .expect("a ground tank below the plane");
    sim.change_owner_with_rules(tank, player, &rules, None, &mut FrameEffects::default());
    assert!(sim.fog.is_cell_revealed(player, center.0, center.1));
    assert_eq!(
        sim.fog.by_owner_mut_for_test()[&player]
            .map_cell_edge_cache_for_test(center)
            .0[0],
        -2,
        "capture reveals the center before its neighbors"
    );

    for _ in 0..20 {
        sim.sound_events.clear_for_test();
        step(&mut sim, &rules);
        if camera_sounds(&rules, &sim) > 0 {
            assert!(sim.fog.sight_admission(plane, player).is_none());
            assert_eq!(
                sim.fog.by_owner_mut_for_test()[&player]
                    .map_cell_edge_cache_for_test(center)
                    .0[0],
                -1,
                "the enemy camera refreshes existing player ground frames"
            );
            assert!(!sim.fog.is_cell_revealed(player, TARGET.0, TARGET.1));
            return;
        }
    }
    panic!("the next Approach camera must run at the stock 16-frame interval");
}

/// The player's Spy Plane on retail rules, from the click through
/// production frames. AllyParaDrop authors one entry, so one SPYP enters at
/// the Americans' North edge (its cells sum to 36 on this map) in
/// Mission_SpyplaneApproach with the clicked cell as its Target. Within its
/// camera weapon's 20 cells it photographs (`SpyPlaneSnapshot`, `Damage=6`
/// cells of shroud), within three cells it turns to Overfly, and it flies on
/// straight, photographing without the sound, until it leaves the map's
/// `Size=` diamond, where it is removed. It never fires the camera weapon.
/// The Super recharges.
#[test]
fn retail_spy_plane_photographs_the_target_and_leaves() {
    let Some(rules) = retail_rules() else {
        return;
    };
    let (rules, mut sim, americans) = world(rules);
    let sw_type = charge_super(&mut sim, americans, SPY_PLANE);
    assert!(!sim.fog.is_cell_revealed(americans, TARGET.0, TARGET.1));

    click(&mut sim, &rules, americans, SPY_PLANE, TARGET);

    assert!(!sim.super_weapons[&americans][&sw_type].is_ready);
    let [plane] = spy_planes(&sim)[..] else {
        panic!("one plane");
    };
    let entity = sim.substrate.entities.get(plane).unwrap();
    assert_eq!(entity.owner(), americans);
    assert!(entity.is_mission_only());
    assert_eq!(
        entity.mission.current(),
        MissionId::from_known(MissionType::SpyplaneApproach)
    );
    assert_eq!(
        entity.attack_target.target(),
        Some(TargetKind::Cell(TARGET.0, TARGET.1))
    );
    assert_eq!(entity.position.rx() + entity.position.ry(), 36);

    let revealed = |sim: &Simulation| {
        (0..64u16)
            .flat_map(|x| (0..64u16).map(move |y| (x, y)))
            .filter(|&(x, y)| sim.fog.is_cell_revealed(americans, x, y))
            .count()
    };
    let mut frames = 0;
    let mut snapshots = 0;
    let mut overfly = None;
    let mut saw_body_counter_advance = false;
    while sim.substrate.entities.contains(plane) {
        sim.sound_events.clear_for_test();
        step(&mut sim, &rules);
        frames += 1;
        snapshots += camera_sounds(&rules, &sim);
        let current = sim.substrate.entities.get(plane).map(|entity| {
            saw_body_counter_advance |= sim
                .substrate
                .entities
                .body_frame_counter(plane)
                .is_some_and(|c| c.get() != 0);
            entity.mission.current()
        });
        if overfly.is_none() && current == Some(MissionId::from_known(MissionType::SpyplaneOverfly))
        {
            overfly = Some(revealed(&sim));
        }
        assert!(sim.projectiles.is_empty(), "the camera never fires");
        assert!(frames < 3000, "the plane never left");
    }
    let at_overfly = overfly.expect("no Overfly");
    assert!(
        saw_body_counter_advance,
        "Aircraft414DA3 reaches Foot4DA886: the flying SPYP body counter must advance"
    );
    assert!(snapshots > 0, "no snapshot");
    assert!(sim.fog.is_cell_revealed(americans, TARGET.0, TARGET.1));
    // Overfly photographs on past the target, silently.
    assert!(revealed(&sim) > at_overfly);
    assert!(!sim.fog.is_cell_revealed(americans, 60, 5));
}

/// The Super Weapons option off (`0x00A8B263`) withholds only the
/// `DisableableFromShell=` types, which retail's Spy Plane is not, through
/// the production frames: both houses' radars grant it at the first frame
/// while the silo grants nothing, its charge runs out in the frame's Super
/// pass, and the click flies the plane.
#[test]
fn retail_spy_plane_flies_with_super_weapons_off() {
    let Some(rules) = retail_rules() else {
        return;
    };
    let (rules, mut sim, americans) = world(rules);
    let russians: InternedId = sim.interner.intern("Russians");
    sim.session.game_options_mut_for_test().super_weapons = false;
    for (kind, owner, at) in [
        // Native Grant pauses a fresh Super in low power even when its
        // type is not IsPowered. This option test supplies working power.
        ("NANRCT", "Americans", (20, 24)),
        ("NARADR", "Americans", (24, 24)),
        ("NAMISL", "Americans", (28, 24)),
        ("NANRCT", "Russians", (20, 32)),
        ("NARADR", "Russians", (24, 32)),
    ] {
        sim.spawn_object_at_height(kind, owner, at.0, at.1, 0, 0, &rules)
            .unwrap_or_else(|| panic!("{kind} stands"));
    }
    let spy_plane = sim.interner.intern(SPY_PLANE);
    let nuke = sim.interner.intern("NukeSpecial");
    let granted = |sim: &Simulation, owner: InternedId, sw_type: InternedId| {
        sim.super_weapons
            .get(&owner)
            .and_then(|supers| supers.get(&sw_type))
            .is_some_and(|instance| instance.is_active)
    };

    step(&mut sim, &rules);
    assert!(!sim.power_states[&americans].is_low_power());
    assert!(!sim.power_states[&russians].is_low_power());
    assert!(granted(&sim, americans, spy_plane));
    assert!(granted(&sim, russians, spy_plane));
    assert!(!granted(&sim, americans, nuke));

    let instance = sim
        .super_weapons
        .map_mut_for_test()
        .get_mut(&americans)
        .and_then(|supers| supers.get_mut(&spy_plane))
        .unwrap();
    instance.charge_start_tick -= instance.charge_duration;
    step(&mut sim, &rules);
    assert!(sim.super_weapons[&americans][&spy_plane].is_ready);

    click(&mut sim, &rules, americans, SPY_PLANE, TARGET);
    assert!(!sim.super_weapons[&americans][&spy_plane].is_ready);
    assert_eq!(spy_planes(&sim).len(), 1);
}

/// The computer's Spy Plane on retail rules, through AI_TryFireSW's
/// GroundRallyPoint arm (`0x00509CD0`): its enemy's base cell is passable,
/// so the plane's Target is two cells past it on both axes.
#[test]
fn retail_computer_sends_its_spy_plane_past_the_enemy_base() {
    let Some(rules) = retail_rules() else {
        return;
    };
    let (rules, mut sim, americans) = world(rules);
    let russians: InternedId = sim.interner.intern("Russians");
    sim.houses
        .get_mut(&russians)
        .unwrap()
        .set_enemy_house_for_test(Some(americans));
    sim.houses
        .get_mut(&americans)
        .unwrap()
        .set_base_center_for_test(Some(TARGET));
    let sw_type = charge_super(&mut sim, russians, SPY_PLANE);

    super::ai_fire::try_fire(
        &mut sim,
        &rules,
        russians,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    );

    assert!(!sim.super_weapons[&russians][&sw_type].is_ready);
    let [plane] = spy_planes(&sim)[..] else {
        panic!("one plane");
    };
    let entity = sim.substrate.entities.get(plane).unwrap();
    assert_eq!(entity.owner(), russians);
    assert_eq!(
        entity.attack_target.target(),
        Some(TargetKind::Cell(TARGET.0 + 2, TARGET.1 + 2))
    );
}
