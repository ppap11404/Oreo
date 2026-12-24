//! Integration tests for turret rotation + fire decision parity.
//!
//! Verifies the FacingClass-driven combat behavior end-to-end through
//! `Simulation::advance_tick`, covering 1-tick acquisition latency,
//! mid-rotation retarget and slow vs fast ROT alignment timing, with each
//! turret turning and firing in its own LogicClass visit.

use std::collections::BTreeMap;

use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::TargetKind;
use crate::sim::game_entity::GameEntity;
use crate::sim::intern::InternedId;
use crate::sim::movement::FacingClass;
use crate::sim::movement::turret::{body_facing_to_turret, facing_update};
use crate::sim::power_system::PowerState;
use crate::sim::world::Simulation;
use crate::sim::world::path_grid_snapshot;
use crate::sim::world::rebuild_logic_membership;

/// Unit736F78..736FAC re-aims a turret on FACING before Facing_Update,
/// including when +6AF blocks that later routine's ordinary aiming arm.
/// A retail IFV's homing projectile bypasses the ROTATING refusal.
#[test]
fn retail_ifv_retargets_its_turret_during_an_unfinished_turn() {
    use crate::sim::command::{Command, CommandEnvelope};
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = &retail.rules;
    let mut sim = crate::sim::arena_fixture::rival_arena(rules, 0x736f78);
    sim.session.game_options_mut_for_test().short_game = false;
    let ifv = sim
        .spawn_object("FV", "Americans", 12, 12, 0, rules)
        .unwrap();
    let first = sim
        .spawn_object("MTNK", "Russians", 15, 12, 0, rules)
        .unwrap();
    let second = sim
        .spawn_object("MTNK", "Russians", 9, 12, 0, rules)
        .unwrap();
    let owner = sim.substrate.entities.get(ifv).unwrap().owner();
    sim.refresh_object_sight(
        ifv,
        rules,
        0,
        &mut crate::sim::world::FrameEffects::default(),
    );
    let actor = sim.substrate.entities.get(ifv).unwrap();
    let obj = rules.object("FV").unwrap();
    let weapon = super::combat_weapon::current_weapon(
        actor,
        obj,
        &sim.substrate.entities,
        rules,
        &sim.interner,
    )
    .unwrap();
    let projectile = weapon
        .projectile
        .as_deref()
        .and_then(|id| rules.projectile(id))
        .unwrap();
    assert!(projectile.rot > 0, "the real selected IFV weapon is homing");

    let advance = |sim: &mut Simulation, order: Option<Command>| {
        let orders: Vec<_> = order
            .into_iter()
            .map(|payload| CommandEnvelope::new(owner, sim.session.tick() + 1, payload))
            .collect();
        let grid = path_grid_snapshot(&sim.map.path_grid);
        let output = sim.advance_tick(&orders, Some(rules), grid.as_deref(), None, 67);
        assert!(output.frame_committed, "the ordinary frame advances");
        output
    };
    // Orders execute at the frame tail; the next visit starts the turn.
    advance(
        &mut sim,
        Some(Command::Attack {
            attacker_id: ifv,
            target_id: first,
        }),
    );
    advance(&mut sim, None);
    let actor = sim.substrate.entities.get(ifv).unwrap();
    let first_aim = crate::sim::movement::turret::facing_toward_target(
        actor,
        &TargetKind::Entity(first),
        &sim.substrate.entities,
        &sim.terrain_objects,
        sim.map.resolved_terrain.as_ref(),
    )
    .unwrap();
    assert_eq!(
        actor.barrel_facing.as_ref().unwrap().destination(),
        first_aim
    );
    assert!(
        sim.substrate
            .entities
            .turret_rotation_latch(ifv)
            .unwrap()
            .is_set()
    );
    assert!(
        actor
            .barrel_facing
            .as_ref()
            .unwrap()
            .is_rotating(sim.session.binary_frame())
    );

    advance(
        &mut sim,
        Some(Command::Attack {
            attacker_id: ifv,
            target_id: second,
        }),
    );
    let actor = sim.substrate.entities.get(ifv).unwrap();
    assert_eq!(
        actor.attack_target.target(),
        Some(TargetKind::Entity(second))
    );
    assert!(
        sim.substrate
            .entities
            .turret_rotation_latch(ifv)
            .unwrap()
            .is_set(),
        "retargeting did not clear the live latch"
    );
    assert!(
        actor
            .barrel_facing
            .as_ref()
            .unwrap()
            .is_rotating(sim.session.binary_frame())
    );
    let expected = crate::sim::movement::turret::facing_toward_target(
        actor,
        &TargetKind::Entity(second),
        &sim.substrate.entities,
        &sim.terrain_objects,
        sim.map.resolved_terrain.as_ref(),
    )
    .unwrap();
    assert_ne!(expected, first_aim);
    assert_eq!(
        super::fire_error_world::FireSubject {
            occupancy: &sim.substrate.occupancy,
            entities: &sim.substrate.entities,
            bombs: &sim.bombs,
            voxel_anims: &sim.substrate.voxel_anims,
            interner: &sim.interner,
            terrain_objects: &sim.terrain_objects,
            session: &sim.session,
            alliances: &sim.house_alliances,
            active_wave_links: &sim.active_wave_links,
            houses: &sim.houses,
            terrain: sim.map.resolved_terrain.as_ref(),
            overlays: sim.map.overlay_grid.as_ref(),
            power_states: &sim.power_states,
            rules,
            fog: None,
            firer: actor,
            obj,
            target: Some(TargetKind::Entity(second)),
            weapon_index: 0,
        }
        .fire_error(true),
        super::fire_error::FireError::Facing
    );
    advance(&mut sim, None);
    assert_eq!(
        sim.substrate
            .entities
            .get(ifv)
            .unwrap()
            .barrel_facing
            .as_ref()
            .unwrap()
            .destination(),
        expected,
        "Fire_At_Target re-aims before Facing_Update's latched aiming arm",
    );
}

