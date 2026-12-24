//! Tests for the mind-control owner. The `native_` tests compare against
//! corpora produced by running the original functions
//! (`tools/spatial_oracle/capture_*.py`); elsewhere expected draws are
//! replayed on a clone of the Scenario stream in the native order recorded on
//! each function (Rust regression only).

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::sim::house_state::HouseState;
use crate::sim::rng::SimRng;
use crate::sim::world::rng_state;

const RULES: &str = "\
[General]
AICaptureNormal=75,5,5,15
AICaptureWounded=15,40,40,5
AICaptureLowPower=15,5,75,5
AICaptureLowMoney=15,75,5,5
AICaptureLowMoneyMark=2000
AICaptureWoundedMark=.25
[CombatDamage]
OverloadCount=3,6,10,50
OverloadDamage=0,50,100,500
OverloadFrames=30,60,60,60
ControlledAnimationType=MINDANIM
C4Warhead=Super
[AudioVisual]
YuriMindControlSound=YuriMindControl
MindClearedSound=MindCleared
MasterMindOverloadDeathSound=MasterMindOverloadVoice
[InfantryTypes]
0=YURI
1=E1
2=DOG
[VehicleTypes]
0=MIND
1=HTNK
2=AMCV
3=TRNS
[AircraftTypes]
[BuildingTypes]
0=YAPSYT
1=GAPOWR
2=GACNST
3=BIOR
[Warheads]
0=Controller
1=Super
2=KILLWH
[YURI]
Strength=100
Speed=4
Sight=6
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
Primary=MindControl
ImmuneToPsionics=yes
[E1]
Strength=125
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[DOG]
Strength=100
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
ImmuneToPsionics=yes
[MIND]
Strength=500
Speed=4
ROT=5
Sight=6
Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}
Primary=MultipleMindControlTank
ImmuneToPsionics=yes
[HTNK]
Strength=400
Speed=4
[YAPSYT]
Strength=1000
Primary=MultipleMindControlTower
ImmuneToPsionics=yes
[GAPOWR]
Strength=750
ImmuneToPsionics=no
[AMCV]
Strength=1000
Speed=4
DeploysInto=GACNST
[GACNST]
Strength=1000
ConstructionYard=yes
UndeploysInto=AMCV
ImmuneToPsionics=no
[BIOR]
Strength=900
Passengers=5
[TRNS]
Strength=300
Speed=4
Passengers=5
SizeLimit=2
[MindControl]
Damage=1
ROF=200
Range=7
Speed=100
Projectile=PsychicControl
Warhead=Controller
[MultipleMindControlTank]
Damage=3
ROF=10
Range=6
Speed=100
InfiniteMindControl=yes
Projectile=PsychicControl
Warhead=Controller
[MultipleMindControlTower]
Damage=3
ROF=100
Range=7
Projectile=PsychicControl
Warhead=Controller
[PsychicControl]
Inviso=yes
[Controller]
MindControl=yes
Verses=100%,100%,100%,100%,100%,100%,0%,0%,0%,100%,100%
[Super]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
[KILLWH]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
[Clear]
Buildable=yes
";

const ART: &str = "\
[YAPSYT]
Foundation=2x2
[GACNST]
Foundation=4x4
[BIOR]
Foundation=2x2
[MINDANIM]
LoopCount=-1
Rate=300
[GAPOWR]
Foundation=2x2
Height=3
";

fn rules() -> RuleSet {
    rules_from(RULES)
}

fn rules_from(text: &str) -> RuleSet {
    let mut rules = RuleSet::from_ini_with_fixed_art_and_sounds_for_test(
        &IniFile::from_str(text),
        &IniFile::from_str(ART),
        &["YuriMindControl", "MindCleared", "MasterMindOverloadVoice"],
    )
    .expect("mind control rules");
    let mut art = crate::rules::art_data::ArtRegistry::from_ini(&IniFile::from_str(ART));
    art.bind_anim_frame_count_for_test("MINDANIM", 8);
    rules.replace_art_registry_for_test(art);
    rules
}

