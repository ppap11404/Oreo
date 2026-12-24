use super::*;
use crate::sim::world::Simulation;

/// An all-berserk selection's left release follows the best object's
/// class rung: Infantry NoMove (`0x0051F05E`, cell `0x0051FAAB`), Unit
/// NoMove over an object (`0x007403EB`) but 0 on the ground
/// (`0x007404B0`), JumpJet infantry 0 on the ground, and Aircraft 0
/// (`0x00417D7C`). The best is the nearest berserk object.
#[test]
fn an_all_berserk_click_follows_the_best_objects_class() {
    use LeftRelease::{Dispatch, Nothing, Select};
    let rules =
        crate::rules::ruleset::RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
            "[InfantryTypes]\n0=GI\n1=JUMPJET\n[VehicleTypes]\n0=MTNK\n\
             [AircraftTypes]\n0=ORCA\n[GI]\nStrength=125\n\
             [JUMPJET]\nStrength=125\nJumpJet=yes\n[MTNK]\nStrength=300\n\
             [ORCA]\nStrength=200\n",
        ))
        .unwrap();
    let mut sim = Simulation::new();
    let owner = sim.intern("Americans");
    let mut spawn = |kind: &str, rx: u16, berserk: bool| {
        let id = sim
            .spawn_object(kind, "Americans", rx, 5, 0, &rules)
            .unwrap();
        sim.entity_mut_for_test(id)
            .unwrap()
            .berserk
            .set_active_for_test(berserk);
        id
    };
    let gi = spawn("GI", 3, true);
    let jumpjet = spawn("JUMPJET", 4, true);
    let tank = spawn("MTNK", 6, true);
    let orca = spawn("ORCA", 8, true);
    let friend = spawn("GI", 10, false);
    let over_friend = HoverTargetKindWithId {
        kind: HoverTargetKind::FriendlyUnit,
        stable_id: friend,
    };
    let click = |selection: &[u64], hover: Option<&HoverTargetKindWithId>, cell| {
        berserk_selection_click(&sim, &rules, selection, hover, cell, owner)
    };
    assert_eq!(click(&[gi], None, (3, 5)), Dispatch);
    assert_eq!(click(&[gi], Some(&over_friend), (3, 5)), Dispatch);
    assert_eq!(click(&[jumpjet], None, (3, 5)), Nothing);
    assert_eq!(click(&[jumpjet], Some(&over_friend), (3, 5)), Dispatch);
    assert_eq!(click(&[tank], None, (3, 5)), Nothing);
    assert_eq!(click(&[tank], Some(&over_friend), (3, 5)), Dispatch);
    assert_eq!(click(&[orca], None, (3, 5)), Nothing);
    assert_eq!(click(&[orca], Some(&over_friend), (3, 5)), Select);
    // Equal rank 0: the object nearer the clicked cell decides.
    assert_eq!(click(&[tank, gi], None, (3, 5)), Dispatch);
    assert_eq!(click(&[gi, tank], None, (6, 5)), Nothing);
    // 0 over an object already selected does nothing (`0x004ABE0B`).
    sim.entity_mut_for_test(friend)
        .unwrap()
        .seldom
        .selection
        .set_selected_for_test(true);
    assert_eq!(
        berserk_selection_click(&sim, &rules, &[orca], Some(&over_friend), (3, 5), owner),
        Nothing
    );
}

/// The Ivan's self-bomb gate counts the whole selection (`[0xA8ECC8]`):
/// a calm Ivan clicked with a berserk escort still bombs himself, though
/// he is the only object that can send the order.
#[test]
fn the_ivan_self_bomb_gate_counts_the_whole_selection() {
    let rules =
        crate::rules::ruleset::RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
            "[InfantryTypes]\n0=IVAN\n[IVAN]\nStrength=100\nIvan=yes\n\
             AttackCursorOnFriendlies=yes\nBombable=yes\nPrimary=IvanBomber\n\
             [IvanBomber]\nRange=1.5\nProjectile=Invisible\nWarhead=IvanBomb\n\
             [Invisible]\nInviso=yes\n[IvanBomb]\nIvanBomb=yes\n",
        ))
        .unwrap();
    let mut sim = Simulation::new();
    sim.resolve_type_handles(&rules);
    let americans = sim.intern("Americans");
    sim.houses_mut_for_test()
        .register(crate::sim::house_state::HouseState::new(
            americans, 0, None, false, 0, 10,
        ));
    // The rung is a human player's (`0x007003ED`).
    sim.session_mut_for_test()
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(americans));
    let ivan = sim
        .spawn_object("IVAN", "Americans", 3, 5, 0, &rules)
        .unwrap();
    assert!(friendly_ivans(&sim, &rules, &[ivan], 1, ivan, false, None).is_empty());
    assert_eq!(
        friendly_ivans(&sim, &rules, &[ivan], 2, ivan, false, None),
        [(ivan, FriendlyIvanAction::Bomb)]
    );
}

