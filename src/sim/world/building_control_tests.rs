//! Building virtual+A0 and Object Select's state-admission prefix.
//!
//! Steam gamemd: original44F5C0,455DA0,50B730 and5F4520..5F45A0.
//! Corpus: tools/procedural_drawing_oracle/factory_destination.py --control.
//! Prepared live state, not constructor/INI execution or full UI selection.

use super::*;
use crate::sim::house_state::HouseState;
use crate::sim::world::shroud_refresh::human_player_client_set;
use crate::sim::world::sim_state_access::install_session_admission;
#[test]
fn native_player_identity_is_independent_of_the_discovery_policy() {
    use crate::sim::scenario_session::ScenarioGameMode::{Campaign, Skirmish};

    let mut sim = Simulation::new();
    let player = sim.intern("Americans");
    sim.houses
        .register(HouseState::new(player, 0, None, true, 0, 1));
    sim.session.set_current_house_for_test(Some(player));
    let scripted = sim.intern("Russians");
    let mut house = HouseState::new(scripted, 1, None, false, 0, 1);
    house.set_player_control_for_test(true);
    sim.houses.register(house);

    let campaign = Campaign
        .stock_rule_policy(None)
        .with_uses_campaign_discovery(false)
        .with_counts_player_control_as_human(false);
    install_session_admission(
        &mut sim.session,
        &mut sim.mapgen_rng,
        Campaign,
        None,
        campaign,
    );
    assert!(house_is_human_player(&sim.session, &sim.houses, scripted));
    assert_eq!(
        *human_player_client_set(&sim.session, &sim.houses, &sim.reveal_viewers, scripted),
        [player]
    );

    let skirmish = Skirmish
        .stock_rule_policy(None)
        .with_uses_campaign_discovery(true);
    install_session_admission(
        &mut sim.session,
        &mut sim.mapgen_rng,
        Skirmish,
        None,
        skirmish,
    );
    assert!(!house_is_human_player(&sim.session, &sim.houses, scripted));
    assert!(
        human_player_client_set(&sim.session, &sim.houses, &sim.reveal_viewers, scripted)
            .is_empty()
    );
}