/// YuriCountry (computer, side 2), Americans (human, side 0) and Russians
/// (computer, side 1).
fn sim(seed: u64) -> Simulation {
    let mut sim = Simulation::with_seed(seed);
    for (name, side, human) in [
        ("YuriCountry", 2, false),
        ("Americans", 0, true),
        ("Russians", 1, false),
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

fn owner(sim: &Simulation, id: u64) -> String {
    let entity = sim.substrate.entities.get(id).expect("entity");
    sim.interner.resolve(entity.owner()).to_string()
}

fn victims(sim: &Simulation, controller: u64) -> Vec<u64> {
    sim.substrate
        .entities
        .get(controller)
        .and_then(|entity| entity.capture_manager())
        .map(|manager| manager.victims().collect())
        .unwrap_or_default()
}

fn queued_mission(sim: &Simulation, id: u64) -> Option<MissionType> {
    sim.substrate.entities.get(id)?.mission.queued().known()
}

/// One DecideUnitFate draw for a computer-owned result.
fn fate_draw(replay: &mut SimRng) {
    let _roll = replay.next_range_i32_inclusive(1, 100);
}

/// DecideUnitFate's choice 3 (`0x0047261F..0x0047262E`): the computer
/// controller's new Foot seeks a Bio Reactor of its house
/// ([`crate::sim::building_entry::foot_enter_bio_reactor`]) and, one taking it, gets no Hunt.
/// The corpus above stubs the seek to find none.
#[test]
fn a_captive_sent_to_a_bio_reactor_does_not_hunt() {
    let mut rules = rules_from(&RULES.replace(
        "[BIOR]\nStrength=900\nPassengers=5",
        "[BIOR]\nStrength=900\nPassengers=5\nInfantryAbsorb=yes\nSizeLimit=15",
    ));
    rules.mind_control.ai_capture = std::array::from_fn(|_| vec![0, 0, 100, 0]);
    let mut sim = sim(39);
    let yuri = spawn(&mut sim, &rules, "YURI", "YuriCountry", 10, 10);
    let reactor = spawn(&mut sim, &rules, "BIOR", "YuriCountry", 16, 10);
    let gi = spawn(&mut sim, &rules, "E1", "Americans", 12, 10);
    let mut replay = sim.scenario_rng.clone();

    assert!(sim.capture_unit(
        yuri,
        gi,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default()
    ));
    fate_draw(&mut replay);

    let entity = sim.substrate.entities.get(gi).unwrap();
    assert_eq!(queued_mission(&sim, gi), Some(MissionType::Enter));
    assert!(entity.seldom.building_entry.should_enter_absorber());
    assert_eq!(
        entity.navigation.nav_com(),
        Some(crate::sim::components::NavTargetRef::object(reactor))
    );
    // The Infantry setter's Enter arm HELLOs the absorber (`0x0051ACD4`).
    assert_eq!(entity.seldom.radio_contacts.slot(0), Some(reactor));
    assert_eq!(sim.scenario_rng.state(), replay.state());
}

/// A computer's unarmed vehicle in its House's team, captured by a
/// computer's Yuri: leaving the team (`0x004723DF`), it enters its idle
/// mode, whose unarmed arm queues Guard (`0x00738AEA..0x00738B09`), before
/// its fate (`0x004723E4..`), so the fate's Hunt (`0x004725E5`) is queued
/// over that Guard, not under it.
#[test]
fn a_captive_leaving_its_team_hunts_after_its_idle_entry() {
    let mut rules = rules();
    rules.mind_control.ai_capture = std::array::from_fn(|_| vec![0, 0, 0, 100]);
    let mut sim = sim(41);
    let yuri = spawn(&mut sim, &rules, "YURI", "YuriCountry", 10, 10);
    let tank = spawn(&mut sim, &rules, "HTNK", "Russians", 12, 10);
    let russians = sim.interner.intern("Russians");
    let script = sim.interner.intern("RUSSIAN_SCRIPT");
    sim.team_script_vm
        .create_team(russians, script, vec![tank], 0);

    assert!(sim.capture_unit(
        yuri,
        tank,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default()
    ));

    assert_eq!(owner(&sim, tank), "YuriCountry");
    assert_eq!(sim.team_script_vm.team_of(tank), None);
    assert_eq!(queued_mission(&sim, tank), Some(MissionType::Hunt));
}

/// Nodes (with their original house), the pip countdown and the victim's
/// link survive a save, and each retained state participates in the hash.
#[test]
fn mind_control_state_round_trips_and_is_hashed() {
    let rules = rules();
    let mut sim = sim(21);
    let yuri = spawn(&mut sim, &rules, "YURI", "YuriCountry", 10, 10);
    let gi = spawn(&mut sim, &rules, "E1", "Americans", 12, 10);
    assert!(sim.capture_unit(
        yuri,
        gi,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default()
    ));
    sim.substrate.update_capture_manager(yuri, |manager| {
        manager.overload_countdown = 7;
        manager.overload_sound_played = true;
        // Declared nonzero persistence input; the real pulse above owns
        // natural initialization and expiry of this field.
        manager.overload_pip_countdown = 5;
    });

    let bytes = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "mind_control", 0);
    let mut restored = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .expect("snapshot")
        .sim;
    restored
        .restore_after_snapshot_load()
        .expect("mind-control links resolve");
    assert_eq!(victims(&restored, yuri), [gi]);
    let americans = restored.interner.get("Americans").unwrap();
    let manager = restored
        .substrate
        .entities
        .get(yuri)
        .unwrap()
        .capture_manager()
        .unwrap();
    assert_eq!(manager.original_owner(gi), Some(americans));
    assert_eq!(
        (
            manager.overload_countdown,
            manager.overload_sound_played,
            manager.overload_pip_countdown,
        ),
        (7, true, 5)
    );
    let entity = restored.substrate.entities.get(gi).unwrap();
    assert_eq!(entity.seldom.mind_control.controller(), Some(yuri));
    assert!(entity.seldom.mind_control.ring_anim.is_some());

    let linked = restored.state_hash();
    {
        let entity = restored.substrate.entities.get_mut(yuri).unwrap();
        entity.capture_manager_mut().unwrap().overload_pip_countdown = 4;
    }
    assert_ne!(restored.state_hash(), linked, "the pip countdown is hashed");
    {
        let entity = restored.substrate.entities.get_mut(yuri).unwrap();
        entity.capture_manager_mut().unwrap().overload_pip_countdown = 5;
    }
    assert_eq!(restored.state_hash(), linked);
    restored
        .substrate
        .entities
        .get_mut(gi)
        .unwrap()
        .seldom
        .mind_control = MindControlLink::default();
    assert_ne!(restored.state_hash(), linked, "the victim link is hashed");
    restored
        .substrate
        .entities
        .get_mut(gi)
        .unwrap()
        .seldom
        .mind_control = MindControlLink::controlled_by_for_test(yuri);
    let without_ring = restored.state_hash();
    let entity = restored.substrate.entities.get_mut(yuri).unwrap();
    entity.capture_manager_mut().unwrap().pointer_expired(gi);
    assert_ne!(restored.state_hash(), without_ring, "the nodes are hashed");
}

/// ChangeOwner leaves an attack-move alone: only the MegaMission bodies,
/// the Foot constructor and PointerExpired write `Foot+0x5C4..+0x5D1`. Its
/// Enter_Idle_Mode asks RefreshMegaMission, which resumes the order with
/// Guard committed on the spot, but CaptureUnit then resets the captive's
/// orders to Guard (`vt+0x3D0` at `0x00471EA5`): it stands still with its
/// MegaMission kept. FreeUnit has no such reset, so the released object goes
/// on to the MegaDestination for its old owner.
#[test]
fn a_released_captive_resumes_its_attack_move() {
    use crate::sim::components::NavTargetRef;
    use crate::sim::mission::MissionType;
    let rules = rules();
    let mut sim = sim(33);
    // A human controller keeps its captive's orders (no DecideUnitFate roll).
    let yuri_house = sim.interner.intern("YuriCountry");
    sim.houses
        .get_mut(&yuri_house)
        .unwrap()
        .set_is_human_for_test(true);
    let yuri = spawn(&mut sim, &rules, "YURI", "YuriCountry", 10, 10);
    let gi = spawn(&mut sim, &rules, "E1", "Americans", 12, 10);
    let captive = sim.substrate.entities.get_mut(gi).unwrap();
    captive.seldom.mega_mission = crate::sim::mission::mega_mission::MegaMission::attack_move(
        Some(crate::sim::combat::TargetKind::Cell(30, 30)),
    );
    // Its FootClass::AI has cleared Foot+6B3 since the Unlimbo (`0x004DA54E`).
    captive.mission_leaf.set_foot_idle_entry_latch(0);
    assert!(sim.capture_unit(
        yuri,
        gi,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default()
    ));
    let captive = sim.substrate.entities.get(gi).unwrap();
    assert!(captive.seldom.mega_mission.is_attack_move());
    assert_eq!(captive.navigation.nav_com(), None);
    assert_eq!(
        captive.mission.effective().known(),
        Some(MissionType::Guard)
    );

    // Frames pass before the release; FootClass::AI clears Foot+6B3 again.
    sim.substrate
        .entities
        .get_mut(gi)
        .unwrap()
        .mission_leaf
        .set_foot_idle_entry_latch(0);
    assert!(sim.free_unit(
        yuri,
        gi,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default()
    ));
    assert_eq!(owner(&sim, gi), "Americans");
    let freed = sim.substrate.entities.get(gi).unwrap();
    assert!(freed.seldom.mega_mission.is_attack_move());
    assert_eq!(freed.navigation.nav_com(), Some(NavTargetRef::cell(30, 30)));
    assert_eq!(freed.mission.effective().known(), Some(MissionType::Move));
}

#[test]
fn control_link_timer_selection_ports_cleanup_and_snapshot_share_the_manager() {
    use crate::rules::art_data::ArtRegistry;
    use crate::sim::world::{FrameEffects, UninitContext};
    let input = IniFile::from_str(
        &RULES
            .replace(
                "[CombatDamage]",
                "[CombatDamage]\nMindControlAttackLineFrames=20",
            )
            .replace("[E1]", "[E1]\nLeptonMindControlOffset=90"),
    );
    let art = IniFile::from_str(
        "[MIND]\nPrimaryFireFLH=0,0,5\nAlternateFLH0=0,0,20\nAlternateFLH1=0,0,40\n",
    );
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&input, &art).unwrap();
    rules.install_art_data(ArtRegistry::from_ini(&art));
    let mut sim = sim(31);
    let house = sim.interner.get("YuriCountry").unwrap();
    sim.houses
        .get_mut(&house)
        .unwrap()
        .set_is_human_for_test(true);
    sim.session.set_binary_frame_for_test(100);
    let controller = spawn(&mut sim, &rules, "MIND", "YuriCountry", 10, 10);
    let first = spawn(&mut sim, &rules, "E1", "Americans", 12, 10);
    let second = spawn(&mut sim, &rules, "HTNK", "Russians", 14, 10);
    assert!(sim.capture_unit(
        controller,
        first,
        &rules,
        None,
        &mut FrameEffects::default()
    ));
    assert!(sim.capture_unit(
        controller,
        second,
        &rules,
        None,
        &mut FrameEffects::default()
    ));
    let rng = rng_state(&sim.scenario_rng, &sim.main_rng, &sim.mapgen_rng);
    let lines = capture_link_coordinates(
        &sim.substrate.entities,
        &sim.interner,
        &sim.terrain_objects,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        sim.session.binary_frame(),
        controller,
        &rules,
    );
    assert_eq!(lines.len(), 2);
    assert_eq!(
        (
            lines[0].from.z,
            lines[0].to.z,
            lines[1].from.z,
            lines[1].to.z
        ),
        (40, 70, 20, 90)
    );
    assert!(lines.iter().all(|line| line.owner == house));
    assert_eq!(
        rng_state(&sim.scenario_rng, &sim.main_rng, &sim.mapgen_rng),
        rng,
        "read-only coordinates do not draw RNG"
    );
    sim.session.set_binary_frame_for_test(119);
    assert_eq!(
        capture_link_coordinates(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy,
            sim.session.binary_frame(),
            controller,
            &rules
        )
        .len(),
        2
    );
    let terrain = crate::map::resolved_terrain::test_grid(
        32,
        32,
        crate::map::resolved_terrain::test_clear_cell,
    );
    let mut file_world = sim.clone();
    file_world.map.overlay_grid = Some(crate::sim::overlay_grid::OverlayGrid::new(32, 32));
    file_world.install_resolved_terrain_for_new_map(terrain.clone());
    let bytes =
        crate::sim::snapshot::GameSnapshot::save_validated(&file_world, 0, 0, "control links", 0);
    let saved = crate::sim::snapshot::GameSnapshot::load(&bytes).unwrap();
    assert_eq!(
        capture_link_coordinates(
            &saved.sim.substrate.entities,
            &saved.sim.interner,
            &saved.sim.terrain_objects,
            saved.sim.map.resolved_terrain.as_ref(),
            &saved.sim.map.shared_cell_dummy,
            saved.sim.session.binary_frame(),
            controller,
            &rules
        ),
        capture_link_coordinates(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy,
            sim.session.binary_frame(),
            controller,
            &rules
        )
    );
    // An exact checkpoint above preserves the visible line. An ordinary
    // player load restores the node references and expires its display timer.
    let (restored, _) = saved
        .restore_player_world(
            crate::sim::world::SnapshotProcessState::Live(&sim),
            &rules,
            terrain,
            Default::default(),
            crate::sim::snapshot::PlayerSaveCells::FixtureBaseline,
        )
        .unwrap();
    assert!(
        capture_link_coordinates(
            &restored.substrate.entities,
            &restored.interner,
            &restored.terrain_objects,
            restored.map.resolved_terrain.as_ref(),
            &restored.map.shared_cell_dummy,
            restored.session.binary_frame(),
            controller,
            &rules
        )
        .is_empty()
    );
    assert_eq!(
        restored
            .entities()
            .get(first)
            .unwrap()
            .seldom
            .mind_control
            .controller(),
        Some(controller),
    );
    sim.session.set_binary_frame_for_test(120);
    assert!(
        capture_link_coordinates(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy,
            sim.session.binary_frame(),
            controller,
            &rules
        )
        .is_empty()
    );
    sim.substrate
        .entities
        .get_mut(first)
        .unwrap()
        .seldom
        .selection
        .set_selected_for_test(true);
    let selected = capture_link_coordinates(
        &sim.substrate.entities,
        &sim.interner,
        &sim.terrain_objects,
        sim.map.resolved_terrain.as_ref(),
        &sim.map.shared_cell_dummy,
        sim.session.binary_frame(),
        controller,
        &rules,
    );
    assert_eq!(selected.len(), 1);
    assert_eq!(
        selected[0].from.z, 20,
        "filtering must retain the original node port"
    );
    sim.substrate
        .entities
        .get_mut(controller)
        .unwrap()
        .seldom
        .selection
        .set_selected_for_test(true);
    assert_eq!(
        capture_link_coordinates(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy,
            sim.session.binary_frame(),
            controller,
            &rules
        )
        .len(),
        2
    );
    sim.free_unit(
        controller,
        first,
        &rules,
        None,
        &mut FrameEffects::default(),
    );
    assert_eq!(
        capture_link_coordinates(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy,
            sim.session.binary_frame(),
            controller,
            &rules
        )
        .len(),
        1
    );
    sim.uninit_with_context(second, UninitContext::new(&rules));
    assert!(
        capture_link_coordinates(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            &sim.map.shared_cell_dummy,
            sim.session.binary_frame(),
            controller,
            &rules
        )
        .is_empty()
    );
}