/// The retail modifier map, one row per chord. Ctrl force-fires, Alt forces
/// a move, Ctrl+Shift is attack move and Ctrl+Alt is guard area.
#[test]
fn modifier_map_matches_retail_chords() {
    // (ctrl, shift, alt) -> verb
    assert_eq!(
        resolve_order_modifiers(false, false, false),
        OrderModifier::Normal
    );
    assert_eq!(
        resolve_order_modifiers(true, false, false),
        OrderModifier::ForceFire
    );
    assert_eq!(
        resolve_order_modifiers(false, false, true),
        OrderModifier::ForceMove
    );
    assert_eq!(
        resolve_order_modifiers(true, true, false),
        OrderModifier::AttackMove
    );
    assert_eq!(
        resolve_order_modifiers(true, false, true),
        OrderModifier::GuardArea
    );
    assert_eq!(
        resolve_order_modifiers(false, true, false),
        OrderModifier::Shift
    );
    // The chord test reads the raw key state, so a held Alt does not defeat
    // attack move, and Shift outranks Alt without Ctrl.
    assert_eq!(
        resolve_order_modifiers(true, true, true),
        OrderModifier::AttackMove
    );
    assert_eq!(
        resolve_order_modifiers(false, true, true),
        OrderModifier::Shift
    );
}

/// Each order speaks the voice slot of the mission it commits, and missions
/// with no dedicated slot fall to the VoiceSpecialAttack default branch.
#[test]
fn order_voice_key_follows_the_committed_mission() {
    // A self-click's deploy, unload or deploy-fire is the Unload mission.
    for command in [
        Command::DeployMcv { entity_id: 1 },
        Command::ToggleInfantryDeploy { entity_id: 1 },
        Command::UnloadPassengers { transport_id: 1 },
    ] {
        assert_eq!(order_voice_key(&command), Some("VoiceDeploy"));
    }
    assert_eq!(
        order_voice_key(&Command::Move {
            entity_id: 1,
            target_rx: 0,
            target_ry: 0,
        }),
        Some("VoiceMove")
    );
    // Attack-move commits through the Move voice slot, not the Attack one.
    assert_eq!(
        order_voice_key(&Command::AttackMove {
            entity_id: 1,
            target: None,
            destination: Some(crate::sim::combat::TargetKind::Cell(0, 0)),
        }),
        Some("VoiceMove")
    );
    assert_eq!(
        order_voice_key(&Command::Attack {
            attacker_id: 1,
            target_id: 2,
        }),
        Some("VoiceAttack")
    );
    assert_eq!(
        order_voice_key(&Command::clicked_mission(
            1,
            crate::sim::mission::MissionType::Harvest,
            TargetKind::Cell(0, 0)
        )),
        Some("VoiceHarvest")
    );
    assert_eq!(
        order_voice_key(&Command::clicked_mission(
            1,
            crate::sim::mission::MissionType::Enter,
            TargetKind::Entity(2)
        )),
        Some("VoiceEnter")
    );
    assert_eq!(
        order_voice_key(&Command::CaptureBuilding {
            engineer_id: 1,
            target_building_id: 2,
        }),
        Some("VoiceCapture")
    );
    // Area guard and sabotage have no slot of their own.
    assert_eq!(
        order_voice_key(&Command::Guard {
            entity_id: 1,
            target: None,
        }),
        Some("VoiceSpecialAttack")
    );
    assert_eq!(
        order_voice_key(&Command::PlantC4 {
            attacker_id: 1,
            target_building_id: 2,
        }),
        Some("VoiceSpecialAttack")
    );
}

