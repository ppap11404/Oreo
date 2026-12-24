//! Executed original Super timer/flag controls, not a second charge model.
//!
//! `trigger_action_values.py --super-charge` runs 6CC1E0 and the
//! concrete constructor/Grant/Suspend/AI histories on the identified retail
//! executable. The retained corpus bounds the instance state and three RNG
//! streams; its cameo stage and native timer-vector allocation are presentation
//! observations, not simulation state added by these tests.

use super::*;
use crate::sim::house_state::HouseState;
#[test]
fn pending_house_tech_tree_tail_is_hashed_and_saved() {
    let mut sim = Simulation::with_seed(0);
    let owner = sim.interner.intern("Confederation");
    sim.houses
        .register(HouseState::new(owner, 2, None, false, 0, 10));
    assert!(sim.houses.get_mut(&owner).unwrap().take_tech_recheck());
    let clean_hash = sim.state_hash();
    sim.houses.request_house_tech_tree_recheck(owner);
    let dirty_hash = sim.state_hash();
    assert_ne!(dirty_hash, clean_hash);
    let bytes = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "pending-super-recheck", 0);
    let mut restored = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .unwrap()
        .sim;
    assert_eq!(restored.state_hash(), dirty_hash);
    assert!(restored.houses.get_mut(&owner).unwrap().take_tech_recheck());
    assert!(!restored.houses.get_mut(&owner).unwrap().take_tech_recheck());
    assert_eq!(restored.state_hash(), clean_hash);
}
