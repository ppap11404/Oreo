//! A visible foundation runs DiscoveredByPlayer in CellPUT, before the
//! building has joined its House or published any spatial threat.

use super::{EntityCategory, FogState, LifecycleTestEvent, PlacementEvidence};
use crate::map::map_file::MapFile;
use crate::map::resolved_terrain::NativeCellQuery;
use crate::rules::ini_parser::IniFile;
use crate::sim::house_state::HouseState;
use crate::sim::house_threat::house_threat_at_cell;
use crate::sim::occupancy::BUILDING_OCCUPATION_BIT;
use crate::sim::scenario_session::ScenarioGameMode;
use crate::sim::trigger_runtime::{
    attach_object_trigger_tag, classify_map_triggers, initialize_trigger_definitions,
    object_has_trigger_tag, tag_dispatch_trace_for_test,
};
use crate::sim::vision::cell_is_shrouded;
use crate::sim::world::FrameEffects;
use crate::sim::world::entry_test_fixture::fixture_with_rules_and_fixed_art;

const CELLS: [(u16, u16); 4] = [(15, 15), (16, 15), (15, 16), (16, 16)];

#[derive(Clone, Copy, PartialEq, Eq)]
enum OnDiscovery {
    SetGlobal,
    Destroy,
    DestroyWithGarrison,
    Capture,
}

fn first_visible_put(threat: i32, action: OnDiscovery) {
    visible_put(threat, action, false);
}

