//! Native tactical action/display regressions, using stock rules and real weapon selection.
use super::*;
use crate::app::input::context_order::OrderModifier;
use crate::app::input::entity_pick::HoverTargetKindWithId;
use crate::rules::ruleset::RuleSet;
use crate::sim::house_state::HouseState;
use crate::sim::world::Simulation;

fn arena(rules: &RuleSet) -> Simulation {
    let mut sim = Simulation::new();
    for (name, side) in [("Americans", 0), ("Russians", 1)] {
        let owner = sim.intern(name);
        sim.houses_mut_for_test()
            .register(HouseState::new(owner, side, None, true, 0, 10));
    }
    let house = sim.interner().get("Americans");
    sim.session_mut_for_test().set_current_house_for_test(house);
    crate::sim::arena_fixture::flat_arena(&mut sim, rules);
    sim.intern_rule_type_ids(rules);
    sim.resolve_type_handles(rules);
    // The native corpus rows hover mapped ground; Foot's shroud wrapper
    // (`0x004DDE64..0x004DDEBE`) would rewrite their answers otherwise.
    let rows = sim.session().map_height();
    reveal_rows(&mut sim, house.unwrap(), rows);
    sim
}

/// The player's map shows rows `0..rows` and shrouds the rest.
fn reveal_rows(sim: &mut Simulation, owner: crate::sim::intern::InternedId, rows: u16) {
    let (width, height) = (sim.session().map_width(), sim.session().map_height());
    let fog = sim.fog_mut_for_test();
    *fog = crate::sim::vision::FogState::new(width, height);
    fog.reveal_cells_for_owner(
        owner,
        (0..width).flat_map(|x| (0..rows).map(move |y| (x, y))),
    );
}

/// Techno700609 rejects berserk before Ctrl's Attack rung; Infantry51FADD
/// then answers NoMove.
#[test]
fn retail_berserk_infantry_ctrl_ground_shows_no_move() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = &retail.rules;
    let mut sim = arena(rules);
    let gi = sim
        .spawn_object("E1", "Americans", 12, 10, 0, rules)
        .unwrap();
    sim.entity_mut_for_test(gi)
        .unwrap()
        .berserk
        .set_active_for_test(true);
    let selected = [gi];
    let query = ActionQuery {
        sim: &sim,
        rules: Some(rules),
        overlays: None,
        viewer: sim.session().current_house(),
        selected: &selected,
        modifier: OrderModifier::ForceFire,
        force_move_key: false,
        force_fire_key: true,
        order_mode: crate::app::types::OrderMode::Move,
        planning: false,
        mouse_over: true,
        full_visibility: true,
    };
    assert_eq!(
        query.selection_action((12, 12), None).0,
        Some(CursorFeedbackKind::Invalid)
    );
}

#[test]
#[ignore = "slow; CI runs it"]
fn ares_vehicle_capture_cursor_shares_manual_action_and_preserves_shift_selection() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let patch = crate::rules::ini_parser::IniFile::from_str("[E1]\nVehicleThief=yes\n");
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules_for_map_with_patch(
        "XMP03T4.MAP",
        &patch,
    ) else {
        return;
    };
    let mut sim = arena(&retail.rules);
    let actor = sim
        .spawn_object("E1", "Americans", 15, 15, 0, &retail.rules)
        .unwrap();
    let target = sim
        .spawn_object("MTNK", "Russians", 17, 15, 0, &retail.rules)
        .unwrap();
    let hover = HoverTargetKindWithId {
        stable_id: target,
        kind: HoverTargetKind::EnemyUnit,
    };
    let before = sim.state_hash();
    let control = sim.control_projection();
    assert!(crate::app::input::context_order::vehicle_capture_action(
        &sim,
        &control,
        &retail.rules,
        actor,
        target,
        OrderModifier::Normal,
        false,
    ));
    assert_eq!(
        capability_cursor_for_hover(
            &sim,
            &[actor],
            Some(actor),
            &hover,
            Some(&retail.rules),
            None,
            OrderModifier::Normal,
            false,
            false,
            &mut Default::default(),
        ),
        CursorFeedbackKind::Enter
    );
    assert!(!crate::app::input::context_order::vehicle_capture_action(
        &sim,
        &control,
        &retail.rules,
        actor,
        target,
        OrderModifier::Shift,
        false,
    ));
    assert_eq!(
        sim.state_hash(),
        before,
        "hover must not change simulation or RNG"
    );
}

