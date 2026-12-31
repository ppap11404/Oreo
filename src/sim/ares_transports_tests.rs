use super::*;
use crate::rules::ini_parser::IniFile;
use crate::sim::house_state::HouseState;

const RULES: &str = "\
[InfantryTypes]
0=INIT
1=E1
2=E2
[VehicleTypes]
0=TRNS
1=OPENT
[BuildingTypes]
0=NABNKR
1=ARMORY
[Guard]
Rate=.030
[INIT]
Strength=100
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[E1]
Strength=125
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[E2]
Strength=125
Speed=4
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[TRNS]
Strength=300
Speed=6
Passengers=3
InitialPayload.Types=E1,E2
InitialPayload.Nums=2
Locomotor={4A582741-9839-11D1-B709-00A024DDAFD1}
[OPENT]
Strength=300
Speed=6
Passengers=1
OpenTopped=yes
InitialPayload.Types=E1
Locomotor={4A582741-9839-11D1-B709-00A024DDAFD1}
[NABNKR]
Strength=500
TechLevel=1
CanBeOccupied=yes
MaxNumberOccupants=5
InitialPayload.Types=E1,TRNS
InitialPayload.Nums=4
[ARMORY]
Strength=500
Armory=yes
Passengers=5
";

const ART: &str = "[NABNKR]\nFoundation=2x2\n[ARMORY]\nFoundation=2x2\n";

fn rules() -> RuleSet {
    RuleSet::from_ini_with_fixed_art_for_test(
        &crate::sim::arena_fixture::clear_ground_ini(RULES),
        &IniFile::from_str(ART),
    )
    .expect("transport rules")
}

/// The flat arena with the computer YuriCountry and the human Americans.
fn arena(rules: &RuleSet) -> Simulation {
    let mut sim = Simulation::with_seed(0x43C10);
    for (name, side, human) in [("YuriCountry", 2, false), ("Americans", 0, true)] {
        let id = sim.interner.intern(name);
        sim.houses
            .register(HouseState::new(id, side, None, human, 0, 10));
    }
    let _ = crate::sim::arena_fixture::flat_arena(&mut sim, rules);
    sim
}

fn spawn(sim: &mut Simulation, rules: &RuleSet, kind: &str, owner: &str, rx: u16, ry: u16) -> u64 {
    sim.spawn_object_at_height(kind, owner, rx, ry, 0, 0, rules)
        .unwrap_or_else(|| panic!("{kind} spawns"))
}

/// CreateInitialPayload's Foot arm makes an `OpenTopped=` transport's
/// payload a rider through EnteredOpenTopped (Ares.dll 10043E65 ->
/// 10044880 -> 0x00710470), whose ResetOrdersToGuard (vt+0x3D0 at
/// 0x00710484) gives it Guard before it boards.
#[test]
fn an_open_topped_transport_payload_rides_on_guard() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = rules();
    let mut sim = arena(&rules);
    let transport = spawn(&mut sim, &rules, "OPENT", "Americans", 10, 10);
    let rider = sim
        .substrate
        .entities
        .get(transport)
        .unwrap()
        .passenger_role()
        .cargo()
        .unwrap()
        .passengers()[0];
    let mission = &sim.substrate.entities.get(rider).unwrap().mission;
    assert_eq!(
        mission.current().known(),
        Some(crate::sim::mission::MissionType::Guard)
    );
}

fn bunker_rules(empty_threat: i32) -> RuleSet {
    let mut ini = crate::sim::arena_fixture::clear_ground_ini(RULES);
    ini.merge(&IniFile::from_str(&format!(
        "[General]\nThreatPerOccupant=10\n\
         [Countries]\n0=Americans\n1=YuriCountry\n\
         [BuildingTypes]\n2=YARD\n\
         [YARD]\nStrength=1000\nOwner=Americans\nFactory=BuildingType\n\
         ConstructionYard=yes\nBaseNormal=yes\nAdjacent=2\nThreatPosed=0\n\
         [NABNKR]\nCost=500\nAdjacent=2\nOwner=Americans\nThreatPosed={empty_threat}\n\
         [E1]\nThreatPosed=0\nOccupier=yes\n"
    )));
    let art = IniFile::from_str(&format!("{ART}[YARD]\nFoundation=2x2\n"));
    RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).expect("initial garrison rules")
}

fn reveal_to_player(sim: &mut Simulation) {
    let player = sim.interner.get("Americans").unwrap();
    sim.session.set_current_house_for_test(Some(player));
    *sim.fog_mut_for_test() = crate::sim::vision::FogState::new(32, 32);
    sim.fog_mut_for_test()
        .mark_visible_for_owner(player, 10, 10);
}

