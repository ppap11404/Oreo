//! Chain, release and production behavior, with a bounded reference walk for short graphs.

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::sim::house_state::HouseState;
use crate::sim::mission::{MissionId, MissionType};
use crate::sim::world::SimSoundEvent;
use crate::sim::world::retain_process_state_for_load;

/// Experience awards an erase gives a Trainable head: the Update's
/// (`0x0071A917`) and Record_The_Kill's; Ares 1004BBC0 replaces the first.
fn erase_awards(rules: &RuleSet) -> usize {
    if rules.ares_form() { 1 } else { 2 }
}

const RULES: &str = "\
[General]
WarpAway=WARPAWAY
ChronoSparkle1=CHRONOSK
[CombatDamage]
OpenToppedWarpDistance=7
C4Warhead=Super
[InfantryTypes]
0=CLEG
1=CLEGU
2=CLEG1
3=E1
[VehicleTypes]
0=HTNK
1=BFRT
2=FV
[AircraftTypes]
[BuildingTypes]
0=GAPOWR
1=GACNST
2=YAPOWR
3=GAWEAP
4=NATBNK
[Warheads]
0=ChronoBeam
1=Super
2=AP
[CLEG]
Strength=125
Cost=1500
Speed=4
Sight=6
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
Primary=NeutronRifle
ElitePrimary=NeutronRifleE
IFVMode=10
[CLEGU]
Strength=125
Cost=1500
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
Primary=CRNeutronRifle
Trainable=no
[CLEG1]
Strength=125
Cost=1500
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
Primary=Beam1
[E1]
Strength=125
Cost=200
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
Primary=M60
[HTNK]
Strength=400
Cost=900
Speed=4
ROT=5
Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}
Primary=Gun
[BFRT]
Strength=300
Speed=4
Passengers=5
SizeLimit=2
OpenTopped=yes
[FV]
Strength=200
Speed=4
Passengers=1
SizeLimit=1
Gunner=yes
[GAPOWR]
Strength=750
Cost=900
Power=100
[GACNST]
Strength=1000
Power=-50
[GAWEAP]
Strength=1000
WeaponsFactory=yes
Factory=UnitType
[NATBNK]
Strength=1000
Bunker=yes
[YAPOWR]
Strength=1000
Power=150
InfantryAbsorb=yes
Passengers=5
SizeLimit=15
[NeutronRifle]
Damage=8
ROF=120
Range=5
Projectile=InvisibleMedium
Warhead=ChronoBeam
[NeutronRifleE]
Damage=16
ROF=120
Range=5
Projectile=InvisibleMedium
Warhead=ChronoBeam
[CRNeutronRifle]
Damage=5
ROF=120
Range=6
Projectile=InvisibleLow
Warhead=ChronoBeam
[Beam1]
Damage=1
ROF=120
Range=5
Projectile=InvisibleMedium
Warhead=ChronoBeam
[M60]
Damage=15
ROF=20
Range=4
Projectile=InvisibleLow
Warhead=AP
[Gun]
Damage=90
ROF=65
Range=5.75
Projectile=InvisibleLow
Warhead=AP
[InvisibleMedium]
Inviso=yes
[InvisibleLow]
Inviso=yes
[ChronoBeam]
Temporal=yes
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,0%
[Super]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
[AP]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
";

const ART: &str = "\
[GAPOWR]
Foundation=2x2
[GACNST]
Foundation=4x4
[GAWEAP]
Foundation=3x3
[YAPOWR]
Foundation=3x3
[WARPAWAY]
Rate=300
[CHRONOSK]
Rate=150
LoopStart=0
LoopEnd=2
LoopCount=1
";

fn rules() -> RuleSet {
    rules_from(RULES, ART)
}

/// The fixture's rules over an edited copy of [`RULES`].
fn rules_from(text: &str, art_text: &str) -> RuleSet {
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(
        &crate::sim::arena_fixture::clear_ground_ini(text),
        &IniFile::from_str(art_text),
    )
    .expect("temporal rules");
    let mut art = crate::rules::art_data::ArtRegistry::from_ini(&IniFile::from_str(art_text));
    art.bind_anim_frame_count_for_test("WARPAWAY", 20);
    art.bind_anim_frame_count_for_test("CHRONOSK", 3);
    rules.replace_art_registry_for_test(art);
    rules
}

