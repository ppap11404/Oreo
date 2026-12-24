//! Crash, the Fly fall and its impact, and the crash smoke against the
//! original executable (`tools/spatial_oracle/aircraft_crash.json`).

use super::Simulation;
use crate::map::entities::EntityCategory;
use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
/// The native Unit receiver is supplied and makes no RNG draws or effect
/// births. An empty receiver boundary isolates the same two Detonate tails:
/// real constructor -> scatter/light/Anim -> Release, without claiming the
/// full Unit-death callback is represented by an empty cell. The actual TELE
/// integration test above that boundary covers damage, credit and expiry.
// Vanilla goldens: Phobos skips the Inviso scatter (`0x469AC1` ->
// `0x469AF0`) and scatters each animation itself, which shifts the stream.

/// `0x004DAD10..0x004DAD59`: the crash edge plays `VoiceCrashing=` for an
/// owner `HouseClass::IsHumanPlayer @ 0x0050B6F0` admits, which in campaign
/// includes a `PlayerControl=` house that is not `IsHuman` (`0x0050B703`), as
/// an unfiltered positional `PlayAt @ 0x007509E0`.
#[test]
fn campaign_player_controlled_house_hears_voice_crashing() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[AircraftTypes]\n0=ORCA\n[ORCA]\nStrength=150\nVoiceCrashing=OrcaFalls\n",
    ))
    .unwrap();
    let mut orca = crate::sim::game_entity::GameEntity::test_default_of_category(
        1,
        "ORCA",
        "Americans",
        10,
        10,
        EntityCategory::Aircraft,
    );
    orca.crash.set_crashing_for_test(true);
    let mut sim = Simulation::with_seed(0);
    sim.interner = crate::sim::intern::test_interner();
    let mut house = crate::sim::house_state::HouseState::new(orca.owner(), 0, None, false, 0, 10);
    house.set_player_control_for_test(true);
    sim.houses.register(house);
    sim.substrate.entities.insert(orca);
    Simulation::crash_edge_sounds(
        &sim.interner,
        &mut sim.substrate,
        &mut sim.sound_events,
        &sim.session,
        &sim.houses,
        1,
        &rules,
    );
    assert!(sim.sound_events.iter().any(|event| matches!(
        event,
        super::SimSoundEvent::VocAt { sound_id, audible_to: None, .. } if sound_id.name_in(&rules) == "OrcaFalls"
    )));
}
