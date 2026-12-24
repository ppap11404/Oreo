//! Rust regression tests for the crew survival owner. Expected draws are
//! replayed on a clone of the Scenario stream in the native order recorded on
//! each producer; they are not native goldens. Mapless fixtures stop Scatter
//! at its FNPC search, after its one `RandomRanged(0, 4)` draw.

use super::*;
use crate::map::entities::EntityCategory;
use crate::rules::ini_parser::IniFile;

use crate::sim::combat::{EntityDamageEvent, RAD_NO_ATTACKER, ReceiverCallFlags};
use crate::sim::house_state::HouseState;
use crate::sim::passenger::PassengerRole;
use crate::sim::rng::SimRng;
use crate::sim::trigger_runtime::attach_object_trigger_tag;
use crate::sim::trigger_runtime::classify_map_triggers;
use crate::sim::trigger_runtime::initialize_trigger_definitions;
use crate::sim::world::intern_rule_type_ids;

const RULES: &str = "\
[General]
AlliedCrew=E1
SovietCrew=E2
ThirdCrew=INIT
Technician=CTECH
Engineer=ENGINEER
AlliedSurvivorDivisor=500
SovietSurvivorDivisor=250
ThirdSurvivorDivisor=750
CrewEscape=50%
RefundPercent=50%
[InfantryTypes]
0=E1
1=E2
2=INIT
3=CTECH
4=ENGINEER
[VehicleTypes]
0=AMCV
1=IFV
2=APC
3=BOOMV
4=GUNV
[AircraftTypes]
[BuildingTypes]
0=GAPOWR
1=GACNST
2=YAPOWR
3=GAREFN
4=GASAND
5=REDLAMP
[Warheads]
0=KILLWH
1=BLASTWH
[E1]
Strength=125
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[E2]
Strength=125
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[INIT]
Strength=100
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[CTECH]
Strength=50
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[ENGINEER]
Strength=75
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[AMCV]
Strength=1000
Cost=3000
Crewed=yes
[IFV]
Strength=200
Cost=600
Crewed=yes
Passengers=1
[APC]
Strength=200
Cost=900
Passengers=5
[BOOMV]
Strength=200
Cost=900
Passengers=2
Explodes=yes
[GUNV]
Strength=200
Cost=600
Passengers=1
Gunner=yes
TurretCount=8
WeaponCount=8
Weapon1=GUNGUN
Weapon3=GUNGUN
Weapon8=SUICIDEBLAST
DeathWeapon=SUICIDEBLAST
[GUNGUN]
Damage=10
Warhead=KILLWH
[SUICIDEBLAST]
Damage=50
Warhead=BLASTWH
Suicide=yes
[BLASTWH]
CellSpread=2
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
[GAPOWR]
Strength=750
Cost=800
Crewed=yes
[GACNST]
Strength=1000
Cost=3000
Crewed=yes
Factory=BuildingType
[YAPOWR]
Strength=750
Cost=600
Crewed=yes
InfantryAbsorb=yes
Passengers=5
[GAREFN]
Strength=900
Cost=2000
Soylent=300
Crewed=yes
[GASAND]
Strength=100
Cost=100
[REDLAMP]
Strength=100
Cost=0
Crewed=yes
[KILLWH]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
";

const ART: &str = "[GAPOWR]\nFoundation=2x2\n[GACNST]\nFoundation=3x3\n\
    [YAPOWR]\nFoundation=2x2\n[GAREFN]\nFoundation=4x3\n\
    [GASAND]\nFoundation=1x1\n[REDLAMP]\nFoundation=1x1\n";

fn rules() -> RuleSet {
    RuleSet::from_ini_with_fixed_art_for_test(&IniFile::from_str(RULES), &IniFile::from_str(ART))
        .expect("crew survival rules")
}

/// Allied, Soviet and Yuri houses, computer and human, plus a Neutral one.
fn sim_with_houses(seed: u64) -> Simulation {
    let mut sim = Simulation::with_seed(seed);
    for (name, side, human) in [
        ("Americans", 0, false),
        ("AlliedHuman", 0, true),
        ("Russians", 1, false),
        ("SovietHuman", 1, true),
        ("YuriCountry", 2, false),
        ("YuriHuman", 2, true),
        ("Neutral", 3, false),
    ] {
        let id = sim.interner.intern(name);
        sim.houses
            .register(HouseState::new(id, side, None, human, 0, 10));
    }
    sim
}