/// Americans (human), Russians and Allies2 (computer).
fn sim(seed: u64) -> Simulation {
    let mut sim = Simulation::with_seed(seed);
    crate::sim::arena_fixture::supply_native_map(&mut sim);
    for (name, side, human) in [
        ("Americans", 0, true),
        ("Russians", 1, false),
        ("Allies2", 0, false),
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

fn entity(sim: &Simulation, id: u64) -> &GameEntity {
    sim.substrate.entities.get(id).expect("entity")
}

fn link(sim: &Simulation, id: u64) -> TemporalLink {
    entity(sim, id)
        .temporal
        .link
        .as_deref()
        .cloned()
        .expect("a Temporal firer")
}

fn head_of(sim: &Simulation, id: u64) -> Option<u64> {
    entity(sim, id).temporal.head
}

fn erased(sim: &Simulation, id: u64) -> bool {
    sim.substrate
        .entities
        .get(id)
        .is_none_or(|entity| !entity.lifecycle.object_alive())
}

/// Link the attackers onto `target` in chain order (the first is the head),
/// as the oracle fixture does.
fn chain(
    sim: &mut Simulation,
    rules: &RuleSet,
    target: u64,
    attackers: &[u64],
    warp_remaining: i32,
) {
    for (n, &attacker) in attackers.iter().enumerate() {
        let link = TemporalLink {
            target: Some(target),
            prev: n.checked_sub(1).map(|prev| attackers[prev]),
            next: attackers.get(n + 1).copied(),
            warp_remaining: if n == 0 { warp_remaining } else { 0 },
        };
        sim.substrate
            .entities
            .get_mut(attacker)
            .unwrap()
            .temporal
            .link = Some(Box::new(link));
    }
    let victim = sim.substrate.entities.get_mut(target).unwrap();
    victim.temporal.head = attackers.first().copied();
    victim.set_warped_out(!attackers.is_empty());
    sim.substrate
        .set_building_online_for_temporal(target, attackers.is_empty(), rules.ares_form());
}

fn veterancy(sim: &Simulation, id: u64) -> f32 {
    f32::from_bits(entity(sim, id).veterancy.raw().bits())
}

fn put_on_attack(sim: &mut Simulation, id: u64) {
    let now = sim.session.binary_frame();
    let _ = sim
        .substrate
        .mission_assign_exact(id, MissionId::from_known(MissionType::Attack), now);
}

/// The erase's two experience awards price their costs by different Houses:
/// the Update's `Add` takes each type's Cost_Of for its own object's House
/// (`0x0071A952`, `0x0071A968`), Record_The_Kill's takes both for the
/// victim's House (`0x00702D61`), which also prices the kill's score.
#[test]
fn erase_awards_price_each_cost_by_its_house() {
    let rules = rules_from(
        &format!(
            "{RULES}[Countries]\n0=Americans\n1=Russians\n\
         [Americans]\nCostUnitsMult=.5\n[Russians]\nCostInfantryMult=.5\n"
        ),
        ART,
    );
    let mut sim = sim(9);
    for house in sim.houses.values_mut() {
        house.project_country_mults(&rules, &sim.interner);
    }
    let tank = spawn(&mut sim, &rules, "HTNK", "Americans", 12, 10);
    let cleg = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 10);
    chain(&mut sim, &rules, tank, &[cleg], 1);
    let mut expected = entity(&sim, cleg).clone();
    // (legionnaire cost, tank cost): Russian and American Houses, then both
    // American. Ares 1004BBC0 drops the first (the Update's), and its
    // RegisterDestruction AddExperience (1004EE30) prices the recipient by
    // its own House, so the remaining award is again Russian and American.
    let awards = if rules.ares_form() {
        &[(750, 450)][..]
    } else {
        &[(750, 450), (1500, 450)][..]
    };
    assert_eq!(awards.len(), erase_awards(&rules));
    for &(owner_cost, target_cost) in awards {
        expected.veterancy.award_kill(
            owner_cost,
            target_cost,
            true,
            rules.general.veteran_ratio,
            rules.general.veteran_cap,
        );
    }
    sim.temporal_update_head(
        cleg,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    );
    assert!(erased(&sim, tank));
    assert_eq!(
        veterancy(&sim, cleg),
        f32::from_bits(expected.veterancy.raw().bits())
    );
    let russians = sim.interner.get("Russians").unwrap();
    assert_eq!(sim.houses[&russians].economy().score(), 450);
}

/// LetGo: a departing head hands the chain and its progress to the next
/// attacker; a middle attacker unlinks; a lone head frees the target.
#[test]
fn let_go_hands_over_progress_or_frees_the_target() {
    let rules = rules();
    let mut sim = sim(5);
    let tank = spawn(&mut sim, &rules, "HTNK", "Americans", 12, 10);
    let a = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 10);
    let b = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 11);
    let c = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 12);
    chain(&mut sim, &rules, tank, &[a, b, c], 1234);

    crate::sim::world::Simulation::temporal_let_go(
        &mut sim.substrate,
        &mut sim.houses,
        &mut sim.power_states,
        b,
        rules.ares_form(),
    );
    assert_eq!((link(&sim, a).next, link(&sim, c).prev), (Some(c), Some(a)));
    assert_eq!(link(&sim, b), TemporalLink::default().with_remaining(0));

    crate::sim::world::Simulation::temporal_let_go(
        &mut sim.substrate,
        &mut sim.houses,
        &mut sim.power_states,
        a,
        rules.ares_form(),
    );
    assert_eq!(head_of(&sim, tank), Some(c));
    assert_eq!(link(&sim, c).warp_remaining, 1234, "progress inherited");
    assert_eq!(link(&sim, c).prev, None);

    crate::sim::world::Simulation::temporal_let_go(
        &mut sim.substrate,
        &mut sim.houses,
        &mut sim.power_states,
        c,
        rules.ares_form(),
    );
    assert_eq!(head_of(&sim, tank), None);
    assert!(!entity(&sim, tank).is_warped_out());
}

