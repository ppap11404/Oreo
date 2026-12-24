//! Bounded original Unit737BA0/Object5F4EC0 admission and factory443C60
//! comparisons. The oracle executes the original class receivers; these tests
//! use the shared Rust Unlimbo and production-delivery owners. Supplied bridge
//! flags, caller pose and raw bytes are branch controls, not a bridge-loader
//! comparison. The composed factory/Door comparisons live in
//! techno_ai/building_missions/factory_unload_tests. Whole BuildingAI, legal
//! naval production, AStar continuation and the Scenario-inactive prerequisite
//! remain outside the compared boundaries.

use super::{PlacementEvidence, Simulation};
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::world::lifecycle::object_placement_scope_active;
use crate::sim::world::sim_state_access::rng_state;
fn in_scopes<R>(
    sim: &mut Simulation,
    depth: u32,
    operation: &mut impl FnMut(&mut Simulation) -> R,
) -> R {
    if depth == 0 {
        operation(sim)
    } else {
        sim.with_object_placement_scope(|sim| in_scopes(sim, depth - 1, operation))
    }
}

#[test]
fn nested_placement_scope_restores_the_caller_after_failed_reveal() {
    let rules = RuleSet::from_ini(&IniFile::from_str("")).unwrap();
    let mut sim = Simulation::new();
    let before = rng_state(&sim.scenario_rng, &sim.main_rng, &sim.mapgen_rng);
    sim.with_object_placement_scope(|sim| {
        assert!(object_placement_scope_active(
            sim.object_placement_scope.depth()
        ));
        let result = in_scopes(sim, 3, &mut |sim| {
            sim.reveal_constructed_object_at_height(
                999,
                0,
                0,
                0,
                0,
                PlacementEvidence::RejectedEarly,
                &rules,
                &mut crate::sim::world::FrameEffects::default(),
            )
        });
        assert!(result.is_none());
        assert!(
            object_placement_scope_active(sim.object_placement_scope.depth()),
            "retain the enclosing caller scope"
        );
    });
    assert!(!object_placement_scope_active(
        sim.object_placement_scope.depth()
    ));
    assert_eq!(
        rng_state(&sim.scenario_rng, &sim.main_rng, &sim.mapgen_rng),
        before
    );
}