// --- Phobos mind-control enhancements -------------------------------------
// `MindControlSize=`, `MindControl.IgnoreSize=`, `MultiMindControl.ReleaseVictim=`,
// `MindControlLink.VisibleToHouse=`, `MindControlRangeLimit=` and the warhead
// `MindControl.Anim=` override. The stock fixture is patched only where a test
// needs the key.

#[cfg(feature = "phobos")]
fn enhanced_rules(replacements: &[(&str, &str)]) -> RuleSet {
    let mut text = RULES.to_owned();
    for (from, to) in replacements {
        assert!(text.contains(from), "fixture anchor {from:?}");
        text = text.replace(from, to);
    }
    rules_from(&text)
}

#[cfg(feature = "phobos")]
#[test]
fn mind_control_size_limits_finite_capacity_and_release_victim() {
    let rules = enhanced_rules(&[
        (
            "[HTNK]\nStrength=400\nSpeed=4\n",
            "[HTNK]\nStrength=400\nSpeed=4\nMindControlSize=2\n",
        ),
        (
            "[YAPSYT]\nStrength=1000\n",
            "[YAPSYT]\nStrength=1000\nMindControl.IgnoreSize=no\n",
        ),
    ]);
    {
        let mut sim = sim(7);
        let tower = spawn(&mut sim, &rules, "YAPSYT", "YuriCountry", 10, 10);
        let first = spawn(&mut sim, &rules, "HTNK", "Americans", 11, 10);
        let second = spawn(&mut sim, &rules, "HTNK", "Americans", 12, 10);
        let gi = spawn(&mut sim, &rules, "E1", "Americans", 13, 10);
        assert!(sim.capture_unit(tower, first, &rules, None, &mut FrameEffects::default()));
        assert_eq!(
            capture_effective_count(&sim.substrate.entities, &sim.interner, tower, &rules),
            Some(2)
        );
        assert!(
            !can_capture(
                &sim.substrate.entities,
                &sim.interner,
                sim.session.binary_frame(),
                tower,
                second,
                &rules
            ),
            "2 + 2 > 3"
        );
        assert!(
            can_capture(
                &sim.substrate.entities,
                &sim.interner,
                sim.session.binary_frame(),
                tower,
                gi,
                &rules
            ),
            "2 + 1 <= 3"
        );
        assert!(sim.capture_unit(tower, gi, &rules, None, &mut FrameEffects::default()));
        assert_eq!(
            capture_effective_count(&sim.substrate.entities, &sim.interner, tower, &rules),
            Some(3)
        );
        assert!(
            !can_capture(
                &sim.substrate.entities,
                &sim.interner,
                sim.session.binary_frame(),
                tower,
                second,
                &rules
            ),
            "full at size 3"
        );
    }

    let release = enhanced_rules(&[
        (
            "[HTNK]\nStrength=400\nSpeed=4\n",
            "[HTNK]\nStrength=400\nSpeed=4\nMindControlSize=2\n",
        ),
        (
            "[YAPSYT]\nStrength=1000\n",
            "[YAPSYT]\nStrength=1000\nMindControl.IgnoreSize=no\n\
             MultiMindControl.ReleaseVictim=yes\n",
        ),
    ]);
    let mut sim = sim(7);
    let tower = spawn(&mut sim, &rules, "YAPSYT", "YuriCountry", 10, 10);
    let first = spawn(&mut sim, &rules, "HTNK", "Americans", 11, 10);
    let second = spawn(&mut sim, &rules, "HTNK", "Americans", 12, 10);
    assert!(sim.capture_unit(tower, first, &rules, None, &mut FrameEffects::default()));
    assert!(sim.capture_unit(tower, second, &release, None, &mut FrameEffects::default()));
    assert_eq!(
        victims(&sim, tower),
        vec![second],
        "ReleaseVictim frees the oldest node until the size fits"
    );
    assert_eq!(
        capture_effective_count(&sim.substrate.entities, &sim.interner, tower, &release),
        Some(2)
    );
}