#[test]
fn retail_cell_chords_have_their_native_cursors() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let mut sim = arena(&retail.rules);
    let actor = sim
        .spawn_object("MTNK", "Americans", 16, 16, 64, &retail.rules)
        .unwrap();
    for (modifier, expected) in [
        (OrderModifier::AttackMove, CursorId::AttackMove),
        (OrderModifier::GuardArea, CursorId::GuardArea),
    ] {
        let feedback = empty_cell_cursor(
            &sim,
            Some(&retail.rules),
            sim.session().current_house(),
            Some(actor),
            (30, 30),
            modifier,
            crate::app::types::OrderMode::Move,
            true,
        );
        assert_eq!(
            cursor_id_for_feedback(feedback),
            Some(expected),
            "{modifier:?}"
        );
    }
}

/// Techno's Ctrl+Alt rung (`0x00700815..0x007008A3`) answers GuardArea on
/// mapped ground. Over shroud a Foot's wrapper (`0x004DDE64..0x004DDEBE`)
/// makes it Move for a MoveToShroud type, and the click asks the same rung.
/// A berserk tank never reaches it.
#[test]
fn retail_ctrl_alt_over_shroud_is_a_move_for_a_foot() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = &retail.rules;
    let mut sim = arena(rules);
    let tank = sim
        .spawn_object("MTNK", "Americans", 16, 16, 64, rules)
        .unwrap();
    let owner = sim.interner().get("Americans").unwrap();
    reveal_rows(&mut sim, owner, 20);
    let cursor = |sim: &Simulation, cell| {
        cursor_id_for_feedback(empty_cell_cursor(
            sim,
            Some(rules),
            sim.session().current_house(),
            Some(tank),
            cell,
            OrderModifier::GuardArea,
            crate::app::types::OrderMode::Move,
            true,
        ))
    };
    let guards = |sim: &Simulation, cell| {
        crate::app::input::context_order::cell_guard_area_action(
            sim,
            rules,
            tank,
            Some(owner),
            cell,
        )
    };
    assert_eq!(cursor(&sim, (10, 10)), Some(CursorId::GuardArea));
    assert_eq!(cursor(&sim, (10, 30)), Some(CursorId::Move));
    assert!(guards(&sim, (10, 10)));
    assert!(!guards(&sim, (10, 30)));
    // A berserk tank answers 0 before the rung (`0x00700609`): the arrow.
    sim.entity_mut_for_test(tank)
        .unwrap()
        .berserk
        .set_active_for_test(true);
    assert!(!guards(&sim, (10, 10)));
    assert_eq!(cursor(&sim, (10, 10)), Some(CursorId::Default));
}

/// The second click on a lone selected infantryman takes the shared self
/// action. Drive the actual DEPLOY receiver and animation completion both
/// ways, rather than treating a cursor change as a completed undeployment.
#[test]
fn retail_gi_guardian_and_desolator_self_clicks_complete_both_deployment_directions() {
    fn advance_to(sim: &mut Simulation, rules: &RuleSet, actor: u64, doing: i32) {
        for _ in 0..256 {
            if sim
                .entities()
                .infantry_sprite_pose(actor)
                .is_some_and(|pose| pose.0 == doing)
            {
                return;
            }
            sim.advance_tick(&[], Some(rules), None, None, 67);
        }
        panic!(
            "deployment did not reach Doing{doing}: {:?}",
            sim.entities().infantry_sprite_pose(actor)
        );
    }
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = &retail.rules;
    for name in ["E1", "GGI", "DESO"] {
        let mut sim = arena(rules);
        let actor = sim
            .spawn_object(name, "Americans", 16, 16, 64, rules)
            .unwrap();
        let owner = sim.session().current_house().unwrap();
        let hover = HoverTargetKindWithId {
            stable_id: actor,
            kind: HoverTargetKind::FriendlyUnit,
        };
        for destination_doing in [28, 0] {
            assert_eq!(
                cursor_id_for_feedback(capability_cursor_for_hover(
                    &sim,
                    &[actor],
                    Some(actor),
                    &hover,
                    Some(rules),
                    None,
                    OrderModifier::Normal,
                    false,
                    false,
                    &mut Default::default(),
                )),
                Some(CursorId::Deploy),
                "{name}: click toward Doing{destination_doing}"
            );
            let command = super::super::context_order::self_click_command(
                &sim,
                rules,
                None,
                owner,
                &[actor],
                Some(&hover),
                false,
            )
            .unwrap_or_else(|| {
                panic!("{name}: self-click toward Doing{destination_doing} refused")
            });
            assert!(
                sim.apply_command("Americans", &command, Some(rules)),
                "{name}"
            );
            advance_to(&mut sim, rules, actor, destination_doing);
        }
        assert!(
            !sim.entities().get(actor).unwrap().infantry_deploy_doing(),
            "{name}"
        );
    }
}