fn spawn(sim: &mut Simulation, rules: &RuleSet, kind: &str, owner: &str, rx: u16, ry: u16) -> u64 {
    sim.spawn_object_at_height(kind, owner, rx, ry, 0, 0, rules)
        .unwrap_or_else(|| panic!("{kind} spawns"))
}

fn new_ids(sim: &Simulation, before: &[u64]) -> Vec<u64> {
    sim.substrate
        .entities
        .keys_sorted()
        .into_iter()
        .filter(|id| !before.contains(id))
        .collect()
}

#[test]
fn nominal_type_does_not_mark_ordinary_infantry_and_marker_changes_hash() {
    let Some(rules) = crate::rules::retail_ini_fixture::retail_unlayered_rules() else {
        return;
    };
    assert!(
        rules.object("CTECH").unwrap().nominal(),
        "physical retail Nominal input"
    );
    let mut sim = sim_with_houses(31);
    let house = sim.interner.intern("Americans");
    let id = spawn(&mut sim, &rules, "CTECH", "Americans", 10, 10);
    assert!(
        !sim.substrate
            .entities
            .get(id)
            .unwrap()
            .is_nominal_survivor()
    );
    let counts = {
        let tracking = sim.houses[&house].tracking();
        (tracking.active_for_test(), tracking.infantry())
    };
    let before = sim.state_hash();
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .mark_nominal_survivor();
    assert_ne!(
        sim.state_hash(),
        before,
        "retained marker affects future admission/name"
    );
    let tracking = sim.houses[&house].tracking();
    assert_eq!(
        (tracking.active_for_test(), tracking.infantry()),
        counts,
        "marking does not retroactively change either counter family"
    );
}

#[test]
fn nominal_survivor_capture_and_snapshot_retain_counter_drift() {
    use crate::sim::snapshot::GameSnapshot;
    let text = RULES.replace("[CTECH]\n", "[CTECH]\nNominal=yes\n");
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(&text),
        &IniFile::from_str(ART),
    )
    .unwrap();
    rules.set_buildup_control_for_test("GAPOWR", [0, 4, 1]);
    let mut sim = sim_with_houses(31);
    let first = sim.interner.intern("Americans");
    let second = sim.interner.intern("Russians");
    let building = spawn(&mut sim, &rules, "GAPOWR", "Americans", 10, 10);
    let before = sim.substrate.entities.keys_sorted();
    assert!(sim.spawn_building_survivor(
        &rules,
        None,
        "CTECH",
        building,
        (10, 10),
        None,
        &mut Default::default()
    ));
    let id = new_ids(&sim, &before)[0];
    sim.change_owner(id, second);
    assert_eq!(sim.houses[&first].tracking().active_for_test().1, -1);
    assert_eq!(sim.houses[&second].tracking().active_for_test().1, 0);
    assert_eq!(sim.houses[&first].tracking().infantry(), 0);
    assert_eq!(sim.houses[&second].tracking().infantry(), 1);

    // The existing decoder resets Scenario RNG; compare the same prior.
    sim.scenario_rng = SimRng::new(0);
    let expected = sim.state_hash();
    let bytes = GameSnapshot::save(&sim, 0, 0, "nominal-survivor", 0);
    let mut restored = GameSnapshot::load(&bytes).unwrap().sim;
    restored.restore_after_snapshot_load().unwrap();
    assert_eq!(restored.state_hash(), expected);
    for candidate in [&mut sim, &mut restored] {
        assert!(
            candidate
                .substrate
                .entities
                .get(id)
                .unwrap()
                .is_nominal_survivor()
        );
        candidate.uninit_with_rules(id, &rules);
        assert_eq!(candidate.houses[&second].tracking().active_for_test().1, -1);
        candidate.flush_pending_delete();
        assert_eq!(candidate.houses[&second].tracking().infantry(), 0);
    }
    assert_eq!(sim.state_hash(), restored.state_hash());
}

fn type_name(sim: &Simulation, id: u64) -> String {
    let entity = sim.substrate.entities.get(id).expect("entity");
    sim.interner.resolve(entity.type_ref()).to_string()
}