/// NPATCH #2969 (NPExt changelog item 68): an engineer capture of a
/// mind-controlled building dissolves the old controller's link, node and
/// +2CC house controller. Native TechnoChangeOwner7017A0 clears only +2E0.
#[test]
fn npatch_an_engineer_capture_dissolves_a_buildings_mind_control() {
    use crate::sim::command::{Command, CommandEnvelope, CommandSender};
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let mut rules = retail.rules.clone();
    rules.set_npatch_fixes_for_test(true);
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 79);
    let yuri = spawn(&mut sim, &rules, "YURIPR", "Americans", 10, 10);
    let plant = spawn(&mut sim, &rules, "GAPOWR", "Russians", 14, 10);
    let americans = sim.interner.intern("Americans");
    sim.queue_command(CommandEnvelope::new(
        americans,
        sim.session.tick() + 1,
        Command::Attack {
            attacker_id: yuri,
            target_id: plant,
        },
    ));
    let mut captured = false;
    for _ in 0..120 {
        let commands = sim.take_due_commands();
        sim.advance_tick(&commands, Some(&rules), None, None, 67);
        if sim.entities().get(plant).unwrap().owner() == americans {
            captured = true;
            break;
        }
    }
    assert!(captured, "Yuri Prime captures the power plant");
    assert_eq!(
        sim.entities()
            .get(plant)
            .unwrap()
            .seldom
            .mind_control
            .controller(),
        Some(yuri)
    );
    assert_eq!(sim.capture_effective_count(yuri, &rules), Some(1));

    let engineer = spawn(&mut sim, &rules, "ENGINEER", "Russians", 13, 10);
    assert!(
        sim.apply_command_with_overlays(
            CommandSender::Player(None),
            "Russians",
            &Command::CaptureBuilding {
                engineer_id: engineer,
                target_building_id: plant,
            },
            &rules,
            None,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .is_ok()
    );
    let russians = sim.interner.intern("Russians");
    let mut restored = false;
    for _ in 0..300 {
        let commands = sim.take_due_commands();
        sim.advance_tick(&commands, Some(&rules), None, None, 67);
        if sim.entities().get(plant).unwrap().owner() == russians {
            restored = true;
            break;
        }
    }
    assert!(restored, "the engineer captures the building back");
    let building = sim.entities().get(plant).unwrap();
    assert_eq!(building.seldom.mind_control.controller(), None);
    assert!(building.seldom.mind_control.house_controller().is_none());
    assert_eq!(sim.capture_effective_count(yuri, &rules), Some(0));
}