impl TemporalLink {
    fn with_remaining(mut self, warp_remaining: i32) -> Self {
        self.warp_remaining = warp_remaining;
        self
    }
}

/// The pointer-expiry forward: an attacker's own death lets go (the chain
/// passes to the next attacker); a target's removal clears every link.
#[test]
fn pointer_expiry_passes_the_chain_on() {
    let rules = rules();
    let mut sim = sim(6);
    let tank = spawn(&mut sim, &rules, "HTNK", "Americans", 12, 10);
    let a = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 10);
    let b = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 11);
    chain(&mut sim, &rules, tank, &[a, b], 777);

    sim.uninit_with_rules(a, &rules);
    assert_eq!(head_of(&sim, tank), Some(b));
    assert_eq!(link(&sim, b).warp_remaining, 777);

    put_on_attack(&mut sim, b);
    sim.uninit_with_rules(tank, &rules);
    assert_eq!(link(&sim, b).target, None);
    assert_eq!(
        entity(&sim, b).mission.queued().known(),
        Some(MissionType::Guard),
        "the target arm idles its attacker"
    );
}

/// Phobos P124 (`TemporalClass_Release_SlaveTargetFix`, `0x0071ADE4`):
/// ClearLinkedList (`0x0071ADE0`) writes through its link's target at
/// `0x0071ADE9`, so a release that walks onto a chain link whose target is
/// already gone (as a slave's can be when it is freed mid-warp) crashes
/// gamemd. Phobos returns from the call there (`0x0071AE47`), so the links
/// past it keep pointing at the released target. VERA's ClearLinkedList
/// skips that link's target write and idle, walks on and clears it.
/// Each chain here is released both ways a release walks it: the house
/// blow-up release (`0x0071AD40`) of a head with the chain after it, through
/// Next, and the Update release (`0x0071A76B`) of a head with the chain
/// before it (a predecessor), through Prev. The target-less links sit at the
/// end, in the middle, and twice in a longer chain. No release panics, the
/// victim is let go, no link outlives the release on any side, and only the
/// links that held the target are idled, in the order the walk unwinds.
/// With the old stop restored (return on a link without a target) the middle
/// chain keeps a link on the victim and fails.
#[test]
fn a_chain_release_walks_past_links_whose_target_is_gone() {
    let rules = rules();
    // The links from the head outward; false marks a link without a target.
    let shapes: [&[bool]; 3] = [
        &[true, false],
        &[true, false, true],
        &[true, false, true, false, true],
    ];
    for shape in shapes {
        for through_prev in [true, false] {
            let case = format!("shape={shape:?} through_prev={through_prev}");
            let mut sim = sim(0x124);
            let victim = spawn(&mut sim, &rules, "E1", "Americans", 12, 10);
            let outward: Vec<u64> = (0..shape.len())
                .map(|n| spawn(&mut sim, &rules, "CLEG", "Russians", 10, 10 + n as u16))
                .collect();
            let head = outward[0];
            // Through Next the head is the first link; through Prev (a head
            // with a predecessor) it is the last, its chain behind it.
            let mut order = outward.clone();
            if through_prev {
                order.reverse();
            }
            chain(&mut sim, &rules, victim, &order, 500);
            sim.substrate
                .entities
                .get_mut(victim)
                .unwrap()
                .temporal
                .head = Some(head);
            for (&attacker, &has_target) in outward.iter().zip(shape) {
                if !has_target {
                    sim.substrate.temporal_link_mut(attacker).unwrap().target = None;
                }
            }
            let targeted = |id: u64| shape[outward.iter().position(|&o| o == id).unwrap()];
            assert!(entity(&sim, victim).is_warped_out(), "{case}");
            let _ = take_idle_trace();

            let mut effects = FrameEffects::default();
            if through_prev {
                sim.temporal_update_head(head, &rules, None, &mut effects);
            } else {
                temporal_release_chain_no_idle(&mut sim.substrate, head, &rules, &mut effects);
                sim.apply_call_follow_ups(&rules, &mut effects);
            }

            assert!(!entity(&sim, victim).is_warped_out(), "{case}");
            assert_eq!(head_of(&sim, victim), None, "{case}");
            for &attacker in &order {
                assert_eq!(
                    entity(&sim, attacker).temporal.references().next(),
                    None,
                    "{case}: no link of {attacker} outlives the release"
                );
            }
            // The walk idles from the far end back to the head; the house
            // blow-up release never idles its own head.
            let expected: Vec<u64> = outward
                .iter()
                .rev()
                .copied()
                .filter(|&id| targeted(id) && (through_prev || id != head))
                .collect();
            assert_eq!(take_idle_trace(), expected, "{case}");
        }
    }
}