/// No survivor owed means no Phase B at all: no roll and no per-cell mark.
#[test]
fn a_building_owing_no_survivor_draws_and_marks_nothing() {
    let rules = rules();
    let mut sim = sim_with_houses(5);
    let neutral = spawn(&mut sim, &rules, "GAPOWR", "Neutral", 10, 10);
    let uncrewed = spawn(&mut sim, &rules, "GASAND", "Americans", 20, 10);
    let allied = spawn(&mut sim, &rules, "GAPOWR", "Americans", 30, 10);
    for (id, no_survivor) in [(neutral, false), (uncrewed, false), (allied, true)] {
        sim.substrate
            .entities
            .get_mut(id)
            .unwrap()
            .building
            .no_survivor
            .set_for_test(no_survivor);
        let before = sim.scenario_rng.state();
        sim.spawn_building_survivors(
            &rules,
            None,
            id,
            |_, cell| panic!("no mark expected at {cell:?}"),
            &mut crate::sim::world::FrameEffects::default(),
        );
        assert_eq!(sim.scenario_rng.state(), before);
    }
}

fn kill(sim: &mut Simulation, rules: &RuleSet, id: u64, flags: ReceiverCallFlags) {
    kill_with(sim, rules, None, id, "KILLWH", flags);
}

fn kill_with(
    sim: &mut Simulation,
    rules: &RuleSet,
    registry: Option<&OverlayTypeRegistry>,
    id: u64,
    warhead: &str,
    flags: ReceiverCallFlags,
) {
    let warhead = sim.interner.intern(warhead);
    let hit =
        EntityDamageEvent::direct_receiver(id, 100_000, 0, RAD_NO_ATTACKER, None, warhead, flags);
    sim.commit_noncombat_aoe_hits(
        rules,
        registry,
        &[hit],
        &mut crate::sim::world::FrameEffects::default(),
    );
}

const ORDINARY: ReceiverCallFlags = ReceiverCallFlags {
    ignore_defenses: false,
    arg6: false,
};

/// The production rules reader and death receiver must use each side's
/// `*Crew=` name, rather than the stock E1/E2/INIT assignment. Reusing the
/// fixture's registered infantry types keeps this test about the binding.
// Ares GetCrew1004C780 reads HouseType SideIndex (+BC), which this fixture's
// undeclared countries leave at -1, and returns the Technician.
#[test]
fn renamed_general_crew_types_spawn_through_the_building_death_receiver() {
    let renamed = RULES
        .replace("AlliedCrew=E1", "AlliedCrew=E2")
        .replace("SovietCrew=E2", "SovietCrew=INIT")
        .replace("ThirdCrew=INIT", "ThirdCrew=E1");
    let rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(&renamed),
        &IniFile::from_str(ART),
    )
    .expect("renamed crew rules");

    for (owner, expected) in [
        ("Americans", "E2"),
        ("Russians", "INIT"),
        ("YuriCountry", "E1"),
    ] {
        let mut spawned = 0;
        for seed in 1..=8 {
            let mut sim = sim_with_houses(seed);
            let plant = spawn(&mut sim, &rules, "GAPOWR", owner, 10, 10);
            let before = sim.substrate.entities.keys_sorted();
            kill(&mut sim, &rules, plant, ORDINARY);
            for id in new_ids(&sim, &before) {
                let crewman = sim.substrate.entities.get(id).unwrap();
                assert_eq!(crewman.category(), EntityCategory::Infantry);
                assert_eq!(type_name(&sim, id), expected, "owner {owner}, seed {seed}");
                spawned += 1;
            }
        }
        assert!(spawned > 0, "no {owner} crew reached the receiver");
    }
}

/// A dying unit's passenger must be able to enter its cell, so these
/// fixtures stand on the flat arena map.
fn sim_on_arena(seed: u64, rules: &RuleSet) -> Simulation {
    let mut sim = sim_with_houses(seed);
    crate::sim::arena_fixture::flat_arena(&mut sim, rules);
    sim
}