#[test]
fn ra2_capture_requires_a_live_capture_manager() {
    let mut rules = rules();
    rules.set_ra2_for_test(true);
    let mut sim = sim(53);
    let controller = spawn(&mut sim, &rules, "YURI", "YuriCountry", 10, 10);
    let victim = spawn(&mut sim, &rules, "HTNK", "Russians", 12, 10);
    sim.substrate.remove_capture_manager(controller);

    assert!(!sim.capture_unit(
        controller,
        victim,
        &rules,
        None,
        &mut FrameEffects::default()
    ));
    assert_eq!(owner(&sim, victim), "Russians");
    assert!(
        sim.entities()
            .get(victim)
            .unwrap()
            .seldom
            .mind_control
            .controller
            .is_none()
    );
}

/// game.exe `CaptureManagerClass::Capture @ 0x004680D1..0x004680F5` clears
/// the victim's target synchronously before queueing Guard (`vt+0x1D0(5, 1)`),
/// so a moving unit on Attack with a live target commences Guard on the
/// capture frame instead of failing `Ready_To_Commence`.
#[test]
fn ra2_capture_commences_guard_on_a_moving_attacking_victim() {
    let mut rules = rules_from(&RULES.replace(
        "[HTNK]\nStrength=400\nSpeed=4",
        "[HTNK]\nStrength=400\nSpeed=4\nROT=5\nLocomotor={4A582741-9839-11d1-B709-00A024DDAFD1}",
    ));
    rules.set_ra2_for_test(true);
    let mut sim = sim(53);
    let now = sim.session.binary_frame();
    let controller = spawn(&mut sim, &rules, "YURI", "YuriCountry", 10, 10);
    let victim = spawn(&mut sim, &rules, "HTNK", "Russians", 12, 10);
    let target = spawn(&mut sim, &rules, "E1", "YuriCountry", 14, 10);
    {
        let entity = sim.substrate.entities.get_mut(victim).unwrap();
        entity
            .mission
            .set_current_for_test(MissionId::from_known(MissionType::Attack), 0);
        entity
            .attack_target
            .set_for_test(Some(crate::sim::combat::TargetKind::Entity(target)));
        let next = entity.body_facing.destination().wrapping_add(0x4000);
        assert!(entity.body_facing.set(next, now));
        assert!(entity.body_facing.is_rotating(now));
    }

    assert!(sim.capture_unit(
        controller,
        victim,
        &rules,
        None,
        &mut FrameEffects::default()
    ));
    let entity = sim.substrate.entities.get(victim).unwrap();
    assert_eq!(entity.attack_target.target(), None);
    assert_eq!(entity.mission.current().known(), Some(MissionType::Guard));
}