/// Minimal rules with MTNK at the given ROT byte.
fn rules_with_mtnk_rot(rot: u32) -> RuleSet {
    let ini_str: String = format!(
        "[VehicleTypes]\n0=MTNK\n\n\
[InfantryTypes]\n0=ENGI\n\n\
[BuildingTypes]\n0=GAPILE\n\n\
[AircraftTypes]\n\n\
[MTNK]\nStrength=300\nArmor=heavy\nSpeed=6\nPrimary=105mm\nROT={rot}\nTurret=yes\n\n\
[ENGI]\nStrength=75\nArmor=none\nSpeed=4\n\n\
[GAPILE]\nStrength=300\nArmor=heavy\n\n\
[105mm]\nDamage=65\nROF=50\nRange=6\nWarhead=AP\n\n\
[AP]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,0%,0%\n"
    );
    let ini: IniFile = IniFile::from_str(&ini_str);
    RuleSet::from_ini(&ini).expect("rules_with_mtnk_rot should parse")
}

/// Spawn a turreted attacker at (rx, ry) facing north (0) with the given ROT byte.
fn spawn_turreted(sim: &mut Simulation, stable_id: u64, rx: u16, ry: u16, rot_byte: u8) {
    let mut entity = GameEntity::test_default(stable_id, "MTNK", "Americans", rx, ry);
    entity.barrel_facing = Some(FacingClass::new(body_facing_to_turret(0), rot_byte));
    sim.substrate.entities.insert(entity);
    use_test_interner(sim);
    assert!(matches!(
        sim.reveal(stable_id),
        crate::sim::world::RevealOutcome::Revealed { .. }
    ));
}

/// Spawn a passive target at (rx, ry).
fn spawn_target(sim: &mut Simulation, stable_id: u64, rx: u16, ry: u16) {
    let entity = GameEntity::test_default(stable_id, "GAPILE", "Soviet", rx, ry);
    sim.substrate.entities.insert(entity);
    use_test_interner(sim);
    assert!(matches!(
        sim.reveal(stable_id),
        crate::sim::world::RevealOutcome::Revealed { .. }
    ));
}

/// Replace sim's interner with the thread-local test interner so entity
/// type_ref / owner IDs from `GameEntity::test_default` (which uses
/// `test_intern`) resolve correctly inside sim functions. Bind after entity
/// construction and before Reveal/Unlimbo, which resolves identities now;
/// cloning the interner only after reveal is too late.
fn use_test_interner(sim: &mut Simulation) {
    sim.interner = crate::sim::intern::test_interner();
}

// --- L2 unit_post shadow acceptance tests ---