/// The previous recursive semantics are safe as an independent oracle only
/// on the tiny graphs built below. Record the idles without sharing the
/// iterative traversal, following the original next/prev read points.
fn release_reference(
    substrate: &mut ObjectSubstrate,
    id: u64,
    idle: bool,
    visited: &mut Vec<u64>,
    callbacks: &mut Vec<u64>,
) {
    if visited.contains(&id) {
        return;
    }
    assert!(visited.len() < 12);
    visited.push(id);
    let Some(before) = Simulation::temporal_link(substrate, id).copied() else {
        return;
    };
    if let Some(victim) = before.target {
        substrate.clear_temporal_target(victim);
        substrate.temporal_link_mut(id).unwrap().target = None;
    }
    if let Some(next) = Simulation::temporal_link(substrate, id).and_then(|link| link.next) {
        if let Some(peer) = substrate.temporal_link_mut(next)
            && peer.prev == Some(id)
        {
            peer.prev = None;
        }
        release_reference(substrate, next, true, visited, callbacks);
    }
    if let Some(prev) = Simulation::temporal_link(substrate, id).and_then(|link| link.prev) {
        if let Some(peer) = substrate.temporal_link_mut(prev)
            && peer.next == Some(id)
        {
            peer.next = None;
        }
        release_reference(substrate, prev, true, visited, callbacks);
    }
    substrate.temporal_clear_fields(id);
    if idle && before.target.is_some() {
        callbacks.push(id);
    }
}

#[test]
fn release_order_matches_recursive_reference_for_partial_and_cross_linked_chains() {
    let rules = RuleSet::empty_for_test();
    // Empty intermediates, self-links, one-way branches, missing neighbours,
    // a cycle whose forward walk changes the head's prev, and a missing head.
    for case in 0..7 {
        for idle_head in [false, true] {
            let mut sim = Simulation::with_seed(6);
            for id in 1..=6 {
                sim.substrate.entities.insert(GameEntity::test_default(
                    id,
                    "LINK",
                    "Americans",
                    2,
                    3,
                ));
            }
            chain(&mut sim, rules, 6, &[1, 2, 3, 4, 5], 41);
            let substrate = &mut sim.substrate;
            let head = match case {
                0 => 3,
                1 => {
                    substrate.temporal_link_mut(2).unwrap().target = None;
                    substrate.temporal_link_mut(4).unwrap().target = None;
                    1
                }
                2 => {
                    substrate.temporal_link_mut(2).unwrap().next = Some(2);
                    substrate.temporal_link_mut(2).unwrap().prev = Some(2);
                    2
                }
                3 => {
                    substrate.temporal_link_mut(3).unwrap().next = Some(99);
                    substrate.temporal_link_mut(1).unwrap().prev = Some(98);
                    3
                }
                4 => {
                    substrate.temporal_link_mut(2).unwrap().next = Some(4);
                    substrate.temporal_link_mut(4).unwrap().prev = Some(5);
                    2
                }
                5 => {
                    substrate.temporal_link_mut(5).unwrap().next = Some(1);
                    substrate.temporal_link_mut(1).unwrap().prev = Some(5);
                    substrate.temporal_link_mut(1).unwrap().target = None;
                    1
                }
                _ => 99,
            };
            let mut expected = substrate.clone();
            let mut calls = Vec::new();
            release_reference(&mut expected, head, idle_head, &mut Vec::new(), &mut calls);
            let _ = take_idle_trace();
            if idle_head {
                temporal_clear_linked_list(substrate, head, rules, &mut FrameEffects::default());
            } else {
                temporal_release_chain_no_idle(
                    substrate,
                    head,
                    rules,
                    &mut FrameEffects::default(),
                );
            }
            assert_eq!(
                take_idle_trace(),
                calls,
                "case={case} idle_head={idle_head}"
            );
            for id in 1..=6 {
                assert_eq!(
                    substrate.entities.get(id).unwrap().temporal,
                    expected.entities.get(id).unwrap().temporal,
                    "case={case} id={id}",
                );
                assert_eq!(
                    substrate.entities.get(id).unwrap().is_warped_out(),
                    expected.entities.get(id).unwrap().is_warped_out(),
                );
            }
            // A second notification cannot fire an idle for a released link.
            temporal_clear_linked_list(substrate, head, rules, &mut FrameEffects::default());
            assert!(take_idle_trace().is_empty());
        }
    }
}

