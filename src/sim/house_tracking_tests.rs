//! Tests for the house counts. `native_tracking_corpus` compares against
//! `tools/spatial_oracle/house_tracking.json`, produced by running the
//! original Add_Tracking and Remove_Tracking under Unicorn.

use crate::map::entities::EntityCategory;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::house_state::HouseState;
use crate::sim::intern::InternedId;
use crate::sim::world::Simulation;

const RULES: &str = "\
[InfantryTypes]
0=GI
1=GID
[VehicleTypes]
0=TANK
1=TANKI
2=TANKD
3=BOAT
4=TRANSPORT
5=HARV
[AircraftTypes]
0=PLANE
1=PLANED
[BuildingTypes]
0=BLDG
1=BLDGI
2=BLDGD
3=B1X1
4=BGAT
5=BOTHER
6=PAD
[GI]
Strength=100
[GID]
Strength=100
DontScore=yes
[TANK]
Strength=300
[TANKI]
Strength=300
Insignificant=yes
[TANKD]
Strength=300
DontScore=yes
[BOAT]
Strength=300
Naval=yes
[TRANSPORT]
Strength=300
Naval=yes
Passengers=3
[HARV]
Strength=300
ResourceGatherer=yes
[PLANE]
Strength=200
[PLANED]
Strength=200
DontScore=yes
[BLDG]
Strength=500
[BLDGI]
Strength=500
Insignificant=yes
[BLDGD]
Strength=500
DontScore=yes
[B1X1]
Strength=500
UndeploysInto=TANK
[BGAT]
Strength=500
UndeploysInto=HARV
[BOTHER]
Strength=500
UndeploysInto=TANK
[PAD]
Strength=500
Helipad=yes
NumberOfDocks=4
";

const ART: &str = "[BLDG]\nFoundation=2x2\n[BLDGI]\nFoundation=2x2\n\
    [BLDGD]\nFoundation=2x2\n[B1X1]\nFoundation=1x1\n\
    [BGAT]\nFoundation=2x2\n[BOTHER]\nFoundation=2x2\n[PAD]\nFoundation=2x2\n";

fn one_house() -> (Simulation, RuleSet, InternedId) {
    let rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(RULES),
        &IniFile::from_str(ART),
    )
    .unwrap();
    let mut sim = Simulation::with_seed(3);
    let house = sim.interner.intern("Americans");
    sim.houses
        .register(HouseState::new(house, 0, None, true, 0, 10));
    (sim, rules, house)
}

/// TechnoClass::ChangeOwner moves the tracking (`0x007015DE`, `0x007015E6`)
/// and, only for an object on the map, the on-map counts (`0x0070159D`,
/// `0x0070178E`, both behind the InLimbo test).
#[test]
fn change_owner_moves_the_counts() {
    let (mut sim, rules, first) = one_house();
    let second = sim.interner.intern("Russians");
    sim.houses
        .register(HouseState::new(second, 1, None, false, 0, 10));
    let on_map = sim
        .spawn_object_at_height("TANK", "Americans", 10, 10, 0, 0, &rules)
        .unwrap();
    let in_limbo = sim
        .spawn_object_limbo_at_height("TANK", "Americans", 14, 10, 0, 0, &rules)
        .unwrap();
    let counts = |sim: &Simulation, house| {
        let tracking = sim.houses[&house].tracking();
        (tracking.units_for_test(), tracking.active_for_test().0)
    };
    assert_eq!(counts(&sim, first), (2, 1));

    sim.change_owner(on_map, second);
    assert_eq!(
        (counts(&sim, first), counts(&sim, second)),
        ((1, 0), (1, 1))
    );
    sim.change_owner(in_limbo, second);
    assert_eq!(
        (counts(&sim, first), counts(&sim, second)),
        ((0, 0), (2, 1))
    );
}

/// An unrelated retirement cannot suppress later registrations.
#[test]
fn retiring_one_object_does_not_block_a_later_off_map_registration() {
    let (mut sim, rules, house) = one_house();
    let dead = sim
        .spawn_object_at_height("TANK", "Americans", 10, 10, 0, 0, &rules)
        .unwrap();
    sim.uninit_with_rules(dead, &rules);
    sim.flush_pending_delete();
    let tank = sim
        .spawn_object_at_height("TANK", "Americans", 14, 10, 0, 0, &rules)
        .unwrap();
    let tank_type = sim.substrate.entities.get(tank).unwrap().type_ref();
    sim.techno_limbo_with_rules(tank, &rules);
    assert_eq!(
        sim.houses[&house]
            .tracking()
            .count_owned_present_and_limboed(EntityCategory::Unit, tank_type),
        1,
    );
}