fn assert_initial_garrison(sim: &mut Simulation, rules: &RuleSet, host: u64) {
    let enemy = sim.interner.get("YuriCountry").unwrap();
    let entities = sim.entities();
    let occupants = entities
        .get(host)
        .unwrap()
        .passenger_role()
        .occupants()
        .ids();
    assert_eq!(occupants.len(), 4);
    for (index, &id) in occupants.iter().enumerate() {
        assert!(!occupants[..index].contains(&id));
        let rider = entities.get(id).unwrap();
        assert!(rider.lifecycle.object_alive() && rider.lifecycle.in_limbo());
        assert_eq!(rider.passenger_role().inside_transport_id(), Some(host));
    }
    assert_eq!(entities.cached_spatial_threat(host), Some(40));
    assert_eq!(
        sim.houses[&enemy].spatial_threat_values().iter().max(),
        Some(&40)
    );
    let generation = sim.houses[&enemy].spatial_threat_generation();
    let count = entities.len();
    let rng = sim.scenario_rng.logical_state();
    let mut effects = FrameEffects::default();
    sim.create_ares_initial_payload(host, rules, &mut effects);
    sim.grand_opening(host, false, false, rules, None, &mut effects);
    assert_eq!(sim.entities().len(), count);
    assert_eq!(sim.scenario_rng.logical_state(), rng);
    assert_eq!(sim.houses[&enemy].spatial_threat_generation(), generation);
    assert_eq!(sim.entities().cached_spatial_threat(host), Some(40));
}

#[test]
fn initial_garrison_publishes_once_for_early_and_late_openings() {
    let _mode = crate::rules::ares_switch::read_ares_way(true);
    for empty_threat in [0, 7] {
        let rules = bunker_rules(empty_threat);
        for visible in [false, true] {
            let mut sim = arena(&rules);
            if visible {
                // The footprint's discovery opens it before the enclosing
                // Reveal has published any threat.
                reveal_to_player(&mut sim);
            }
            let enemy = sim.interner.get("YuriCountry").unwrap();
            let before = sim.houses[&enemy].spatial_threat_generation();
            let host = spawn(&mut sim, &rules, "NABNKR", "Americans", 10, 10);
            assert_initial_garrison(&mut sim, &rules, host);
            // A late opening replaces an already published 7 with 40. A
            // previously published zero also needs to become 40, but does
            // not itself change a grid cell.
            let expected = if !visible && empty_threat != 0 { 3 } else { 1 };
            assert_eq!(
                sim.houses[&enemy].spatial_threat_generation() - before,
                expected,
                "visible={visible}, empty threat={empty_threat}"
            );
        }
    }
}

#[test]
fn initial_garrison_map_structure_opens_at_most_once_on_discovery() {
    let _mode = crate::rules::ares_switch::read_ares_way(true);
    let rules = bunker_rules(0);
    let placements = crate::map::entities::parse_map_entities(
        &IniFile::from_str(
            "[Structures]\n0=Americans,NABNKR,256,10,10,0,None,0,0,1,0,0,None,None,None,0,1\n",
        ),
        4,
    );
    let mut sim = arena(&rules);
    reveal_to_player(&mut sim);
    let player = sim.interner.get("Americans").unwrap();
    let host = sim.next_stable_object_id();
    assert_eq!(sim.spawn_from_map(&placements, Some(&rules)), 1);
    // A second discovery must not repeat the payload of a map placement.
    sim.discover_techno(
        host,
        player,
        UninitContext::new(&rules).with_effects(&mut FrameEffects::default()),
    );
    assert_initial_garrison(&mut sim, &rules, host);
    sim.occupancy()
        .validate_memberships(sim.entities())
        .unwrap();
}

#[test]
fn initial_garrison_held_production_waits_for_opening_then_replaces_threat() {
    use crate::sim::production::{
        ProductionPlacement, complete_held_building_for_test, place_production_with_overlays,
    };

    let _mode = crate::rules::ares_switch::read_ares_way(true);
    let rules = bunker_rules(7);
    let mut sim = arena(&rules);
    let player = sim.interner.get("Americans").unwrap();
    let kind = sim.interner.intern("NABNKR");
    spawn(&mut sim, &rules, "YARD", "Americans", 8, 10);
    let host = complete_held_building_for_test(&mut sim, &rules, player, kind);
    assert_eq!(sim.entities().cached_spatial_threat(host), None);
    assert!(
        sim.entities()
            .get(host)
            .unwrap()
            .passenger_role()
            .occupants()
            .is_empty()
    );
    let mut effects = FrameEffects::default();
    place_production_with_overlays(
        &mut sim,
        &rules,
        player,
        ProductionPlacement::Building {
            type_id: kind.into(),
            cell: (10, 10),
        },
        Some(rules.overlay_registry()),
        &mut effects,
    )
    .unwrap();
    assert_eq!(sim.entities().cached_spatial_threat(host), Some(7));
    // Drive the real construction-completion callback, independently of
    // presentation frame timing.
    sim.grand_opening(host, false, false, &rules, None, &mut effects);
    assert_initial_garrison(&mut sim, &rules, host);
    sim.occupancy()
        .validate_memberships(sim.entities())
        .unwrap();
}