#[test]
fn unit_authoritative_fire_kills_target_via_advance_tick() {
    // Drive a turreted Unit through acquisition, alignment, repeated fire, and the
    // target's death via advance_tick — exercising the authoritative path end-to-end:
    // shared-body fire + the per-object unit_post facing pass (incl. the retarget after
    // the kill) + the deferred-death batch. A facing/fire break would show as the
    // target never dying or a panic; the per-tick state_hash gate is the stronger net
    // for hash-affecting drift.
    let mut sim = Simulation::new();
    spawn_turreted(&mut sim, 1, 5, 5, 100); // fast ROT — aligns within a frame
    spawn_target(&mut sim, 2, 5, 8); // 3 cells south, in range (Range=6)
    let rules = rules_with_mtnk_rot(100);
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .attack_target
        .set_for_test(Some(TargetKind::Entity(2)));

    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .mark_live_contact_with(2);
    sim.substrate
        .entities
        .get_mut(2)
        .unwrap()
        .mark_live_contact_with(1);
    let start_hp = sim.substrate.entities.get(2).unwrap().health.current();
    let mut fired = false;
    let mut target_gone = false;
    for _ in 0..400 {
        sim.advance_tick(&[], Some(&rules), None, None, 67);
        match sim.substrate.entities.get(2) {
            Some(t) => {
                if t.health.current() < start_hp {
                    fired = true;
                }
            }
            None => {
                target_gone = true;
                break;
            }
        }
    }
    assert!(fired, "the Unit should have fired and damaged the target");
    assert!(
        target_gone,
        "repeated fire should have killed and despawned the target"
    );
    let survivor = sim.substrate.entities.get(1).unwrap();
    assert!(survivor.attack_target.target().is_none());
    assert!(!survivor.has_live_contact_with(2));
}

// --- S3 per-object facing-destination tests (read in the P2 window) ---

/// Call `tick_combat_with_fog` directly (mirrors the combat_tests direct-call
/// pattern) so the shot's fire events are observable.
fn run_combat_direct(
    sim: &mut Simulation,
    rules: &RuleSet,
) -> crate::sim::combat::CombatTickResult {
    let live_order = sim.live_object_order_snapshot();
    crate::sim::combat::tick_combat_with_fog(
        &mut sim.substrate.entities,
        &mut sim.substrate.occupancy,
        rules,
        &mut sim.interner,
        None,
        &BTreeMap::<InternedId, PowerState>::new(),
        None,
        None,
        None,
        None,
        sim.session.tick(),
        67,
        sim.session.binary_frame(),
        &live_order,
        None, // radiation state — not under test here
        &mut sim.scenario_rng,
    )
}

#[test]
fn save_load_round_trip_on_kill_tick() {
    // A save taken on the kill tick — where the barrel destination still holds
    // a now-dead target's facing and the hashed mission value reflects the
    // dispatch-time machines — must restore an identical state hash (barrel
    // FacingClass and MissionCom both round-trip via serde; load trusts the
    // serialized values, no post-load re-derive).
    use crate::sim::snapshot::GameSnapshot;
    let mut sim = Simulation::new();
    spawn_turreted(&mut sim, 1, 5, 5, 100);
    spawn_target(&mut sim, 2, 5, 8);
    let rules = rules_with_mtnk_rot(100);
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .attack_target
        .set_for_test(Some(TargetKind::Entity(2)));
    let toward_target = {
        let e = sim.substrate.entities.get(1).unwrap();
        facing_update(
            e,
            &sim.substrate.entities,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &rules,
            &sim.interner,
            sim.session.binary_frame(),
        )
        .turret_destination
        .expect("turreted")
    };
    sim.substrate.entities.get_mut(1).unwrap().barrel_facing =
        Some(FacingClass::new(toward_target, 100));
    sim.substrate
        .entities
        .get_mut(2)
        .unwrap()
        .health
        .set_for_test(10);

    sim.advance_tick(&[], Some(&rules), None, None, 67); // kill tick

    // Native in-scenario load restarts Scenario RNG from Seed0; isolate the
    // kill-tick/turret persistence hash on that same post-load cursor.
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    let hash_before = sim.state_hash();
    let bytes = GameSnapshot::save(&sim, 0, 0, "test_map", 0);
    let mut restored = GameSnapshot::load(&bytes).expect("load").sim;
    rebuild_logic_membership(
        &mut restored.substrate,
        &mut restored.terrain_objects,
        &mut restored.projectiles,
        &mut restored.waves,
        restored.map.smudge_grid.as_ref(),
    ); // the real post-deserialize step
    assert_eq!(
        restored.state_hash(),
        hash_before,
        "kill-tick save/load must restore an identical state hash"
    );
}