fn visible_put(threat: i32, action: OnDiscovery, returning: bool) {
    let garrison = action == OnDiscovery::DestroyWithGarrison;
    let destroy = garrison || action == OnDiscovery::Destroy;
    let capture = action == OnDiscovery::Capture;
    let _mode = crate::rules::ares_switch::read_ares_way(garrison);
    let payload = if garrison {
        "CanBeOccupied=yes\nMaxNumberOccupants=2\nInitialPayload.Types=E1\nInitialPayload.Nums=2\n\
         [InfantryTypes]\n2=E1\n[E1]\nStrength=125\nSpeed=4\nThreatPosed=0\n\
         Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}\n"
    } else {
        ""
    };
    let (mut sim, rules, _) = fixture_with_rules_and_fixed_art(
        &format!(
            "[Countries]\n0=Americans\n1=Russians\n[Americans]\n[Russians]\n\
             [BuildingTypes]\n1=DEPOT\n[DEPOT]\nStrength=400\nArmor=none\n\
             ThreatPosed={threat}\n{payload}"
        ),
        &IniFile::from_str("[DEPOT]\nFoundation=2x2\n"),
    );
    let kind = rules.object("DEPOT").unwrap();
    assert_eq!(kind.foundation.dimensions(), (2, 2));
    assert_eq!(kind.threat_posed, threat);
    for (index, name) in ["Americans", "Russians"].iter().enumerate() {
        let house = sim.interner.intern(name);
        sim.houses.register(HouseState::new(
            house,
            index as u8,
            Some(house),
            index == 0,
            0,
            10,
        ));
    }
    let player = sim.interner.get("Americans").unwrap();
    let enemy = sim.interner.get("Russians").unwrap();
    sim.session.set_game_mode(ScenarioGameMode::Campaign);
    sim.session.set_current_house_for_test(Some(player));
    sim.fog = FogState::new(33, 33);
    sim.fog.ensure_viewer(player);
    sim.fog.ensure_viewer(enemy);

    // Capture runs a nested Mark(REMOVE) + Mark(PUT) on this same identity.
    let command = match action {
        OnDiscovery::Destroy | OnDiscovery::DestroyWithGarrison => "32,0,0",
        OnDiscovery::SetGlobal => "28,0,7",
        OnDiscovery::Capture => "14,0,0",
    };
    let text = format!(
        "[Map]\nTheater=TEMPERATE\nSize=0,0,2,1\nLocalSize=0,0,2,1\n\
         [IsoMapPack5]\n1=DwALABwBAAIA/////wAAABEAAA==\n\
         [Basic]\nNewINIFormat=4\n\
         [Triggers]\nSEE=Americans,<none>,See,0,1,1,1,0\n\
         [Events]\nSEE=1,4,0,0\n\
         [Actions]\nSEE=1,{command},0,0,0,0,A\n\
         [Tags]\nSEE_TAG=0,See,SEE\n"
    );
    let map = MapFile::from_bytes(text.as_bytes()).unwrap();
    initialize_trigger_definitions(
        &sim.session,
        &mut sim.trigger_runtime,
        &map,
        &Default::default(),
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
    sim.session.publish_started();
    let mut effects = FrameEffects::default();
    let id = sim
        .construct_object_limbo_at_height("DEPOT", "Russians", 15, 15, 0, 0, &rules, &mut effects)
        .unwrap();
    let riders = if garrison {
        sim.create_ares_initial_payload(id, &rules, &mut effects);
        let host = sim.entities().get(id).unwrap();
        let riders = host.passenger_role().occupants().ids().to_vec();
        assert_eq!(riders.len(), 2);
        riders
    } else {
        Vec::new()
    };
    // The first visit may be out of sight. Remove the structure without
    // destroying its garrison, then re-enter when the foundation is visible.
    let ty = sim.entities().get(id).unwrap().type_ref();
    let total = |sim: &super::Simulation, house| {
        sim.houses[&house]
            .tracking()
            .count_owned_present_and_limboed(EntityCategory::Structure, ty)
    };
    if returning {
        assert_eq!(
            sim.reveal_constructed_object_at_height(
                id,
                15,
                15,
                0,
                0,
                PlacementEvidence::EvaluateMark,
                &rules,
                &mut effects
            ),
            Some(id)
        );
        assert_eq!(total(&sim, enemy), 1);
        sim.techno_limbo_with_rules(id, &rules);
        let host = sim.entities().get(id).unwrap();
        assert!(host.in_limbo());
        assert_eq!(host.passenger_role().occupants().ids(), riders.as_slice());
        assert_eq!(total(&sim, enemy), 1);
        assert_eq!(total(&sim, player), 0);
    }
    let cells = NativeCellQuery::canonical(sim.map.resolved_terrain.as_ref().unwrap());
    for (x, y) in CELLS {
        sim.fog.mark_visible_for_owner(player, x, y);
        assert!(!cell_is_shrouded(&sim.fog, &cells, player, (x, y)));
    }
    attach_object_trigger_tag(
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.trigger_runtime,
        id,
        Some("SEE_TAG"),
    );
    assert!(object_has_trigger_tag(&sim.trigger_runtime, id));
    assert_eq!(sim.object_placement_scope_depth(), 0);
    let before = sim.entities().get(id).unwrap();
    assert!(before.in_limbo());
    assert!(!before.seldom.discovery.discovered_by_current_house());
    assert_eq!(
        sim.substrate.entities.cached_spatial_threat(id),
        returning.then_some(0)
    );
    sim.clear_lifecycle_test_events_for_test();
    let placed = sim.reveal_constructed_object_at_height(
        id,
        15,
        15,
        0,
        0,
        PlacementEvidence::EvaluateMark,
        &rules,
        &mut effects,
    );
    assert_eq!(
        tag_dispatch_trace_for_test(&sim.trigger_runtime)
            .iter()
            .filter(|row| row.1 == 4)
            .count(),
        1
    );
    let actor = sim.entities().get(id).unwrap();
    // Conceal can clear the current player's discovery bit on an AI owner.
    if !destroy {
        assert!(actor.seldom.discovery.discovered_by_current_house());
    }
    let mut released = 0;
    for rider in riders {
        let passenger = sim.entities().get(rider).unwrap();
        if returning && passenger.is_object_alive() {
            assert!(passenger.lifecycle.cell_marked());
            assert!(sim.occupancy().contains_entity(
                passenger.position.rx(),
                passenger.position.ry(),
                rider
            ));
            released += 1;
            assert!(!passenger.in_limbo());
            assert!(passenger.passenger_role().inside_transport_id().is_none());
            assert!(actor.passenger_role().occupants().ids().is_empty());
            continue;
        }
        assert!(sim.object_is_pending_delete(rider));
        assert!(!passenger.is_object_alive());
        assert!(passenger.in_limbo());
        assert!(!passenger.lifecycle.cell_marked());
        assert!(!sim.live_object_order_snapshot().contains(&rider));
        assert!(actor.passenger_role().occupants().ids().is_empty());
        for (x, y) in CELLS {
            assert!(!sim.occupancy().contains_entity(x, y, rider));
        }
    }
    assert_eq!(actor.is_object_alive(), !destroy);
    assert_eq!(actor.in_limbo(), destroy);
    assert_eq!(actor.lifecycle.cell_marked(), !destroy);
    assert_eq!(placed, (!destroy).then_some(id));
    for (x, y) in CELLS {
        let count = sim
            .occupancy()
            .get(x, y)
            .into_iter()
            .flat_map(|slots| slots.iter())
            .filter(|slot| slot.entity_id == id)
            .count();
        assert_eq!(count, usize::from(!destroy), "link {x},{y}");
        let bits = sim.substrate.raw_cell_occupation.ground_bits(x, y);
        assert_eq!(bits & BUILDING_OCCUPATION_BIT != 0, !destroy, "raw {x},{y}");
    }
    let marks = sim
        .lifecycle_test_events_for_test()
        .iter()
        .filter(|event| **event == LifecycleTestEvent::RawOccupationMarked)
        .count();
    // A previously placed host ejects the garrison through real exits.
    // These are independent infantry marks, not a building relink.
    assert_eq!(released, if returning && garrison { 2 } else { 0 });
    assert_eq!(marks, usize::from(!destroy) + released);
    assert!(
        !sim.lifecycle_test_events_for_test()
            .contains(&LifecycleTestEvent::RawOccupationCleared)
    );
    assert_eq!(sim.live_object_order_snapshot().contains(&id), !destroy);
    assert_eq!(sim.substrate.display.layer_of(id).is_some(), !destroy);
    let (owner, opponent) = if capture {
        (player, enemy)
    } else {
        (enemy, player)
    };
    assert_eq!(actor.owner(), owner);
    let active = |sim: &super::Simulation, house| {
        sim.houses[&house]
            .tracking()
            .active_count(EntityCategory::Structure, ty)
    };
    let at_site = |sim: &super::Simulation, house| {
        house_threat_at_cell(
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            house,
            (15, 15),
        )
        .unwrap()
    };
    assert_eq!(active(&sim, owner), i32::from(!destroy));
    assert_eq!(active(&sim, opponent), 0);

    assert_eq!(at_site(&sim, owner), 0);
    assert_eq!(at_site(&sim, opponent), if destroy { 0 } else { threat });
    assert_eq!(
        (total(&sim, owner), total(&sim, opponent)),
        (i32::from(!destroy), 0)
    );
    assert_eq!(
        sim.substrate.entities.cached_spatial_threat(id),
        if destroy {
            returning.then_some(0)
        } else {
            Some(threat)
        }
    );
    if !destroy {
        assert_eq!(sim.global_variables()[7], action == OnDiscovery::SetGlobal);
        sim.techno_limbo_with_rules(id, &rules);
        assert_eq!(sim.substrate.entities.cached_spatial_threat(id), Some(0));
        assert_eq!(at_site(&sim, opponent), 0);
        assert_eq!(active(&sim, owner), 0);
    }
}

#[test]
fn first_visible_cell_destroy_does_not_relink_a_zero_threat_building() {
    first_visible_put(0, OnDiscovery::Destroy);
}

#[test]
fn first_visible_cell_destroy_does_not_withdraw_unpublished_threat() {
    first_visible_put(24, OnDiscovery::Destroy);
}

#[test]
fn first_visible_cell_nonlethal_tag_finishes_one_placement_and_withdraws_once() {
    first_visible_put(0, OnDiscovery::SetGlobal);
    first_visible_put(24, OnDiscovery::SetGlobal);
}

#[test]
fn first_visible_cell_destroy_retires_the_unplaced_initial_garrison() {
    first_visible_put(7, OnDiscovery::DestroyWithGarrison);
}

#[test]
fn first_visible_cell_transfer_commits_a_single_replacement_mark_and_house_entry() {
    first_visible_put(24, OnDiscovery::Capture);
}

#[test]
fn returning_visible_cell_destroy_discharges_only_the_previous_limbo_claim() {
    visible_put(12, OnDiscovery::Destroy, true);
}

#[test]
fn returning_visible_cell_capture_redeems_the_old_owners_claim() {
    visible_put(12, OnDiscovery::Capture, true);
}

#[test]
fn returning_visible_cell_garrison_does_not_publish_before_placement() {
    visible_put(7, OnDiscovery::DestroyWithGarrison, true);
}

#[test]
fn returning_visible_cell_normal_placement_charges_each_claim_once() {
    visible_put(7, OnDiscovery::SetGlobal, true);
}