/// A Helipad's `NumberOfDocks=` join its house's AirportDocks (`+0x2D4`) at
/// its first Grand_Opening (`0x004463C0`), not at a capture's; a capture
/// moves them, the old house unclamped (`0x00448B4C`, `0x00449229`); its
/// Limbo takes them back, clamped at zero (`0x00445946..0x00445988`).
#[test]
fn a_helipads_docks_follow_its_opening_capture_and_limbo() {
    let (mut sim, rules, first) = one_house();
    let second = sim.interner.intern("Russians");
    sim.houses
        .register(HouseState::new(second, 1, None, false, 0, 10));
    let docks = |sim: &Simulation| {
        (
            sim.houses[&first].tracking().airport_docks(),
            sim.houses[&second].tracking().airport_docks(),
        )
    };
    let pad = sim
        .spawn_object_at_height("PAD", "Americans", 10, 10, 0, 0, &rules)
        .unwrap();
    assert_eq!(docks(&sim), (4, 0));
    let add_docks = |sim: &mut Simulation, house, docks| {
        sim.houses.get_mut(&house).unwrap().add_airport_docks(docks);
    };
    add_docks(&mut sim, first, -3);
    sim.change_owner_with_rules(
        pad,
        second,
        &rules,
        None,
        &mut crate::sim::world::FrameEffects::default(),
    );
    assert_eq!(docks(&sim), (-3, 4));
    add_docks(&mut sim, second, -2);
    sim.uninit_with_rules(pad, &rules);
    assert_eq!(docks(&sim), (-3, 0));
}

/// `Add_Tracking`'s `+0x2E8` and `+0x2F4` (`0x004FF72E`, `0x004FF7F3`): the
/// vehicles, with a 1x1 undeployer counted among them (`0x004FF78B`), and the
/// infantry; `Remove_Tracking` takes each back.
#[test]
fn vehicle_and_infantry_totals_follow_tracking() {
    let (mut sim, rules, house) = one_house();
    let ids: Vec<u64> = ["TANK", "GI", "BLDG", "B1X1", "PLANE"]
        .iter()
        .enumerate()
        .map(|(n, kind)| {
            sim.spawn_object_at_height(kind, "Americans", 10 + 4 * n as u16, 10, 0, 0, &rules)
                .unwrap_or_else(|| panic!("{kind} spawns"))
        })
        .collect();
    let tracking = sim.houses[&house].tracking();
    assert_eq!(tracking.vehicles(), 2, "the tank and the 1x1 undeployer");
    assert_eq!(tracking.infantry(), 1);
    assert_eq!(tracking.buildings(), 1);
    // Remove_Tracking runs from the destructor at the pending-delete drain.
    for id in ids {
        sim.uninit_with_rules(id, &rules);
    }
    sim.flush_pending_delete();
    let tracking = sim.houses[&house].tracking();
    assert_eq!((tracking.vehicles(), tracking.infantry()), (0, 0));
}

#[test]
fn naval_tracking_uses_unit_naval_and_exact_zero_passengers() {
    // Native4FF8AD..4FF8C6 /4FF6B5..4FF6CE: any nonzero signed
    // Passengers excludes a Naval Unit; a unit-like Building never joins navy.
    let rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(
            "[VehicleTypes]\n0=BOAT\n1=TRANSPORT\n2=NEGATIVE\n3=IGNORED\n4=UNSCORED\n\
             [BuildingTypes]\n0=DEPLOYED\n\
             [BOAT]\nStrength=100\nNaval=yes\n\
             [TRANSPORT]\nStrength=100\nNaval=yes\nPassengers=3\n\
             [NEGATIVE]\nStrength=100\nNaval=yes\nPassengers=-1\n\
             [IGNORED]\nStrength=100\nNaval=yes\nInsignificant=yes\n\
             [UNSCORED]\nStrength=100\nNaval=yes\nDontScore=yes\n\
             [DEPLOYED]\nStrength=100\nNaval=yes\nUndeploysInto=BOAT\n",
        ),
        &IniFile::from_str("[DEPLOYED]\nFoundation=1x1\n"),
    )
    .unwrap();
    assert_eq!(rules.object("NEGATIVE").unwrap().passengers, -1);
    let mut sim = Simulation::new();
    let owner = sim.interner.intern("Americans");
    sim.houses
        .register(HouseState::new(owner, 0, None, true, 0, 10));
    let ids: Vec<_> = [
        "BOAT",
        "TRANSPORT",
        "NEGATIVE",
        "IGNORED",
        "UNSCORED",
        "DEPLOYED",
    ]
    .into_iter()
    .map(|kind| {
        sim.spawn_object_limbo_at_height(kind, "Americans", 10, 10, 0, 0, &rules)
            .unwrap()
    })
    .collect();
    let tracking = sim.houses[&owner].tracking();
    assert_eq!(
        (tracking.vehicles(), tracking.navy(), tracking.buildings()),
        (4, 1, 0)
    );
    for id in ids {
        sim.uninit_with_rules(id, &rules);
    }
    sim.flush_pending_delete();
    let tracking = sim.houses[&owner].tracking();
    assert_eq!(
        (tracking.vehicles(), tracking.navy(), tracking.buildings()),
        (0, 0, 0)
    );
}