// --- M4: the turretless body gate, the latch, the dwell and the widened
//     tolerance (rows 126 GSI-08.14 / 124 GSI-08.04) ---

/// The exact 16-bit facing from cell (5,5) to cell (5,9) that the fire gate
/// computes. `atan2`+`ftol` does not land on a round 0x8000, so offsets in the
/// tolerance tests are taken from this value rather than from a constant.
fn facing_from_5_5_to_5_9() -> u16 {
    crate::sim::movement::turret::facing_toward_lepton(
        5,
        5,
        crate::util::fixed_math::SimFixed::from_num(128),
        crate::util::fixed_math::SimFixed::from_num(128),
        5,
        9,
        crate::util::fixed_math::SimFixed::from_num(128),
        crate::util::fixed_math::SimFixed::from_num(128),
    )
}

/// Rules with an `MTNK` whose 105mm fires a HOMING projectile (`ROT=` non-zero
/// on the `[Projectile]` section) - the input that widens the fire tolerance.
fn rules_with_homing_projectile(projectile_rot: u32) -> RuleSet {
    let ini_str: String = format!(
        "[VehicleTypes]\n0=MTNK\n\n\
[InfantryTypes]\n\n\
[BuildingTypes]\n0=GAPILE\n\n\
[AircraftTypes]\n\n\
[Projectiles]\n0=Homer\n\n\
[MTNK]\nStrength=300\nArmor=heavy\nSpeed=6\nPrimary=105mm\nROT=5\nTurret=yes\n\n\
[GAPILE]\nStrength=300\nArmor=heavy\n\n\
[Homer]\nROT={projectile_rot}\n\n\
[105mm]\nDamage=65\nROF=50\nRange=6\nWarhead=AP\nProjectile=Homer\n\n\
[AP]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,0%,0%\n"
    );
    let ini: IniFile = IniFile::from_str(&ini_str);
    RuleSet::from_ini(&ini).expect("homing fixture should parse")
}

#[test]
fn gsi_08_03_homing_projectile_widens_the_fire_tolerance_to_0x1000() {
    // `0x007412BC`..`0x007412CC`: the tolerance byte is built from the
    // PROJECTILE's `ROT=` (`WeaponType+0xA0` -> `BulletTypeClass+0x2DC`) with
    // `NEG`/`SBB`/`AND 8`/`ADD 8` - 8 when that ROT is zero, 0x10 when it is
    // not - then `MOV CH,BL` shifts it into the high byte. A missile turret
    // therefore shoots up to 1/16 of a turn off-axis.
    fn fires_at_offset(rules: &RuleSet, offset: u16) -> bool {
        let mut sim = Simulation::new();
        spawn_turreted(&mut sim, 1, 5, 5, 5);
        spawn_target(&mut sim, 2, 5, 9); // due south -> 0x8000
        sim.substrate
            .entities
            .get_mut(1)
            .unwrap()
            .attack_target
            .set_for_test(Some(TargetKind::Entity(2)));
        sim.substrate.entities.get_mut(1).unwrap().barrel_facing = Some(FacingClass::new(
            facing_from_5_5_to_5_9().wrapping_add(offset),
            5,
        ));
        !run_combat_direct(&mut sim, rules)
            .consequences
            .fire_events()
            .is_empty()
    }

    let straight = rules_with_homing_projectile(0);
    let homing = rules_with_homing_projectile(30);
    assert!(
        fires_at_offset(&straight, 0x0800),
        "0x0800 itself passes - the native JGE skips the error return"
    );
    assert!(
        !fires_at_offset(&straight, 0x0801),
        "a straight-flying projectile is refused one unit past 0x0800"
    );
    assert!(
        fires_at_offset(&homing, 0x0801),
        "a homing projectile widens the slack"
    );
    assert!(
        fires_at_offset(&homing, 0x1000),
        "all the way to 0x1000 inclusive"
    );
    assert!(!fires_at_offset(&homing, 0x1001), "and no further");
}