/// `InfantryClass::ReceiveDamage`'s result-4 arm
/// (`0x00518093..0x005180E2`): a dying rider whose Transporter (`+0x11C`)
/// is a Unit whose type has `Gunner=yes` (`GetType()->+0x805`) calls that
/// Unit's RemoveGunner (vtable `+0x4D8`, `0x007464E0`), which hands the
/// Temporal back and selects gunner mode 0. The test installs the `+0x11C`
/// relation directly: retail reaches it only in an `OpenTopped=` `Gunner=`
/// Unit, and its only `OpenTopped=` Unit, BFRT, has no `Gunner=`.
#[test]
fn a_dying_gunner_rider_resets_its_transports_weapon_mode() {
    let rules = rules();
    let mut sim = sim_on_arena(0x3838, &rules);
    let transport = spawn(&mut sim, &rules, "GUNV", "Americans", 10, 10);
    let rider = spawn(&mut sim, &rules, "E1", "Americans", 11, 10);
    sim.substrate
        .entities
        .get_mut(transport)
        .unwrap()
        .set_gunner_selection_for_test(3, -1);
    sim.substrate
        .entities
        .get_mut(rider)
        .unwrap()
        .set_passenger_role_for_test(PassengerRole::boarded_for_test(transport, false));
    assert_eq!(
        sim.substrate
            .entities
            .get(transport)
            .unwrap()
            .current_weapon_number(),
        3
    );
    kill(&mut sim, &rules, rider, ORDINARY);
    assert_eq!(
        sim.substrate
            .entities
            .get(transport)
            .unwrap()
            .current_weapon_number(),
        0,
        "the dying gunner's transport returns to mode 0"
    );
}

/// `TechnoClass::Select @ 0x006FBFA0`: the object's Tag hears event 33
/// (`0x006FBFE4`) before VoiceSelect (`0x006FC018`), so a Selected-by-player
/// Trigger's EVA speech (TAction 21) is asked for before the voice. Select
/// leaves both for its caller ([`crate::sim::world::CallFollowUp::SelectTail`]).
#[test]
fn select_raises_its_tag_event_before_its_voice() {
    let mut ini = IniFile::from_str(RULES);
    ini.merge(&IniFile::from_str("[E1]\nVoiceSelect=CrewReady\n"));
    let rules = RuleSet::from_ini_with_fixed_art_and_sounds_for_test(
        &ini,
        &IniFile::from_str(ART),
        &["CrewReady"],
    )
    .unwrap();
    let mut sim = sim_on_arena(1, &rules);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let owner = sim.interner.intern("AlliedHuman");
    sim.session.set_current_house_for_test(Some(owner));
    let actor = spawn(&mut sim, &rules, "E1", "AlliedHuman", 20, 10);
    let map = crate::map::map_file::MapFile::from_bytes(
        b"[Map]\nSize=0,0,32,32\nLocalSize=0,0,32,32\n\
          [IsoMapPack5]\n1=DwALABwBAAIA/////wAAABEAAA==\n\
          [Triggers]\nSPEAK=AlliedHuman,<none>,Speak,0,1,1,1,0\n\
          [Events]\nSPEAK=1,33,0,0\n\
          [Actions]\nSPEAK=1,21,0,3,0,0,0,0,A\n\
          [Tags]\nSPEAK_TAG=0,Speak,SPEAK\n",
    )
    .unwrap();
    initialize_trigger_definitions(
        &sim.session,
        &mut sim.trigger_runtime,
        &map,
        &crate::rules::team_ai_ini::TeamAiIniRegistry::default(),
        None,
        None,
        None,
    );
    classify_map_triggers(
        &sim.interner,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.houses,
        &mut sim.trigger_runtime,
        &rules,
    );
    attach_object_trigger_tag(
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.trigger_runtime,
        actor,
        Some("SPEAK_TAG"),
    );
    sim.sound_events.clear_for_test();

    let mut effects = crate::sim::world::FrameEffects::default();
    assert!(sim.techno_select(
        actor,
        crate::sim::world::UninitContext::new(&rules).with_effects(&mut effects),
    ));
    sim.apply_call_follow_ups(&rules, &mut effects);
    let heard: Vec<&str> = sim
        .sound_events
        .iter()
        .filter_map(|event| match event {
            crate::sim::world::SimSoundEvent::TriggerEva { index: 3 } => Some("speech"),
            crate::sim::world::SimSoundEvent::UnitVoiceRequested { owner, .. }
                if *owner == actor =>
            {
                Some("voice")
            }
            _ => None,
        })
        .collect();
    assert_eq!(heard, ["speech", "voice"]);
}