/// `BuildingClass::ChangeOwner` (`0x00448C9A..0x00448CD6`): only a
/// Construction Yard taken from a human player (`0x0050B6F0`) cancels that
/// player's current building placement.
#[test]
fn a_captured_human_construction_yard_cancels_placement() {
    use crate::sim::world::{FrameEffects, LifecycleOutput};
    let rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(
            "[BuildingTypes]\n0=YARD\n1=PLANT\n[YARD]\nConstructionYard=yes\n[PLANT]\n",
        ),
        &IniFile::from_str("[YARD]\nFoundation=2x2\n[PLANT]\nFoundation=2x2\n"),
    )
    .unwrap();
    let mut sim = Simulation::with_seed(3);
    let human = sim.interner.intern("Americans");
    let computer = sim.interner.intern("Russians");
    sim.houses
        .register(HouseState::new(human, 0, None, true, 0, 10));
    sim.houses
        .register(HouseState::new(computer, 1, None, false, 0, 10));
    sim.session.set_current_house_for_test(Some(human));
    let [yard, plant] = [("YARD", 10), ("PLANT", 14)].map(|(kind, rx)| {
        sim.spawn_object_at_height(kind, "Americans", rx, 10, 0, 0, &rules)
            .unwrap()
    });
    let capture = |sim: &mut Simulation, id, to| {
        sim.lifecycle_outputs.clear_for_test();
        sim.change_owner_with_rules(id, to, &rules, None, &mut FrameEffects::default());
        sim.lifecycle_outputs
            .as_slice()
            .iter()
            .copied()
            .filter(|output| matches!(output, LifecycleOutput::ConstructionYardCaptured { .. }))
            .collect::<Vec<_>>()
    };
    assert!(capture(&mut sim, plant, computer).is_empty());
    assert_eq!(
        capture(&mut sim, yard, computer),
        [LifecycleOutput::ConstructionYardCaptured { owner: human }]
    );
    assert!(
        capture(&mut sim, yard, human).is_empty(),
        "a computer's yard"
    );
}

#[test]
fn returning_visible_cell_retires_only_the_actors_actually_charged_to_a_house() {
    let (mut sim, rules, first) = one_house();
    let other = sim.interner.intern("Russians");
    sim.houses
        .register(HouseState::new(other, 1, None, false, 0, 10));
    let parked = sim
        .spawn_object_at_height("TANK", "Americans", 10, 10, 0, 0, &rules)
        .unwrap();
    let waiting = sim
        .spawn_object_limbo_at_height("TANK", "Americans", 14, 10, 0, 0, &rules)
        .unwrap();
    let ty = sim.entities().get(parked).unwrap().type_ref();
    let counts = |s: &Simulation| {
        [first, other].map(|owner| {
            s.houses[&owner]
                .tracking()
                .count_owned_present_and_limboed(EntityCategory::Unit, ty)
        })
    };
    assert_eq!(counts(&sim), [1, 0]);
    sim.techno_limbo_with_rules(parked, &rules);
    assert_eq!(counts(&sim), [1, 0]);
    sim.change_owner(waiting, other);
    assert_eq!(
        counts(&sim),
        [1, 0],
        "unplaced objects have no off-map claim"
    );
    sim.uninit_with_rules(waiting, &rules);
    assert_eq!(counts(&sim), [1, 0]);
    sim.change_owner(parked, other);
    assert_eq!(counts(&sim), [0, 1]);
    sim.uninit_with_rules(parked, &rules);
    assert_eq!(counts(&sim), [0, 0]);
    sim.uninit_with_rules(parked, &rules);
    assert_eq!(counts(&sim), [0, 0]);
}