#[test]
fn long_temporal_cycle_releases_on_a_small_stack_in_unwind_order() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut sim = Simulation::with_seed(5);
            let count = 8192;
            let target = count + 1;
            for id in 1..=target {
                sim.substrate.entities.insert(GameEntity::test_default(
                    id,
                    "FIRER",
                    "Americans",
                    3,
                    4,
                ));
            }
            let attackers: Vec<_> = (1..=count).collect();
            let rules = RuleSet::empty_for_test();
            chain(&mut sim, rules, target, &attackers, 10);
            sim.substrate.temporal_link_mut(count).unwrap().next = Some(1);
            sim.substrate.temporal_link_mut(1).unwrap().prev = Some(count);
            sim.substrate.temporal_link_mut(2).unwrap().target = None;

            let _ = take_idle_trace();
            let started = std::time::Instant::now();
            temporal_clear_linked_list(&mut sim.substrate, 1, rules, &mut FrameEffects::default());

            eprintln!(
                "temporal cycle nodes={count} cleanup_us={}",
                started.elapsed().as_micros()
            );
            assert_eq!(head_of(&sim, target), None);
            assert!(!entity(&sim, target).is_warped_out());
            for &id in &attackers {
                assert!(entity(&sim, id).temporal.references().next().is_none());
            }
            assert!(
                take_idle_trace()
                    .into_iter()
                    .eq((1..=count).rev().filter(|&id| id != 2))
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn trigger_online_is_independent_of_temporal_and_corrupt_chain_clear_does_not_restore_it() {
    let rules = rules();
    let mut sim = sim(0x6162);
    let building = spawn(&mut sim, &rules, "GACNST", "Americans", 12, 10);
    let cleg = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 10);
    let other = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 12);
    let mut effects = FrameEffects::default();
    assert!(sim.go_building_offline(building, &rules, &mut effects));
    assert!(!entity(&sim, building).is_warped_out());
    sim.temporal_initiate_warp(cleg, Some(building), &rules, None, &mut effects);
    assert!(!entity(&sim, building).building_online());
    assert!(sim.go_building_online(building, &rules, &mut effects));
    assert!(entity(&sim, building).building_online());
    assert!(
        entity(&sim, building).is_warped_out(),
        "452260 has no Temporal gate"
    );
    let saved = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "Independent online", 0);
    let mut loaded = crate::sim::snapshot::GameSnapshot::load(&saved)
        .unwrap()
        .sim;
    loaded.restore_after_snapshot_load().unwrap();
    loaded.resolve_type_handles(&rules);
    assert!(entity(&loaded, building).building_online());
    assert!(entity(&loaded, building).is_warped_out());
    crate::sim::world::Simulation::temporal_let_go(
        &mut sim.substrate,
        &mut sim.houses,
        &mut sim.power_states,
        cleg,
        rules.ares_form(),
    );
    assert!(
        entity(&sim, building).building_online(),
        "71AC3D forces on without normal callbacks"
    );
    sim.temporal_initiate_warp(cleg, Some(building), &rules, None, &mut effects);
    //71A76B's exceptional head-with-predecessor branch calls71ADE0, which
    //clears278/270 but never calls452210 or writes House dirty flags.
    sim.substrate.temporal_link_mut(other).unwrap().target = Some(building);
    sim.substrate.temporal_link_mut(cleg).unwrap().prev = Some(other);
    sim.temporal_update_head(cleg, &rules, None, &mut effects);
    assert!(!entity(&sim, building).is_warped_out());
    assert!(!entity(&sim, building).building_online());
}