/// game.exe `CaptureManagerClass::CanCapture @ 0x00467F80` checks only owner,
/// `ImmuneToPsionics=`, existing controller and invulnerability — omitting
/// gamemd's `Selling`/`Construction` gates in RA2 Mode.
#[test]
fn ra2_can_capture_matches_game_exe_gates() {
    let mut rules = rules();
    let mut sim = sim(53);
    let now = sim.session.binary_frame();
    let controller = spawn(&mut sim, &rules, "YURI", "YuriCountry", 10, 10);
    let building = spawn(&mut sim, &rules, "GAPOWR", "Russians", 14, 10);
    sim.substrate
        .entities
        .get_mut(building)
        .unwrap()
        .mission
        .set_current_for_test(MissionId::from_known(MissionType::Selling), 0);

    assert!(!can_capture(
        &sim.substrate.entities,
        &sim.interner,
        now,
        controller,
        building,
        &rules
    ));
    rules.set_ra2_for_test(true);
    assert!(can_capture(
        &sim.substrate.entities,
        &sim.interner,
        now,
        controller,
        building,
        &rules
    ));

    // Same-house, ImmuneToPsionics, already controlled, and invulnerable still refuse.
    let immune = spawn(&mut sim, &rules, "DOG", "Russians", 12, 10);
    assert!(!can_capture(
        &sim.substrate.entities,
        &sim.interner,
        now,
        controller,
        immune,
        &rules
    ));
    let friendly = spawn(&mut sim, &rules, "HTNK", "YuriCountry", 11, 10);
    assert!(!can_capture(
        &sim.substrate.entities,
        &sim.interner,
        now,
        controller,
        friendly,
        &rules
    ));
}