/// Installed Ares100464C0 orders captor, pilots, then existing passengers;
/// the death hook's final argument is IgnoreDefenses, not PreventCrewEscape.
#[test]
fn ares_fatal_vehicle_returns_saved_captor_pilot_and_existing_passenger() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    use crate::sim::passenger::{BoardingArm, board_passenger};
    use crate::util::native_x87::NativeF32Bits;
    let (mut sim, rules, overlays) = crate::sim::world::entry_test_fixture::fixture_with_rules(
        "[Countries]\n0=Americans\n1=Russians\n\
         [Sides]\nGDI=Americans\nNod=Russians\n\
         [Americans]\nSide=GDI\n[Russians]\nSide=Nod\n\
         [General]\nAlliedCrew=CREW\nTechnician=TECH\n\
         [InfantryTypes]\n2=THIEF\n3=CREW\n4=TECH\n\
         [VehicleTypes]\n0=HULL\n\
         [THIEF]\nStrength=80\nVehicleThief=yes\nVehicleThief.KillPilots=1\n\
         SpeedType=Foot\nLocomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\n\
         [CREW]\nStrength=100\nSpeedType=Foot\nLocomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\n\
         [TECH]\nStrength=60\n\
         [HULL]\nStrength=300\nCrewed=yes\nPassengers=2\n\
         Survivor.Pilots=2\nSurvivor.PilotChance=0\nSurvivor.ElitePilotChance=100\n\
         Survivor.PassengerChance=0\nSurvivor.ElitePassengerChance=100\n\
         [Warheads]\n0=ESCAPEWH\n[ESCAPEWH]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
    );
    for (name, side) in [("Americans", 0), ("Russians", 1)] {
        let owner = sim.interner.intern(name);
        sim.houses
            .register(HouseState::new(owner, side, None, false, 0, 10));
    }
    let hull = spawn(&mut sim, &rules, "HULL", "Russians", 16, 15);
    let thief = spawn(&mut sim, &rules, "THIEF", "Americans", 15, 15);
    let experience = NativeF32Bits::from_bits(1.5_f32.to_bits());
    let actor = sim.substrate.entities.get_mut(thief).unwrap();
    actor.health.set(60);
    actor.veterancy.set_raw_for_test(experience);
    let captured = sim
        .ares_capture_vehicle(
            thief,
            hull,
            &rules,
            Some(&overlays),
            &mut Default::default(),
        )
        .unwrap();
    assert!(captured.consumed);
    sim.uninit_with_context(thief, UninitContext::new(&rules));
    let passenger = spawn(&mut sim, &rules, "ENGINEER", "Americans", 17, 15);
    assert!(board_passenger(
        &mut sim,
        &rules,
        passenger,
        hull,
        BoardingArm::InfantryTransport,
        Some(&overlays),
        &mut Default::default()
    ));
    sim.substrate
        .entities
        .get_mut(hull)
        .unwrap()
        .veterancy
        .set_raw_for_test(NativeF32Bits::from_bits(2_f32.to_bits()));
    sim.substrate
        .entities
        .get_mut(passenger)
        .unwrap()
        .seldom
        .building_entry
        .set_nearest_occupiable_seek(true);
    let before = sim.substrate.entities.keys_sorted();
    let warhead = sim.interner.intern("ESCAPEWH");
    let hit = EntityDamageEvent::direct_receiver(
        hull,
        100_000,
        0,
        RAD_NO_ATTACKER,
        None,
        warhead,
        ReceiverCallFlags {
            ignore_defenses: false,
            arg6: true,
        },
    );
    sim.commit_noncombat_aoe_hits(&rules, Some(&overlays), &[hit], &mut Default::default());
    let escaped = new_ids(&sim, &before);
    let types: Vec<_> = escaped
        .iter()
        .map(|id| {
            sim.interner
                .resolve(sim.entities().get(*id).unwrap().type_ref())
        })
        .collect();
    assert_eq!(
        types,
        ["THIEF", "CREW"],
        "KillPilots=1 removes one of two ordinary pilots"
    );
    let captor = sim.entities().get(escaped[0]).unwrap();
    assert_eq!(captor.health.current(), 30);
    assert_eq!(
        captor.veterancy.raw(),
        experience,
        "the captor keeps its saved experience"
    );
    let pilot = sim.entities().get(escaped[1]).unwrap();
    assert_eq!(pilot.health.current(), 50);
    assert_eq!(pilot.veterancy.raw().bits(), 2_f32.to_bits());
    for id in escaped.into_iter().chain([passenger]) {
        let entity = sim.entities().get(id).unwrap();
        assert!(entity.is_object_alive() && !entity.lifecycle.in_limbo());
        assert!(entity.passenger_role().inside_transport().is_none());
        assert!(
            !entity
                .seldom
                .building_entry
                .should_enter_nearest_occupiable()
        );
    }
}