/// Issue #2231. `TemporalClass::Update`'s erase clears a bunkered target's
/// bunker: `0x0071AA90` calls `BuildingClass::ClearBunker` (`0x00459470`)
/// when the erased object's bunker link (`+0x2E4`) names a building, before
/// FreeSlaves (`0x0071AA95`). A stock warp never holds an installed unit —
/// the Temporal arm of the detonation (`0x0046946B..0x004694A5`) retargets
/// the firer at its bunker — so the chain is admitted by fixture ([`chain`]);
/// the erase itself is the production head update. After it the walls are
/// down (one walls-down anim and sound), both links clear and the bunker
/// runtime idles; without the call the UnInit safety net clears the links
/// but leaves the walls up.
#[test]
fn erasing_a_bunkered_tank_clears_its_bunker() {
    use crate::sim::docking::bunker_install::{BunkerRuntime, BunkerState};

    let rules = rules();
    let (mut sim, _grid) = arena(11, &rules);
    let bunker = spawn(&mut sim, &rules, "NATBNK", "Americans", 10, 10);
    let tank = spawn(&mut sim, &rules, "HTNK", "Americans", 11, 10);
    let cleg = spawn(&mut sim, &rules, "CLEG", "Russians", 12, 10);
    if let Some(building) = sim.substrate.entities.get_mut(bunker) {
        building.building.bunker_runtime = Some(BunkerRuntime::idle());
    }
    // Occupied walls, as UpdateBunker's install leaves them.
    crate::sim::docking::bunker_link::install_bunker_link(
        &mut sim.substrate,
        &sim.interner,
        &mut sim.lifecycle_outputs,
        &mut sim.sound_events,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        sim.session.binary_frame(),
        bunker,
        tank,
        &rules,
    );
    crate::sim::docking::bunker_link::emit_bunker_wall_anim(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &sim.building_upgrade_art_names,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.fog,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &mut sim.bunker_wall_events,
        &mut sim.expiry_listeners,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &sim.power_states,
        &mut sim.alpha_shapes,
        bunker,
        true,
        &rules,
    );
    assert_eq!(entity(&sim, bunker).bunker.occupant(), Some(tank));
    assert_eq!(
        entity(&sim, tank).bunker.link(),
        crate::sim::docking::bunker_link::BunkerLink::Installed(bunker)
    );
    sim.sound_events.clear_for_test();

    // One step of Damage 8 erases (Strength is not consulted; the chain's
    // remaining warp is the fixture's).
    chain(&mut sim, &rules, tank, &[cleg], 8);
    sim.temporal_update_head(cleg, &rules, None, &mut FrameEffects::default());

    assert!(erased(&sim, tank), "the bunkered tank is erased");
    let building = entity(&sim, bunker);
    assert_eq!(building.bunker.occupant(), None);
    assert_eq!(
        building
            .building
            .bunker_runtime
            .map(|runtime| runtime.state()),
        Some(BunkerState::Idle)
    );
    assert_eq!(
        sim.bunker_wall_events
            .iter()
            .filter(|event| !event.up && event.building_id == bunker)
            .count(),
        1,
        "one walls-down anim on the erase"
    );
    assert_eq!(
        sim.sound_events
            .iter()
            .filter(|event| matches!(event, SimSoundEvent::BunkerWallsDown { .. }))
            .count(),
        1,
        "ClearBunker plays the walls-down sound once"
    );
}