#[test]
fn returning_visible_cell_seeded_passenger_consumes_its_claim_on_first_placement() {
    let (mut sim, rules, first) = one_house();
    let mut effects = crate::sim::world::FrameEffects::default();
    let waiting = sim
        .spawn_object_limbo_at_height("TANK", "Americans", 14, 10, 0, 0, &rules)
        .unwrap();
    let ty = sim.entities().get(waiting).unwrap().type_ref();
    let count = |s: &Simulation| {
        s.houses[&first]
            .tracking()
            .count_owned_present_and_limboed(EntityCategory::Unit, ty)
    };
    assert_eq!(count(&sim), 0);
    // The map reader seeds concealed passengers without a previous Reveal.
    crate::sim::house_tracking::finish_map_tracking(
        &sim.substrate.entities,
        &mut sim.substrate.off_map_tracking,
        &mut sim.houses,
        true,
    );
    assert_eq!(count(&sim), 1);
    assert_eq!(
        sim.reveal_constructed_object_at_height(
            waiting,
            14,
            10,
            0,
            0,
            crate::sim::world::PlacementEvidence::EvaluateMark,
            &rules,
            &mut effects
        ),
        Some(waiting)
    );
    assert_eq!(count(&sim), 1);
    sim.uninit_with_rules(waiting, &rules);
    assert_eq!(count(&sim), 0);
}

#[test]
fn direct_cargo_disposal_only_releases_the_discarded_seeded_passenger() {
    let (mut sim, rules, owner) = one_house();
    let mut effects = crate::sim::world::FrameEffects::default();
    let [first, second] = [14, 16].map(|x| {
        sim.spawn_object_limbo_at_height("TANK", "Americans", x, 10, 0, 0, &rules)
            .unwrap()
    });
    let ty = sim.entities().get(first).unwrap().type_ref();
    let count = |s: &Simulation| {
        s.houses[&owner]
            .tracking()
            .count_owned_present_and_limboed(EntityCategory::Unit, ty)
    };
    crate::sim::house_tracking::finish_map_tracking(
        &sim.substrate.entities,
        &mut sim.substrate.off_map_tracking,
        &mut sim.houses,
        true,
    );
    sim.auto_death_objects.register(first);
    sim.auto_death_objects.register(second);
    assert_eq!(count(&sim), 2);
    assert!(sim.discard_constructed_limbo(first, &rules, &mut effects));
    assert!(!sim.entities().contains(first));
    assert_eq!(count(&sim), 1);
    assert_eq!(sim.auto_death_objects.registered(), &[second]);
    assert!(!sim.discard_constructed_limbo(first, &rules, &mut effects));
    assert_eq!(count(&sim), 1);
    sim.uninit_with_rules(second, &rules);
    assert_eq!(count(&sim), 0);
    assert!(sim.auto_death_objects.is_empty());
}

#[test]
fn off_map_digest_distinguishes_equal_counts_with_different_claims() {
    let (mut sim, rules, _) = one_house();
    let mut spawn = |x| {
        sim.spawn_object_limbo_at_height("TANK", "Americans", x, 11, 0, 0, &rules)
            .unwrap()
    };
    let (a, b) = (spawn(14), spawn(16));
    let record = |s: &mut Simulation, id| {
        crate::sim::house_tracking::track_off_map(
            &s.substrate.entities,
            &mut s.substrate.off_map_tracking,
            &mut s.houses,
            id,
        );
    };
    let release = |s: &mut Simulation, id| {
        crate::sim::house_tracking::retire_off_map(
            &mut s.substrate.off_map_tracking,
            &mut s.houses,
            id,
        );
    };
    record(&mut sim, a);
    let initial = sim.state_hash();
    record(&mut sim, a);
    assert_eq!(sim.state_hash(), initial);
    release(&mut sim, a);
    record(&mut sim, b);
    assert_ne!(sim.state_hash(), initial);
    release(&mut sim, b);
    record(&mut sim, a);
    assert_eq!(sim.state_hash(), initial);
}
