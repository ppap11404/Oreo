//! Committed order voices through the production Simulation owner. Native
//! Capture708DC0/Enter709020/Harvest709060 fallback to Move708FC0; the
//! QueueMegaMission6FFCBD enable gate precedes the reached sound function.

use super::Simulation;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::rules::sound_ini::SoundRegistry;
use crate::sim::rng::trace_draws;
use crate::sim::world::network_commands::network_command_queues;
use crate::sim::world::selection_voice::deploy_voice_request;
use crate::sim::world::selection_voice::order_voice_request;
use crate::sim::world::selection_voice::selection_voice_request;
use crate::sim::world::sim_state_access::install_control_grants;
use crate::sim::world::sim_state_access::install_network_timing;
use crate::sim::world::sim_state_access::install_session_mode;
// Ares replaces VoiceAttack's choice (TechnoClass_SelectFiringVoice
// 1004B1D0, hook 0x7090A8): `ares_firing_voice_tiers_fall_through`.
#[test]
fn delegated_voice_follows_the_local_source_without_changing_the_shared_hash() {
    use crate::sim::control_authority::{ControlGrant, ControlGrantLevel};
    use crate::sim::scenario_session::ScenarioGameMode;

    let (mut sim, rules, actor) = scene_with_input(
        "VoiceSelect=Move\nVoiceMove=Move\nVoiceAttack=Attack\nVoiceDeploy=Enter\n",
        &serde_json::json!({"actor_owner": "other"}),
    );
    install_session_mode(&mut sim.session, &mut sim.mapgen_rng, ScenarioGameMode::Lan);
    install_network_timing(&mut sim.session, 10);
    network_command_queues(
        &sim.substrate.entities,
        &mut sim.session,
        &sim.houses,
        &mut sim.pending_commands,
        &mut sim.local_commands,
        &sim.dispatch_reserved_slots,
        &mut sim.frame_command_admissions,
        sim.replaying_recorded_commands,
    )
    .install_timing(0, std::num::NonZeroU8::new(5).unwrap(), [0, 1]);
    sim.session
        .install_shared_house_sources(vec![0, 0], Some(0));
    install_control_grants(
        &mut sim.session,
        &sim.houses,
        vec![ControlGrant {
            source: 0,
            house: 1,
            level: ControlGrantLevel::UnitsOnly,
        }],
    )
    .unwrap();
    let shared = sim.state_hash();

    let (selected, draws) = trace_draws(|| {
        selection_voice_request(
            &sim.substrate.entities,
            &sim.interner,
            &sim.session,
            &mut sim.main_rng,
            &sim.houses,
            &rules,
            actor,
            true,
        )
    });
    assert_eq!((selected, draws.len()), (Some("Move"), 1));
    let (moving, draws) = trace_draws(|| {
        order_voice_request(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &mut sim.main_rng,
            &sim.house_alliances,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            sim.map.overlay_grid.as_ref(),
            &rules,
            actor,
            "VoiceMove",
            None,
            true,
        )
    });
    assert_eq!((moving, draws.len()), (Some("Move"), 1));
    let (attacking, draws) = trace_draws(|| {
        order_voice_request(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &mut sim.main_rng,
            &sim.house_alliances,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            sim.map.overlay_grid.as_ref(),
            &rules,
            actor,
            "VoiceAttack",
            None,
            true,
        )
    });
    assert_eq!((attacking, draws.len()), (Some("Attack"), 1));
    let (deploying, draws) = trace_draws(|| {
        deploy_voice_request(
            &mut sim.substrate.entities,
            &sim.interner,
            &sim.session,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            sim.map.overlay_grid.as_ref(),
            &rules,
            actor,
            true,
        )
    });
    assert_eq!((deploying, draws.len()), (Some("Enter"), 0));
    assert_eq!(sim.state_hash(), shared);

    sim.session
        .install_shared_house_sources(vec![0, 0], Some(1));
    let (selected, draws) = trace_draws(|| {
        selection_voice_request(
            &sim.substrate.entities,
            &sim.interner,
            &sim.session,
            &mut sim.main_rng,
            &sim.houses,
            &rules,
            actor,
            true,
        )
    });
    assert_eq!((selected, draws.len()), (None, 0));
    let (moving, draws) = trace_draws(|| {
        order_voice_request(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &mut sim.main_rng,
            &sim.house_alliances,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            sim.map.overlay_grid.as_ref(),
            &rules,
            actor,
            "VoiceMove",
            None,
            true,
        )
    });
    assert_eq!((moving, draws.len()), (None, 1));
    assert_eq!(
        deploy_voice_request(
            &mut sim.substrate.entities,
            &sim.interner,
            &sim.session,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            sim.map.overlay_grid.as_ref(),
            &rules,
            actor,
            true
        ),
        None
    );
    assert_eq!(sim.state_hash(), shared);

    let neutral = sim.interner.get("Other").unwrap();
    sim.houses
        .get_mut(&neutral)
        .unwrap()
        .set_multiplay_passive_for_test(true);
    let (selected, draws) = trace_draws(|| {
        selection_voice_request(
            &sim.substrate.entities,
            &sim.interner,
            &sim.session,
            &mut sim.main_rng,
            &sim.houses,
            &rules,
            actor,
            true,
        )
    });
    assert_eq!((selected, draws.len()), (None, 1));
}