/// GetFireError `0x006FC5D5`: only Temporal shots may hit a warped target.
/// A GI ordered onto the warped tank fires nothing and loses the target; the
/// tank takes no damage.
#[test]
fn only_temporal_fire_reaches_a_warped_target() {
    use crate::sim::command::{Command, CommandEnvelope};
    let rules = rules();
    let (mut sim, grid) = arena(14, &rules);
    let tank = spawn(&mut sim, &rules, "HTNK", "Americans", 13, 10);
    let cleg = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 10);
    let gi = spawn(&mut sim, &rules, "E1", "Russians", 13, 13);
    sim.temporal_initiate_warp(
        cleg,
        Some(tank),
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    );
    // Use the registered human sender for this synthetic cross-House order;
    // keep the actor House AI-controlled and preserve the frame-tail timing.
    let owner = sim.interner.intern("Americans");
    sim.queue_command(CommandEnvelope::new(
        owner,
        sim.session.tick() + 1,
        Command::Attack {
            attacker_id: gi,
            target_id: tank,
        },
    ));
    for _ in 0..40 {
        let commands = sim.take_due_commands();
        sim.advance_tick(&commands, Some(&rules), Some(&grid), None, 33);
    }
    assert_eq!(head_of(&sim, tank), Some(cleg), "still warped");
    assert_eq!(entity(&sim, tank).health.current(), 400);
    assert!(
        entity(&sim, gi)
            .attack_target
            .target()
            .is_none_or(|attack| attack != crate::sim::combat::TargetKind::Entity(tank)),
        "the illegal target is dropped"
    );
}

/// A snapshot taken mid-warp restores the chain and the head.
#[test]
fn a_warp_in_progress_survives_a_snapshot() {
    let rules = rules();
    let mut sim = sim(13);
    let tank = spawn(&mut sim, &rules, "HTNK", "Americans", 12, 10);
    let a = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 10);
    let b = spawn(&mut sim, &rules, "CLEG", "Russians", 10, 11);
    sim.temporal_initiate_warp(
        a,
        Some(tank),
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    );
    sim.temporal_initiate_warp(
        b,
        Some(tank),
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    );
    sim.temporal_update_head(
        a,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    );
    // This fixture now supplies native navigation. Load retains its base rows
    // but reconstructs the hierarchy only at the map-authority restore seam.
    // Provide the empty overlay owner that the production seam requires.
    let terrain = sim.map.resolved_terrain.as_ref().unwrap().clone();
    sim.map.overlay_grid = Some(crate::sim::overlay_grid::OverlayGrid::new(
        terrain.width(),
        terrain.height(),
    ));
    let overlays = crate::rules::overlay_types::OverlayTypeRegistry::empty();
    sim.restore_map_authority_after_snapshot_load(&rules, &overlays, None)
        .expect("publish fixture map authority");
    // A load restarts the Scenario stream from Seed0; put the source there too.
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    let saved_hash = sim.state_hash();
    let bytes = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "temporal", 0);
    let mut restored = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .expect("snapshot")
        .sim;
    retain_process_state_for_load(
        &mut restored.substrate.raw_cell_occupation,
        &mut restored.session,
        &mut restored.main_rng,
        &mut restored.mapgen_rng,
        &mut restored.map.resolved_terrain,
        &mut restored.map.shared_cell_dummy,
        crate::sim::world::SnapshotProcessState::Live(&sim),
    );
    restored
        .restore_after_snapshot_load()
        .expect("temporal links resolve");
    restored.rebuild_caches_after_load(
        terrain,
        crate::sim::pathfinding::terrain_speed::TerrainSpeedConfig::default(),
        &rules,
    );
    restored
        .restore_map_authority_after_snapshot_load(&rules, &overlays, None)
        .expect("restore fixture map authority and navigation");
    let hash = restored.state_hash();
    assert_eq!(
        hash,
        saved_hash,
        "the admitted load restores the hash; saved owners {:?}; restored owners {:?}",
        sim.hash_owner_diagnostics_for_test(),
        restored.hash_owner_diagnostics_for_test(),
    );
    assert_eq!(
        restored.substrate.entities.get(tank).unwrap().temporal,
        entity(&sim, tank).temporal
    );
    assert_eq!(
        restored.substrate.entities.get(a).unwrap().temporal,
        entity(&sim, a).temporal
    );
    assert_ne!(
        {
            let mut other = restored;
            crate::sim::world::Simulation::temporal_let_go(
                &mut other.substrate,
                &mut other.houses,
                &mut other.power_states,
                b,
                rules.ares_form(),
            );
            other.state_hash()
        },
        hash,
        "the chain is hashed"
    );
}

