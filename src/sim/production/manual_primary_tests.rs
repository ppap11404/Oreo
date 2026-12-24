//! Manual primary Event17 / Building448160 and its retained-state consumers.
//! Original evidence: tools/spatial_oracle/building_manual_primary.md.

use super::*;
use crate::rules::ruleset::RuleSet;
use crate::sim::command::Command;
use crate::sim::house_state::HouseState;
use crate::sim::world::Simulation;
use crate::sim::world::decode_native_command_record;
use crate::sim::world::encode_planning_order_record;
use crate::sim::world::intern_rule_type_ids;
fn retail_factories() -> Option<(RuleSet, Simulation, u64, u64)> {
    let retail = crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")?;
    let rules = retail.rules;
    let mut sim = Simulation::with_seed(0x0044_8160);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    let owner = sim.intern("Americans");
    let side = rules.country_side_index("Americans").unwrap().0;
    let mut house = HouseState::new(owner, side, Some(owner), true, 50_000, 10);
    house.project_country_mults(&rules, &sim.interner);
    sim.houses.register(house);
    sim.session.set_current_house_for_test(Some(owner));
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    let first = sim.spawn_object("GAWEAP", "Americans", 6, 6, 0, &rules)?;
    let second = sim.spawn_object("GAWEAP", "Americans", 20, 6, 0, &rules)?;
    assert!(sim.production.is_primary_factory(first));
    assert!(!sim.production.is_primary_factory(second));
    Some((rules, sim, first, second))
}

#[test]
fn primary_flag_survives_limbo_until_physical_disposal() {
    let Some((_rules, mut sim, first, second)) = retail_factories() else {
        return;
    };
    sim.uninit(first);
    assert!(
        sim.substrate
            .entities
            .get(first)
            .unwrap()
            .lifecycle
            .in_limbo()
    );
    assert!(
        sim.production.is_primary_factory(first),
        "Limbo preserves +3D3"
    );
    sim.process_pending_delete();
    assert!(!sim.substrate.entities.contains(first));
    assert!(
        !sim.production.is_primary_factory(first),
        "the primary flag must not outlive the physically disposed Building"
    );
    assert!(
        !sim.production.is_primary_factory(second),
        "disposal does not elect a replacement"
    );
}

#[test]
fn stale_primary_events_preserve_then_toggle_each_limbo_peer_flag() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hasher;

    let Some((rules, mut sim, first, second)) = retail_factories() else {
        return;
    };
    // This is the original Event17 receiver's accepted retained-state domain.
    // A common retail producer of an already-primary limbo peer is not claimed.
    sim.techno_limbo_with_rules(first, &rules);
    let toggle = |sim: &mut Simulation, entity_id| {
        assert!(sim.apply_command(
            "Americans",
            &Command::TogglePrimaryFactory { entity_id },
            Some(&rules)
        ));
    };
    toggle(&mut sim, second);
    assert!(sim.production.is_primary_factory(first));
    assert!(sim.production.is_primary_factory(second));
    // Full snapshot load reseeds the unsaved Scenario stream to zero.
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    // Compare this owner across full graph registration. Derived navigation
    // and the process RNG streams have their own native load policies.
    let primary_hash = |sim: &Simulation| {
        let mut hasher = DefaultHasher::new();
        sim.production.hash_primary_factories(&mut hasher);
        hasher.finish()
    };
    let retained_hash = primary_hash(&sim);
    let bytes = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "", 0);
    let mut restored = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .unwrap()
        .sim;
    assert!(restored.production.is_primary_factory(first));
    assert!(restored.production.is_primary_factory(second));
    restored
        .restore_after_snapshot_load()
        .expect("canonical retained Building graph restores");
    assert!(restored.production.is_primary_factory(first));
    assert!(restored.production.is_primary_factory(second));
    assert_eq!(primary_hash(&restored), retained_hash);
    toggle(&mut restored, first);
    assert!(!restored.production.is_primary_factory(first));
    assert!(restored.production.is_primary_factory(second));
    toggle(&mut restored, first);
    assert!(restored.production.is_primary_factory(first));
    assert!(!restored.production.is_primary_factory(second));
}

/// Building448070/448160 group primaries by raw Factory and Naval, so a raw
/// `Factory=Unit` (1) building keeps its own flag beside raw UnitType (40).
#[test]
fn raw_factory_values_form_their_own_primary_groups() {
    let rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(
        "[Countries]\n0=Americans\n[Sides]\nGDI=Americans\n\
         [BuildingTypes]\n0=WEAP\n1=UNITFAC\n\
         [WEAP]\nFactory=UnitType\nOwner=Americans\n\
         [UNITFAC]\nFactory=Unit\nOwner=Americans\n",
    ))
    .unwrap();
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 0x0044_8070);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let ids = [(4, "WEAP"), (10, "UNITFAC"), (16, "UNITFAC")].map(|(x, kind)| {
        sim.spawn_object(kind, "Americans", x, 4, 0, &rules)
            .unwrap()
    });
    let primary = |sim: &Simulation| ids.map(|id| sim.production.is_primary_factory(id));
    assert_eq!(primary(&sim), [true, true, false], "Unlimbo's 448070");
    assert!(can_select_factory_primary(
        &sim.substrate.entities,
        &sim.interner,
        &sim.production,
        &rules,
        ids[2]
    ));
    assert!(sim.apply_command(
        "Americans",
        &Command::TogglePrimaryFactory { entity_id: ids[2] },
        Some(&rules)
    ));
    assert_eq!(
        primary(&sim),
        [true, false, true],
        "448160 clears raw-1 peers"
    );
}

#[test]
fn primary_event_failed_building_resolution_preserves_a_live_units_plan() {
    let Some((rules, mut sim, _first, _second)) = retail_factories() else {
        return;
    };
    let owner = sim.interner.get("Americans").unwrap();
    let unit = sim
        .spawn_object("MTNK", "Americans", 6, 20, 0, &rules)
        .unwrap();
    let record = encode_planning_order_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        owner,
        &Command::Move {
            entity_id: unit,
            target_rx: 12,
            target_ry: 20,
        },
        None,
    )
    .unwrap();
    let planned = decode_native_command_record(
        &sim.substrate.entities,
        &sim.session,
        &sim.houses,
        &record,
        0,
    )
    .unwrap();
    assert!(sim.apply_command("Americans", &planned.payload, Some(&rules)));
    let paths = sim.planning_paths(owner);
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].actor_id, unit);
    assert_eq!(paths[0].cells, vec![(12, 20)]);
    let before = sim.state_hash();
    // Event4C718F resolves Building first; failed RTTI yields NULL to6386E0,
    // whose6386E8..63882A null arm must not detach this live Foot's plan.
    assert!(!sim.apply_command(
        "Americans",
        &Command::TogglePrimaryFactory { entity_id: unit },
        Some(&rules)
    ));
    assert_eq!(sim.state_hash(), before);
    let retained = sim.planning_paths(owner);
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].actor_id, unit);
    assert_eq!(retained[0].cells, paths[0].cells);
    assert_eq!(retained[0].loop_start, paths[0].loop_start);
    assert_eq!(retained[0].editing, paths[0].editing);
}