#[test]
fn a_loaded_bio_reactor_self_click_and_hover_cursor_offer_unload() {
    let rules =
        crate::rules::ruleset::RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
            "[BuildingTypes]\n0=YAPOWR\n[YAPOWR]\nStrength=1000\n\
             InfantryAbsorb=yes\nPassengers=5\n",
        ))
        .expect("Bio Reactor input rules");
    let mut sim = Simulation::new();
    sim.resolve_type_handles(&rules);
    let owner = sim.intern("Americans");
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(owner));
    let reactor = sim
        .spawn_object_limbo_at_height("YAPOWR", "Americans", 10, 10, 0, 0, &rules)
        .expect("Bio Reactor builds");
    let mut cargo = crate::sim::passenger::PassengerCargo::new(5, 0.0);
    cargo.board_forced_chain(&[(99, 1.0)]);
    sim.entity_mut_for_test(reactor)
        .unwrap()
        .set_passenger_role_for_test(crate::sim::passenger::PassengerRole::transport(cargo));
    let hover = HoverTargetKindWithId {
        kind: HoverTargetKind::FriendlyStructure,
        stable_id: reactor,
    };

    let command = self_click_command(&sim, &rules, None, owner, &[reactor], Some(&hover), false);
    let cursor = crate::app::input::cursor::capability_cursor_for_hover(
        &sim,
        &[reactor],
        Some(reactor),
        &hover,
        Some(&rules),
        None,
        crate::app::input::context_order::OrderModifier::Normal,
        false,
        false,
        &mut Default::default(),
    );

    assert_eq!(
        command,
        Some(Command::UnloadPassengers {
            transport_id: reactor
        })
    );
    assert_eq!(cursor, crate::app::types::CursorFeedbackKind::Deploy);
}

#[test]
fn move_together_preserves_mixed_clicks_and_keeps_each_drawn_point() {
    use crate::app::input::state::MatchInputState;
    use crate::sim::command::{
        Command, CommandEnvelope, CommandRecord, MegaMissionOrder, MegaMissionRecord,
        MegaMissionTarget, MoveTogetherRecord,
    };
    let targets = [(11_u64, 10_u16), (18, 12), (31, 14)];
    let feedback = targets.map(|(entity_id, target_rx)| {
        CommandEnvelope::new(
            Default::default(),
            82,
            Command::Move {
                entity_id,
                target_rx,
                target_ry: 9,
            },
        )
    });
    let mut encoded = targets.map(|(id, x)| {
        let mut record = CommandRecord::encode(0, 0, 81, &[]).unwrap();
        MegaMissionRecord {
            house_id: 0,
            frame: 81,
            source_id: id as i32,
            order: MegaMissionOrder::Move {
                target_x: x as i16,
                target_y: 9,
            },
            auxiliary: MegaMissionTarget::Null,
        }
        .write_into(&mut record)
        .unwrap();
        CommandEnvelope::synchronized(record, 82)
    });
    let original = encoded.clone();
    let mut input = MatchInputState::new(Default::default());
    assert!(!orders::coordinate_moves(
        &mut input,
        &mut encoded,
        &feedback,
        |id| id == 18
    ));
    assert_eq!(encoded, original);
    assert!(orders::coordinate_moves(
        &mut input,
        &mut encoded,
        &feedback,
        |id| id != 18
    ));
    let decode = |order: &CommandEnvelope| {
        let Command::SynchronizedRecord { record } = &order.payload else {
            panic!("expected a synchronized move");
        };
        MoveTogetherRecord::decode(record).unwrap()
    };
    let group = decode(&encoded[0]).group;
    for (order, (id, x)) in encoded.iter().zip(targets) {
        let move_order = decode(order);
        assert_eq!(move_order.actor, id as u32);
        assert_eq!(move_order.group, group);
        assert_eq!(move_order.destination, (x, 9));
        assert_eq!(order.execute_tick, 82);
    }
    // Same first member and execution tick, but a second click.
    let mut second = original;
    assert!(orders::coordinate_moves(
        &mut input,
        &mut second[..2],
        &feedback[..2],
        |_| true
    ));
    assert_ne!(decode(&second[0]).group, group);
    assert_eq!(decode(&second[0]).group, decode(&second[1]).group);
}