/// The freeze's `Set_Destination(0, 1)` ends the Foot's path
/// (`UnitClass::Set_Destination @ 0x00741970` resets the path head), so a
/// tank warped mid-drive and released does not resume its order.
#[test]
fn a_released_mover_does_not_resume_its_order() {
    use crate::sim::command::{Command, CommandEnvelope};
    let rules = rules();
    let (mut sim, grid) = arena(24, &rules);
    let tank = spawn(&mut sim, &rules, "HTNK", "Americans", 4, 16);
    let cleg = spawn(&mut sim, &rules, "CLEG", "Russians", 4, 26);
    let owner = sim.interner.intern("Americans");
    let step = |sim: &mut Simulation| {
        let commands = sim.take_due_commands();
        sim.advance_tick(&commands, Some(&rules), Some(&grid), None, 33);
    };
    sim.queue_command(CommandEnvelope::new(
        owner,
        sim.session.tick() + 1,
        Command::Move {
            entity_id: tank,
            target_rx: 28,
            target_ry: 16,
        },
    ));
    for _ in 0..40 {
        step(&mut sim);
    }
    assert_eq!(
        crate::sim::movement::motion_query::is_moving(entity(&sim, tank)),
        Some(true),
        "under way"
    );
    sim.temporal_initiate_warp(
        cleg,
        Some(tank),
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    );
    for _ in 0..10 {
        step(&mut sim);
    }
    assert_eq!(
        entity(&sim, tank).navigation.nav_com(),
        None,
        "the order ends"
    );
    let frozen_at = entity(&sim, tank).position.rx();
    crate::sim::world::Simulation::temporal_let_go(
        &mut sim.substrate,
        &mut sim.houses,
        &mut sim.power_states,
        cleg,
        rules.ares_form(),
    );
    for _ in 0..150 {
        step(&mut sim);
    }
    let tank_entity = entity(&sim, tank);
    assert!(
        crate::sim::movement::motion_query::is_moving(&tank_entity) != Some(true),
        "no order resumed"
    );
    assert!(
        tank_entity.position.rx() <= frozen_at + 1,
        "it finishes at most its current track: {} from {frozen_at}",
        tank_entity.position.rx()
    );
}

/// A flat 32x32 clear map with its playfield, zones and path grid.
fn arena(seed: u64, rules: &RuleSet) -> (Simulation, crate::sim::pathfinding::PathGrid) {
    let mut sim = sim(seed);
    // Native Houses construct all stock Supers before object placement; these
    // synthetic arenas do not run the production scenario bootstrap.
    for owner in sim.houses.order().to_vec() {
        for name in &rules.super_weapon_order {
            let id = sim.interner.intern(name);
            sim.super_weapons
                .map_mut_for_test()
                .entry(owner)
                .or_default()
                .insert(
                    id,
                    crate::sim::superweapon::SuperWeaponInstance::new(
                        id,
                        owner,
                        sim.session.binary_frame() as i32,
                    ),
                );
        }
    }
    let grid = crate::sim::arena_fixture::flat_arena(&mut sim, rules);
    (sim, grid)
}

#[test]
#[ignore = "exhaustive differential over three directed links, target presence and head policy"]
fn each_short_temporal_graph_has_the_same_unwind_and_remaining_links() {
    let rules = RuleSet::empty_for_test();
    let mut seed = Simulation::with_seed(89);
    for id in 1..=4 {
        seed.substrate
            .entities
            .insert(GameEntity::test_default(id, "LINK", "Americans", 2, 3));
    }
    chain(&mut seed, rules, 4, &[1, 2, 3], 41);
    // Relabel the initial node to 1. Every directed edge may point at
    // any of 1..=3, including itself, or be absent. The seven examples
    // above separately cover pointers to non-existent objects.
    let mut events = 0usize;
    for encoding in 0..65536u32 {
        let mut actual = seed.substrate.clone();
        let mut bits = encoding;
        let mut edge = || {
            let value = bits & 3;
            bits >>= 2;
            (value != 0).then_some(u64::from(value))
        };
        for id in 1..=3 {
            let link = actual.temporal_link_mut(id).unwrap();
            link.prev = edge();
            link.next = edge();
            if encoding & (1u32 << (11 + id)) == 0 {
                link.target = None;
            }
        }
        let idle = encoding & 0x8000 != 0;
        let mut expected = actual.clone();
        let mut calls = Vec::new();
        release_reference(&mut expected, 1, idle, &mut Vec::new(), &mut calls);
        events += calls.len();
        let _ = take_idle_trace();
        clear_linked_list_walk(&mut actual, 1, idle);
        assert_eq!(take_idle_trace(), calls, "encoding={encoding}");
        for id in 1..=4 {
            let left = actual.entities.get(id).unwrap();
            let right = expected.entities.get(id).unwrap();
            assert_eq!(left.temporal, right.temporal, "encoding={encoding} id={id}");
            assert_eq!(
                left.is_warped_out(),
                right.is_warped_out(),
                "encoding={encoding} id={id}"
            );
        }
    }
    assert!(events > 0);
    eprintln!("TEMPORAL_DIFFERENTIAL encodings=65536 callbacks={events}");
}