fn scene(body: &str) -> (Simulation, RuleSet, u64) {
    scene_with_input(body, &serde_json::json!({}))
}

fn scene_with_input(body: &str, input: &serde_json::Value) -> (Simulation, RuleSet, u64) {
    let ini = IniFile::from_str(&format!(
        "[InfantryTypes]\n0=ENGINEER\n[ENGINEER]\nStrength=100\n{body}"
    ));
    let mut rules = RuleSet::from_ini(&ini).unwrap();
    let native_sounds: String = input["voice_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_i64().filter(|id| *id >= 0))
        .enumerate()
        .map(|(index, id)| format!("Native{index}=Sound{id}\n"))
        .collect();
    let sounds = SoundRegistry::from_ini(&IniFile::from_str(&format!(
        "[SoundList]\n0=Move\n1=Enter\n2=Capture\n3=Harvest\n4=Attack\n5=Special\n{native_sounds}"
    )));
    rules.bind_type_sound_references(&ini, &sounds);
    scene_for_rules(
        rules,
        input,
        "ENGINEER",
        crate::map::entities::EntityCategory::Infantry,
    )
}

fn scene_for_rules(
    rules: RuleSet,
    input: &serde_json::Value,
    type_name: &str,
    category: crate::map::entities::EntityCategory,
) -> (Simulation, RuleSet, u64) {
    use crate::sim::combat::Health;
    use crate::sim::game_entity::GameEntity;
    use crate::sim::house_state::HouseState;

    let mut sim = Simulation::with_seed(input["seed"].as_u64().unwrap_or(1));
    let local = sim.interner.intern("Local");
    let other = sim.interner.intern("Other");
    let actor_owner = match input["actor_owner"].as_str().unwrap_or("local") {
        "local" => local,
        "other" => other,
        other => panic!("unknown native actor owner {other}"),
    };
    let type_ref = sim.interner.intern(type_name);
    sim.session.set_current_house_for_test(Some(local));
    sim.session.set_game_mode(
        crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(
            input["mode"].as_u64().unwrap_or(1) != 0,
        ),
    );
    sim.houses
        .register(HouseState::new(local, 0, None, true, 0, 10));
    let mut other_house = HouseState::new(
        other,
        1,
        None,
        input["other_human"].as_bool().unwrap_or(false),
        0,
        10,
    );
    other_house
        .set_player_control_for_test(input["other_player_control"].as_bool().unwrap_or(false));
    sim.houses.register(other_house);
    let id = 1;
    sim.substrate
        .entities
        .insert(GameEntity::new_at_frame_zero_for_test(
            id,
            0,
            0,
            0,
            0,
            actor_owner,
            Health::new(rules.object(type_name).unwrap().strength),
            type_ref,
            category,
            0,
            5,
            false,
        ));
    (sim, rules, id)
}

// Ares replaces VoiceAttack's choice (TechnoClass_SelectFiringVoice
// 1004B1D0, hook 0x7090A8): `ares_firing_voice_tiers_fall_through`.
/// Ares 3.0 TechnoClass_SelectFiringVoice (1004B1D0, hook 0x7090A8): an
/// elite unit without an elite override speaks its rookie override, with no
/// Main draw (stock draws from VoiceAttack instead).
#[test]
fn ares_firing_voice_tiers_fall_through() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    use crate::util::native_x87::NativeF32Bits;
    let (mut sim, rules, actor) = scene(
        "Primary=Gun\nVoicePrimaryWeaponAttack=Special\nVoiceAttack=Attack\n\
         [Gun]\nDamage=10\nWarhead=AP\n[AP]\nVerses=100%\n",
    );
    sim.substrate
        .entities
        .get_mut(actor)
        .unwrap()
        .veterancy
        .set_raw_for_test(NativeF32Bits::from_bits(2.0f32.to_bits()));
    let main = sim.main_rng.native_state_hex();
    assert_eq!(
        order_voice_request(
            &sim.substrate.entities,
            &sim.interner,
            &sim.terrain_objects,
            &sim.session,
            &mut sim.main_rng,
            &sim.house_alliances,
            &sim.houses,
            sim.map.resolved_terrain.as_ref(),
            sim.map.overlay_grid.as_ref(),
            &rules,
            actor,
            "VoiceAttack",
            None,
            true
        ),
        Some("Special")
    );
    assert_eq!(sim.main_rng.native_state_hex(), main);
}
