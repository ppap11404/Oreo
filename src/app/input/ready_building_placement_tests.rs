//! Retail Battle rules -> paid House factories -> retained sidebar -> gadget
//! press -> SelectClass decision -> the shared pending-placement input owner.
//!
//! Clear terrain and the initial healthy base are supplied fixture inputs. The
//! ordinary frame spine pays and completes the builds; this test does not pin
//! native production cadence, whole-map loading, a window/GPU, or physical audio.
//! The pending guard is HouseClass::Manual_Place4FB852..4FB859: any pending
//! building rejects a new entry, including another type's completed building.

use super::MatchInputState;
use crate::app::input::hotkeys::HotkeyBindings;
use crate::app::input::sidebar_eva::{self, CameoClick, CameoOrder, CameoPress};
use crate::app::sidebar_projection::{SidebarProjectionState, cameo_candidates};
use crate::app::types::TargetingMode;
use crate::rules::ruleset::RuleSet;
use crate::sim::command::{Command, CommandEnvelope};
use crate::sim::house_state::HouseState;
use crate::sim::intern::InternedId;
use crate::sim::production::{self, BuildQueueState, ProductionCategory};
use crate::sim::world::{
    FrameEffects, LifecycleOutput, SimFrameOutput, SimSoundEvent, Simulation, TickLane,
};
use crate::ui::sidebar::gadget_flash::SidebarGadgetState;
use crate::ui::sidebar::{
    ArmedSidebarEntry, SidebarAction, SidebarChromeLayoutSpec, SidebarTab,
    build_sidebar_view_with_spec, hit_test_item,
};

/// The presentation frame of `sim` as `owner` sees it: the sidebar reads its
/// cameo answers from the frame's local player.
fn frame_for(
    sim: &Simulation,
    rules: &RuleSet,
    owner: InternedId,
) -> crate::app::presentation::frame::PresentationFrame {
    let mut sim = sim.clone();
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(owner));
    crate::app::presentation::frame::PresentationFrame::of_test(&sim, rules)
}

#[path = "ready_building_placement_tests/pending_production_tests.rs"]
mod pending_production_tests;
#[path = "ready_building_placement_tests/produced_build_limit_tests.rs"]
mod produced_build_limit_tests;
#[path = "ready_building_placement_tests/scenario_house_name_tests.rs"]
mod scenario_house_name_tests;

struct Fixture {
    sim: Simulation,
    rules: RuleSet,
    owner: InternedId,
    input: MatchInputState,
    projection: SidebarProjectionState,
}

fn stock_base_fixture(
    owner_name: &str,
    buildings: &[(&str, u16)],
    bind_buildup: bool,
) -> Option<Fixture> {
    let retail = crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")?;
    stock_base_fixture_from_retail(owner_name, buildings, bind_buildup, retail)
}

fn stock_base_fixture_from_retail(
    owner_name: &str,
    buildings: &[(&str, u16)],
    bind_buildup: bool,
    retail: crate::rules::retail_ini_fixture::RetailBattleRules,
) -> Option<Fixture> {
    let mut rules = retail.rules;
    if bind_buildup {
        let (_, mut assets) = crate::rules::retail_ini_fixture::retail_assets()?;
        crate::map::theater::load_theater(&mut assets, "TEMPERATE");
        rules.bind_building_buildup_assets(&assets, "TEMPERATE");
    }
    let mut sim = Simulation::with_seed(0x4FB8_4000);
    sim.intern_rule_type_ids(&rules);
    sim.resolve_type_handles(&rules);
    let owner = sim.intern(owner_name);
    let mut house = HouseState::new(owner, 0, Some(owner), true, 50_000, 10);
    house.project_country_mults(&rules, sim.interner());
    sim.houses_mut_for_test().register(house);
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(owner));
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    // Like the supplied flat terrain/base, mapped ground is an explicit
    // fixture prerequisite. This fixture does not execute map reveal startup.
    *sim.fog_mut_for_test() = crate::sim::vision::FogState::new(32, 32);
    sim.fog_mut_for_test().reveal_all_for_owner(owner);
    for &(name, rx) in buildings {
        sim.spawn_object(name, owner_name, rx, 4, 0, &rules)
            .unwrap_or_else(|| panic!("healthy retail placement prerequisite {name}"));
    }
    Some(Fixture {
        sim,
        rules,
        owner,
        input: MatchInputState::new(HotkeyBindings::default()),
        projection: SidebarProjectionState::default(),
    })
}

/// The supplied arena has no saved retail-map resource record. Its bound
/// terrain/rules enter the existing fixture adapter to the same fallible
/// world preparation and commit used by the app's resource loader.
fn roundtrip_fixture_save(fixture: &mut Fixture, label: &str) {
    let saved_order = fixture.projection.model.saved_order();
    let bytes = crate::sim::snapshot::GameSnapshot::save_validated_with_presentation(
        &fixture.sim,
        0,
        fixture.rules.simulation_config_hash(),
        label,
        0,
        &[],
        &[],
        saved_order.as_ref(),
        None,
        None,
        None,
    )
    .unwrap();
    let directory = crate::map::source::test_support::TestDirectory::new(label);
    let repository = crate::app::persistence::SaveRepository::at(directory.path());
    let path = repository.write_named("fixture.bin", &bytes).unwrap();
    let terrain = fixture.sim.resolved_terrain().unwrap().clone();
    let mut runtime = crate::sim::runtime::SimRuntime {
        simulation: std::mem::replace(&mut fixture.sim, Simulation::new()),
        resources: crate::sim::runtime::SimResources {
            rules: fixture.rules.clone(),
            terrain_template: Some(terrain),
        }
        .into(),
    };
    let prepared = crate::app::persistence::PreparedLoad::from_repository(
        crate::app::persistence::LoadPreparationView::from_runtime(
            &repository,
            Some(&runtime),
            Some(0),
        ),
        &path,
    )
    .expect("paid production world restores through the app owner");
    let committed = prepared.commit_into(&mut runtime);
    fixture
        .projection
        .model
        .restore_order(committed.sidebar_order);
    fixture.sim = runtime.simulation;
}

fn paid_ready_fixture() -> Option<Fixture> {
    paid_ready_fixture_from(
        crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")?,
    )
}

fn paid_ready_fixture_from(
    retail: crate::rules::retail_ini_fixture::RetailBattleRules,
) -> Option<Fixture> {
    let Fixture {
        mut sim,
        rules,
        owner,
        input,
        mut projection,
    } = stock_base_fixture_from_retail(
        "Americans",
        &[("GACNST", 4), ("GAPOWR", 11), ("GAPILE", 18)],
        false,
        retail,
    )?;

    let options = production::all_build_options_for_owner(&sim, &rules, "Americans");
    let candidates = cameo_candidates(&sim, &rules, None, owner, &options, &[]);
    let additions = production::initial_construction_options(&sim, &rules);
    projection
        .model
        .reconcile_cameos(owner, &candidates, 12, &additions, false);
    let starting_credits = production::credits_for_owner(&sim, "Americans");
    let total_cost: i32 = ["GAPOWR", "GAPILL"]
        .iter()
        .map(|name| sim.cost_of(owner, rules.object(name).unwrap(), &rules))
        .sum();
    assert!(
        production::enqueue_by_type(
            &mut sim,
            &rules,
            "Americans",
            "GAPOWR",
            &mut FrameEffects::default(),
            false,
        )
        .is_ok()
    );
    assert!(
        production::enqueue_by_type(
            &mut sim,
            &rules,
            "Americans",
            "GAPILL",
            &mut FrameEffects::default(),
            false,
        )
        .is_ok()
    );
    // A fixture timeout, not an expected native completion frame. Both strips
    // run their real timers and charge the same House economy during these frames.
    for _ in 0..4096 {
        let output = sim
            .advance_app_frame(
                &[],
                &rules,
                67,
                TickLane::Ordinary,
                &mut FrameEffects::default(),
            )
            .expect("ordinary paid production frame");
        for fact in output.lifecycle_outputs {
            projection
                .model
                .apply_lifecycle_output(&fact, Some(owner), rules.ares());
        }
        if production::ready_buildings_for_owner(
            sim.interner(),
            sim.production(),
            &rules,
            "Americans",
        )
        .len()
            == 2
        {
            break;
        }
    }
    let queue = production::queue_view_for_owner(&sim, &rules, "Americans");
    assert_eq!(queue.len(), 2, "one real object in each structure strip");
    assert!(queue.iter().all(|item| item.state == BuildQueueState::Done));
    assert_eq!(
        production::credits_for_owner(&sim, "Americans"),
        starting_credits - total_cost,
        "the completed objects must have been paid through the House economy"
    );
    assert_eq!(sim.houses()[&owner].economy().spent_credits(), total_cost);

    Some(Fixture {
        sim,
        rules,
        owner,
        input,
        projection,
    })
}

fn refresh_fixture_sidebar(
    fixture: &mut Fixture,
    tab: SidebarTab,
) -> crate::ui::sidebar::SidebarView {
    let owner_name = fixture.sim.resolve(fixture.owner).to_owned();
    let queue = production::queue_view_for_owner(&fixture.sim, &fixture.rules, &owner_name);
    let ready = production::ready_buildings_for_owner(
        fixture.sim.interner(),
        fixture.sim.production(),
        &fixture.rules,
        &owner_name,
    );
    let options =
        production::all_build_options_for_owner(&fixture.sim, &fixture.rules, &owner_name);
    let candidates = cameo_candidates(
        &fixture.sim,
        &fixture.rules,
        None,
        fixture.owner,
        &options,
        &[],
    );
    let layout_spec = SidebarChromeLayoutSpec::stock();
    let frame = crate::ui::sidebar::SidebarFrame::native(800, 1200);
    let visible_rows =
        crate::ui::sidebar::compute_layout_with_spec(layout_spec, frame).side2_tile_count;
    // Use the production Sidebar seed/pending-additions boundary. Eligibility
    // changes cannot admit a new cameo without its real House lifecycle pass.
    let seed_additions = fixture
        .projection
        .model
        .needs_cameo_seed(fixture.owner)
        .then(|| production::initial_construction_options(&fixture.sim, &fixture.rules))
        .unwrap_or_default();
    fixture.projection.model.reconcile_cameos(
        fixture.owner,
        &candidates,
        visible_rows,
        &seed_additions,
        false,
    );
    fixture
        .projection
        .model
        .reconcile_factory_links(&fixture.sim, fixture.owner);
    fixture
        .projection
        .model
        .advance_cameo_requests(&fixture.sim, fixture.owner);
    let armed = fixture
        .input
        .targeting_mode
        .as_ref()
        .and_then(TargetingMode::as_building_placement)
        .map(|name| ArmedSidebarEntry::BuildingPlacement(name.to_owned()));
    let (power_produced, power_drained) =
        production::power_balance_for_owner(&fixture.sim, &fixture.rules, &owner_name);
    let mut view = build_sidebar_view_with_spec(
        layout_spec,
        frame,
        tab,
        production::credits_for_owner(&fixture.sim, &owner_name),
        power_produced,
        power_drained,
        None,
        &queue,
        &options,
        &ready,
        armed.as_ref(),
        Some(fixture.sim.interner()),
        &[],
        &SidebarGadgetState::new(),
        None,
        None,
        None,
        None,
        [None; 2],
        fixture.projection.model.cameo_strips(),
    );
    let armed_building = armed
        .as_ref()
        .and_then(ArmedSidebarEntry::as_building_placement)
        .and_then(|name| fixture.sim.interner().get(name));
    fixture.projection.model.apply_cameo_draw_state(
        &mut view,
        &fixture.sim,
        &frame_for(&fixture.sim, &fixture.rules, fixture.owner),
        &fixture.rules,
        fixture.owner,
        armed_building,
    );
    view
}

fn press_cameo(
    fixture: &mut Fixture,
    name: &str,
    tab: SidebarTab,
    press: CameoPress,
) -> CameoClick {
    let view = refresh_fixture_sidebar(fixture, tab);
    let owner_name = fixture.sim.resolve(fixture.owner);
    let queue = production::queue_view_for_owner(&fixture.sim, &fixture.rules, owner_name);
    let ready = production::ready_buildings_for_owner(
        fixture.sim.interner(),
        fixture.sim.production(),
        &fixture.rules,
        owner_name,
    );
    let slot = view
        .items
        .iter()
        .position(|item| item.type_id == name)
        .unwrap_or_else(|| panic!("retail {name} on retained {tab:?} strip"));
    let item = &view.items[slot];
    if name == "GAPOWR"
        && fixture
            .sim
            .production()
            .factories()
            .view(fixture.owner, ProductionCategory::Building)
            .and_then(|factory| factory.complete_object())
            .is_some_and(|object| fixture.sim.interner().resolve(object.type_id) == "GAPILE")
    {
        assert!(
            item.is_ready,
            "StripDraw6A9822 reads the same rearmed Factory as input"
        );
        assert!(!item.is_on_hold);
        assert_eq!(
            item.queued_count, 0,
            "the separate House/type badge has no old Power product"
        );
    }
    if ready
        .iter()
        .any(|ready| fixture.sim.resolve(ready.type_id) == name)
    {
        assert!(item.is_ready, "the actual completed factory draws Ready");
    }
    let rects: Vec<_> = view
        .items
        .iter()
        .map(|item| {
            let rect = item.rect;
            vera20k_gui::Rect::new(
                rect.x.round() as i32,
                rect.y.round() as i32,
                rect.w.round() as i32,
                rect.h.round() as i32,
            )
        })
        .collect();
    let x = (item.rect.x + item.rect.w / 2.0).round() as i32;
    let y = (item.rect.y + item.rect.h / 2.0).round() as i32;
    let (is_right, shift) = match press {
        CameoPress::Left => (false, false),
        CameoPress::Right { shift } => (true, shift),
    };
    // The chrome's cameo pool on the view's items: the press fires cameo
    // `ID_CAMEO_BASE + slot`, with the right marker for the right button.
    let (fired_slot, right_marker) =
        crate::app::input::chrome_input::press_cameo(&rects, x, y, is_right)
            .expect("the cameo fires on the press");
    assert_eq!(fired_slot, slot);
    assert_eq!(right_marker, is_right);
    let action = hit_test_item(&view.items[fired_slot], right_marker, shift);
    let SidebarAction::CameoPress {
        type_id,
        right,
        shift,
        at_build_limit,
    } = action
    else {
        panic!("build gadget must reach the ordinary cameo decision");
    };
    assert_eq!(type_id, name);
    let dispatched_press = if right {
        CameoPress::Right { shift }
    } else {
        CameoPress::Left
    };
    assert_eq!(dispatched_press, press);
    let category = production::category_for_object(fixture.rules.object(&type_id).unwrap());
    let click = sidebar_eva::cameo_click(
        &queue,
        category,
        fixture.sim.interner().get(&type_id),
        fixture
            .projection
            .model
            .cameo_factory(
                &fixture.sim,
                fixture.owner,
                fixture.sim.interner().get(&type_id).unwrap(),
            )
            .map(|factory| factory.cameo_state()),
        fixture
            .projection
            .model
            .cameo_request(fixture.sim.interner().get(&type_id).unwrap()),
        dispatched_press,
        at_build_limit,
    );
    if click.clear_building_placement {
        fixture.input.cancel_building_placement();
    }
    fixture.projection.model.record_cameo_click(
        &fixture.sim,
        &fixture.rules,
        fixture.owner,
        fixture.sim.interner().get(&type_id).unwrap(),
        click,
    );
    // Cameos fire on DOWN; the real UP edge dispatches no other entry
    // (`press_cameo` checks the release).
    click
}

fn press_ready_cameo(fixture: &mut Fixture, name: &str, tab: SidebarTab) -> bool {
    let click = press_cameo(fixture, name, tab, CameoPress::Left);
    assert!(
        click.sound,
        "ready presses retain the ordinary GUI sound request"
    );
    assert_eq!(click.eva, None);
    assert_eq!(click.order, Some(CameoOrder::Place));
    assert!(!click.clear_building_placement);
    let type_id = fixture
        .projection
        .model
        .cameo_factory(
            &fixture.sim,
            fixture.owner,
            fixture.sim.interner().get(name).unwrap(),
        )
        .unwrap()
        .complete_object()
        .unwrap()
        .type_id;
    let product = production::ready_building_entity_for_owner(
        &fixture.sim,
        &fixture.rules,
        fixture.owner,
        type_id,
    )
    .expect("completed product comes from the authoritative House factory");
    fixture
        .sim
        .object_find_factory(&fixture.rules, product, false, false)
        .expect("the actual held object finds its healthy retail builder");
    fixture.input.begin_building_placement(
        fixture.sim.interner().resolve(type_id),
        product,
        fixture.owner,
    )
}

fn arm_gapowr_with_preview(fixture: &mut Fixture) -> production::BuildingPlacementPreview {
    assert!(press_ready_cameo(fixture, "GAPOWR", SidebarTab::Building));
    let preview = production::placement_preview_for_owner_with_overlays(
        &fixture.sim,
        &fixture.rules,
        "Americans",
        "GAPOWR",
        8,
        4,
        Some(fixture.rules.overlay_registry()),
    )
    .expect("armed ready factory supplies its real placement preview");
    assert!(preview.valid, "clear adjacent healthy-yard placement site");
    fixture.input.building_placement_preview = Some(preview.clone());
    preview
}

fn ready_identities(fixture: &Fixture) -> [(InternedId, u64); 2] {
    ["GAPOWR", "GAPILL"].map(|name| {
        let type_id = fixture.sim.interner().get(name).unwrap();
        let product = production::ready_building_entity_for_owner(
            &fixture.sim,
            &fixture.rules,
            fixture.owner,
            type_id,
        )
        .expect("the paid factory must still hold its completed object");
        (type_id, product)
    })
}

fn ready_product(fixture: &Fixture, name: &str) -> u64 {
    production::ready_building_entity_for_owner(
        &fixture.sim,
        &fixture.rules,
        fixture.owner,
        fixture.sim.interner().get(name).unwrap(),
    )
    .expect("completed product identity remains owned by its House factory")
}

fn submit_ready_building(
    fixture: &mut Fixture,
    name: &str,
    tab: SidebarTab,
    cell: (u16, u16),
) -> CommandEnvelope {
    assert!(press_ready_cameo(fixture, name, tab));
    submit_current_building(fixture, cell)
}

fn submit_current_building(fixture: &mut Fixture, cell: (u16, u16)) -> CommandEnvelope {
    let name = fixture
        .input
        .targeting_mode
        .as_ref()
        .and_then(TargetingMode::as_building_placement)
        .expect("the current actual product type supplies PLACE")
        .to_string();
    let preview = production::placement_preview_for_owner_with_overlays(
        &fixture.sim,
        &fixture.rules,
        "Americans",
        &name,
        cell.0,
        cell.1,
        Some(fixture.rules.overlay_registry()),
    )
    .expect("ready object's real preview");
    let active_preview = fixture
        .input
        .building_placement_preview
        .get_or_insert_with(|| preview.clone());
    assert!(
        preview.in_build_area && active_preview.foundation_visible,
        "native local proximity/visibility gates admit the PLACE event"
    );
    assert_eq!(
        fixture.input.building_placement_issuer(),
        Some(fixture.owner)
    );
    let command = CommandEnvelope::new(
        fixture.input.building_placement_issuer().unwrap(),
        fixture.sim.session().tick() + 1,
        Command::PlaceReadyBuilding {
            type_id: fixture.sim.interner().get(&name).unwrap(),
            rx: cell.0,
            ry: cell.1,
        },
    );
    fixture
        .input
        .submit_building_placement(&mut fixture.projection.model, Some(preview));
    assert!(fixture.input.targeting_mode.is_none());
    assert!(fixture.input.building_placement_preview.is_none());
    assert!(fixture.input.building_placement_issuer().is_none());
    command
}

#[test]
fn pending_grid_marks_the_release_foundation_and_uses_its_ground_height() {
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let hover = arm_gapowr_with_preview(&mut fixture);
    let clicked = (8, 6);
    fixture
        .sim
        .resolved_terrain_mut_for_test()
        .as_mut()
        .unwrap()
        .cell_mut_for_test(clicked.0, clicked.1)
        .unwrap()
        .level = 2;
    let _command = submit_current_building(&mut fixture, clicked);

    let draws = crate::render::selection_overlay::placement_cell_draws(
        fixture.input.building_placement_preview.as_ref(),
        fixture.input.pending_building_placement_preview(),
        false,
    );
    assert_eq!(
        draws
            .iter()
            .map(|draw| (draw.cell.coord, draw.cell.level, draw.frame))
            .collect::<Vec<_>>(),
        [
            ((8, 6), 2, 1),
            ((8, 7), 0, 1),
            ((9, 6), 0, 1),
            ((9, 7), 0, 1)
        ]
    );

    assert!(fixture.input.apply_lifecycle_output(
        &LifecycleOutput::BuildingPlacementRetry {
            owner: fixture.owner,
        },
        Some(fixture.owner),
    ));
    assert!(fixture.input.pending_building_placement_preview().is_none());
    assert_same_preview(
        fixture.input.building_placement_preview.as_ref().unwrap(),
        &hover,
    );
}

fn cancel_envelope(fixture: &Fixture, name: &str) -> CommandEnvelope {
    CommandEnvelope::new(
        fixture.owner,
        fixture.sim.session().tick() + 1,
        Command::CancelProductionByType {
            type_id: fixture.sim.interner().get(name).unwrap(),
            all: false,
        },
    )
}

fn advance_commands(fixture: &mut Fixture, commands: &[CommandEnvelope]) -> SimFrameOutput {
    fixture.sim.queue_commands(commands.iter().cloned());
    let due = fixture.sim.take_due_commands();
    let visits = fixture
        .projection
        .model
        .production_factory_visits(&fixture.sim);
    let projection = std::cell::RefCell::new(&mut fixture.projection);
    let mut clear_request = |type_id| {
        projection
            .borrow_mut()
            .model
            .clear_production_request(type_id)
    };
    fixture
        .sim
        .advance_app_frame(
            &due,
            &fixture.rules,
            67,
            TickLane::Ordinary,
            &mut FrameEffects::default()
                .with_production_strip(&visits)
                .with_production_request_cleared(&mut clear_request),
        )
        .expect("ordinary authoritative command frame")
}

#[test]
#[ignore = "slow; CI runs it"]
fn loaded_ready_tabs_wait_for_the_saved_factory_changed_edge() {
    for already_published in [false, true] {
        let Some(mut fixture) = paid_ready_fixture() else {
            return;
        };
        let owner = fixture.owner;
        // The supplied clear arena still needs its empty map authority for
        // the same validated world restore the ordinary loader uses.
        let overlays = crate::sim::overlay_grid::OverlayGrid::new(
            fixture.sim.session().map_width(),
            fixture.sim.session().map_height(),
        );
        *fixture.sim.overlay_grid_mut_for_test() = Some(overlays);
        if already_published {
            let published = advance_commands(&mut fixture, &[]);
            consume_frame_outputs(&mut fixture, &published, Some(owner));
        }
        let product = ready_product(&fixture, "GAPOWR");
        let type_id = fixture.sim.interner().get("GAPOWR").unwrap();
        roundtrip_fixture_save(&mut fixture, "ready-tab-history");
        // PostLoad6851D9 clears734270 without changing the saved Factory
        // byte or retained links. Completeness still drives the tab flash.
        assert_eq!(
            fixture.projection.model.ready_building_for_tab(
                &fixture.sim,
                owner,
                SidebarTab::Building,
            ),
            None,
        );
        assert_eq!(
            fixture.projection.model.ready_building_tabs(
                &fixture.sim,
                &frame_for(&fixture.sim, RuleSet::empty_for_test(), owner),
                owner
            ),
            [true, true],
        );
        let published = advance_commands(&mut fixture, &[]);
        consume_frame_outputs(&mut fixture, &published, Some(owner));
        assert_eq!(
            fixture.projection.model.ready_building_for_tab(
                &fixture.sim,
                owner,
                SidebarTab::Building,
            ),
            (!already_published).then_some((type_id, product)),
            "only the unconsumed changed edge registers the loaded reference",
        );
    }
}

#[test]
fn building_and_defense_tab_history_outlives_the_single_saved_retry() {
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let owner = fixture.owner;
    let published = advance_commands(&mut fixture, &[]);
    consume_frame_outputs(&mut fixture, &published, Some(owner));
    let held = ready_identities(&fixture);
    let _building = submit_ready_building(&mut fixture, "GAPOWR", SidebarTab::Building, (8, 4));
    let _defense = submit_ready_building(&mut fixture, "GAPILL", SidebarTab::Defense, (8, 4));
    assert_eq!(ready_identities(&fixture), held);
    assert_eq!(
        fixture
            .input
            .building_placement_view()
            .saved_retry
            .unwrap()
            .product_id,
        Some(held[1].1),
    );
    assert_eq!(
        [SidebarTab::Building, SidebarTab::Defense].map(|tab| {
            fixture
                .projection
                .model
                .ready_building_for_tab(&fixture.sim, owner, tab)
        }),
        [None, None],
        "the overwritten retry does not resurrect the Building tab reference",
    );

    // An admitted abandonment clears the actual held product even when no
    // placement was submitted. The other tab retains its own reference.
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let owner = fixture.owner;
    let published = advance_commands(&mut fixture, &[]);
    consume_frame_outputs(&mut fixture, &published, Some(owner));
    let defense =
        fixture
            .projection
            .model
            .ready_building_for_tab(&fixture.sim, owner, SidebarTab::Defense);
    assert!(defense.is_some());
    let cancel = cancel_envelope(&fixture, "GAPOWR");
    for commands in [&[cancel][..], &[][..]] {
        let frame = advance_commands(&mut fixture, commands);
        consume_frame_outputs(&mut fixture, &frame, Some(owner));
    }
    assert_eq!(
        fixture
            .projection
            .model
            .ready_building_for_tab(&fixture.sim, owner, SidebarTab::Building),
        None,
    );
    assert_eq!(
        fixture
            .projection
            .model
            .ready_building_for_tab(&fixture.sim, owner, SidebarTab::Defense),
        defense,
    );
}

// The Infantry request mark falls through to the Vehicle one only without
// Ares (FactoryClass flag fixes 1005CBD0/1005CB30/1005CBF0, hooks
// 0x5005CC/0x50067C/0x5007BE).
/// Admission summary, not an ordered cursor journal. The production cache
/// owner supplies the link-dependent House prefix during output consumption.
fn placement_facts(frame: &SimFrameOutput) -> Vec<LifecycleOutput> {
    frame
        .lifecycle_outputs
        .iter()
        .copied()
        .filter_map(|output| match output {
            LifecycleOutput::BuildingPlacementRetry { .. }
            | LifecycleOutput::BuildingPlacementSucceeded { .. } => Some(output),
            LifecycleOutput::ProductionFactoryAbandoning {
                owner,
                category: ProductionCategory::Building | ProductionCategory::Defense,
                ..
            } => Some(LifecycleOutput::BuildingProductionAbandoned { owner }),
            _ => None,
        })
        .collect()
}

fn consume_frame_outputs(
    fixture: &mut Fixture,
    frame: &SimFrameOutput,
    local_house: Option<InternedId>,
) -> usize {
    frame
        .lifecycle_outputs
        .iter()
        .filter(|output| consume_lifecycle_output(fixture, output, local_house))
        .count()
}

fn consume_lifecycle_output(
    fixture: &mut Fixture,
    output: &LifecycleOutput,
    local_house: Option<InternedId>,
) -> bool {
    let ares = fixture.rules.ares();
    if let Some(cursor_clear) =
        fixture
            .projection
            .model
            .apply_lifecycle_output(output, local_house, ares)
    {
        fixture
            .input
            .apply_lifecycle_output(&cursor_clear, local_house);
    }
    fixture.input.apply_lifecycle_output(output, local_house)
}

fn start_mixed_infantry_queue(fixture: &mut Fixture) -> (u64, u64) {
    let commands: Vec<_> = ["E1", "ENGINEER"]
        .map(|name| {
            CommandEnvelope::new(
                fixture.owner,
                fixture.sim.session().tick() + 1,
                Command::QueueProduction {
                    type_id: fixture.sim.interner().get(name).unwrap(),
                },
            )
        })
        .into();
    let frame = advance_commands(fixture, &commands);
    consume_frame_outputs(fixture, &frame, Some(fixture.owner));
    // Seed the same retained projection used by gadget input and Draw.
    let click = press_cameo(fixture, "E1", SidebarTab::Infantry, CameoPress::Left);
    assert_eq!(click.order, Some(CameoOrder::Produce));
    let factory = fixture
        .sim
        .production()
        .factories()
        .view(fixture.owner, ProductionCategory::Infantry)
        .unwrap();
    assert_eq!(fixture.sim.resolve(factory.object.unwrap().type_id), "E1");
    (
        factory.construction_order(),
        factory.object.unwrap().entity_id.unwrap(),
    )
}

fn assert_old_infantry_cameo_released(fixture: &mut Fixture, order: u64) {
    let old_type = fixture.sim.interner().get("E1").unwrap();
    let successor = fixture.sim.interner().get("ENGINEER").unwrap();
    let factory = fixture
        .projection
        .model
        .cameo_factory(&fixture.sim, fixture.owner, successor)
        .expect("Begin links the promoted ENGINEER to the retained Factory");
    assert_eq!(factory.construction_order(), order);
    assert_eq!(factory.object.unwrap().type_id, successor);
    assert!(factory.is_running());
    assert!(
        fixture
            .projection
            .model
            .cameo_factory(&fixture.sim, fixture.owner, old_type)
            .is_none(),
        "HouseAbandon4FAB74→Strip6ABBDF clears E1 before successor promotion"
    );
    assert!(
        fixture
            .projection
            .model
            .factory_statuses(&fixture.sim, &fixture.rules, fixture.owner)
            .iter()
            .all(|status| status.type_id != old_type),
        "the old cameo must not draw the successor's clock or Hold"
    );
    let preview = arm_gapowr_with_preview(fixture);
    let pending = fixture.input.targeting_mode.clone();
    let click = press_cameo(
        fixture,
        "E1",
        SidebarTab::Infantry,
        CameoPress::Right { shift: false },
    );
    assert_eq!(click.order, None, "no E1 copy remains queued");
    assert!(!click.sound);
    assert!(!click.clear_building_placement);
    assert_eq!(fixture.input.targeting_mode, pending);
    let retained = fixture.input.building_placement_preview.as_ref().unwrap();
    assert_same_preview(retained, &preview);
}

/// Local House4FAB74 unlinks the old cameo before4FAC96 promotes on the
/// same Factory. The queued-only4FAAEE return must preserve its active link.
#[test]
fn mixed_infantry_cancel_clears_old_cameo_before_same_factory_promotion() {
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let (order, product) = start_mixed_infantry_queue(&mut fixture);
    let owner = fixture.owner;
    let queued_cancel = cancel_envelope(&fixture, "ENGINEER");
    let frame = advance_commands(&mut fixture, &[queued_cancel]);
    consume_frame_outputs(&mut fixture, &frame, Some(owner));
    assert_eq!(
        fixture
            .projection
            .model
            .cameo_factory(
                &fixture.sim,
                owner,
                fixture.sim.interner().get("E1").unwrap()
            )
            .unwrap()
            .construction_order(),
        order,
        "queued-only removal keeps the active Factory link"
    );
    let enqueue = CommandEnvelope::new(
        owner,
        fixture.sim.session().tick() + 1,
        Command::QueueProduction {
            type_id: fixture.sim.interner().get("ENGINEER").unwrap(),
        },
    );
    let suspend = CommandEnvelope::new(
        owner,
        fixture.sim.session().tick() + 1,
        Command::SuspendProduction {
            category: ProductionCategory::Infantry,
        },
    );
    let frame = advance_commands(&mut fixture, &[enqueue, suspend]);
    consume_frame_outputs(&mut fixture, &frame, Some(owner));
    assert_eq!(
        press_cameo(
            &mut fixture,
            "E1",
            SidebarTab::Infantry,
            CameoPress::Right { shift: false }
        )
        .order,
        Some(CameoOrder::Abandon { all: false })
    );
    let cancel = cancel_envelope(&fixture, "E1");
    let frame = advance_commands(&mut fixture, &[cancel]);
    consume_frame_outputs(&mut fixture, &frame, Some(owner));
    assert!(!fixture.sim.entities().contains(product));
    assert_old_infantry_cameo_released(&mut fixture, order);
}

/// Accepted mobile HousePlace4FB663 reaches that same House unlink. Both
/// units are actually charged; ordinary Strip completion queues the PLACE.
#[test]
#[ignore = "slow; run when changing what it covers"]
fn mixed_infantry_delivery_clears_old_cameo_before_same_factory_promotion() {
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let (order, product) = start_mixed_infantry_queue(&mut fixture);
    let owner = fixture.owner;
    let successor = fixture.sim.interner().get("ENGINEER").unwrap();
    for _ in 0..4096 {
        let frame = advance_commands(&mut fixture, &[]);
        consume_frame_outputs(&mut fixture, &frame, Some(owner));
        if fixture
            .sim
            .production()
            .factories()
            .view(owner, ProductionCategory::Infantry)
            .is_some_and(|factory| {
                factory
                    .object
                    .is_some_and(|object| object.type_id == successor)
            })
        {
            break;
        }
    }
    let delivered = fixture
        .sim
        .entities()
        .get(product)
        .expect("successful delivery retains the E1");
    assert!(!delivered.lifecycle.in_limbo());
    assert!(delivered.lifecycle.cell_marked());
    assert_old_infantry_cameo_released(&mut fixture, order);
}

/// Terminal mobile4FB5B5 also unlinks before refund/destruction/promotion.
/// Supply an independent existing HELLO contact at delivery; this is not a
/// native timing claim for how an ordinary barracks becomes occupied.
#[test]
fn mixed_infantry_terminal_delivery_clears_old_cameo_before_same_factory_promotion() {
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let (order, product) = start_mixed_infantry_queue(&mut fixture);
    let owner = fixture.owner;
    for _ in 0..4096 {
        if fixture
            .sim
            .production()
            .factories()
            .view(owner, ProductionCategory::Infantry)
            .is_some_and(|factory| factory.complete_object().is_some())
        {
            break;
        }
        let frame = advance_commands(&mut fixture, &[]);
        consume_frame_outputs(&mut fixture, &frame, Some(owner));
    }
    let producer = fixture
        .sim
        .object_find_factory(&fixture.rules, product, false, true)
        .expect("the actual paid E1 finds its barracks");
    assert!(
        fixture
            .sim
            .production()
            .factories()
            .building_factory(producer)
            .is_none()
    );
    let contact = fixture
        .sim
        .spawn_object("E1", "Americans", 25, 25, 0, &fixture.rules)
        .unwrap();
    assert_eq!(
        crate::sim::radio::transmit(
            &mut fixture.sim,
            contact,
            producer,
            crate::sim::radio::RadioMessage::Hello,
            crate::sim::radio::RadioPayload::default(),
            &fixture.rules,
            &mut FrameEffects::default(),
        )
        .code(),
        1
    );
    assert!(
        fixture
            .sim
            .entities()
            .get(producer)
            .unwrap()
            .seldom
            .radio_contacts
            .first_free()
            .is_none()
    );
    let credits = production::credits_for_owner(&fixture.sim, "Americans");
    let frame = advance_commands(&mut fixture, &[]);
    consume_frame_outputs(&mut fixture, &frame, Some(owner));
    assert!(
        !fixture.sim.entities().contains(product),
        "the busy terminal refusal destroys the held E1"
    );
    assert!(
        production::credits_for_owner(&fixture.sim, "Americans")
            >= credits
                + fixture
                    .sim
                    .cost_of(owner, fixture.rules.object("E1").unwrap(), &fixture.rules)
    );
    assert_old_infantry_cameo_released(&mut fixture, order);
}

// The executable corpus pins these control-flow fields. Fixture coordinates,
// numeric stable IDs, and camera-derived preview pixels are independent
// inputs rather than assertions of whole native scene parity.

fn assert_same_preview(
    after: &production::BuildingPlacementPreview,
    before: &production::BuildingPlacementPreview,
) {
    assert_eq!(
        (
            after.rx,
            after.ry,
            after.width,
            after.height,
            after.valid,
            after.in_build_area,
            after.foundation_visible,
            &after.reason,
            &after.cells,
            &after.wall_autofill_cells,
        ),
        (
            before.rx,
            before.ry,
            before.width,
            before.height,
            before.valid,
            before.in_build_area,
            before.foundation_visible,
            &before.reason,
            &before.cells,
            &before.wall_autofill_cells,
        ),
        "every placement preview field is retained"
    );
}

fn assert_pending_repeat(name: &str, tab: SidebarTab) {
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let queue_before: Vec<_> =
        production::queue_view_for_owner(&fixture.sim, &fixture.rules, "Americans")
            .into_iter()
            .map(|item| (item.type_id, item.queue_category, item.state, item.progress))
            .collect();
    let held_before: Vec<_> = [ProductionCategory::Building, ProductionCategory::Defense]
        .map(|category| {
            let factory = fixture
                .sim
                .production()
                .factories()
                .view(fixture.owner, category)
                .unwrap();
            let object = factory.complete_object().unwrap();
            (object.type_id, object.entity_id.unwrap())
        })
        .into_iter()
        .collect();
    let credits_before = production::credits_for_owner(&fixture.sim, "Americans");
    let spent_before = fixture.sim.houses()[&fixture.owner]
        .economy()
        .spent_credits();
    let hash_before = fixture.sim.state_hash();
    let rng_before = (
        fixture.sim.main_rng().logical_state(),
        fixture.sim.scenario_rng().logical_state(),
        fixture.sim.mapgen_rng().logical_state(),
    );
    let preview = arm_gapowr_with_preview(&mut fixture);
    let pending_before = fixture.input.targeting_mode.clone();
    let entered = press_ready_cameo(&mut fixture, name, tab);

    let queue_after: Vec<_> =
        production::queue_view_for_owner(&fixture.sim, &fixture.rules, "Americans")
            .into_iter()
            .map(|item| (item.type_id, item.queue_category, item.state, item.progress))
            .collect();
    assert_eq!(
        queue_after, queue_before,
        "ready clicks cannot edit either factory queue"
    );
    for (type_id, stable_id) in held_before {
        let category = production::category_for_object(
            fixture.rules.object(fixture.sim.resolve(type_id)).unwrap(),
        );
        let object = fixture
            .sim
            .production()
            .factories()
            .view(fixture.owner, category)
            .unwrap()
            .complete_object()
            .unwrap();
        assert_eq!(object.type_id, type_id);
        assert_eq!(object.entity_id, Some(stable_id));
        assert!(
            fixture
                .sim
                .entities()
                .get(stable_id)
                .unwrap()
                .lifecycle
                .in_limbo()
        );
    }
    assert_eq!(
        production::credits_for_owner(&fixture.sim, "Americans"),
        credits_before
    );
    assert_eq!(
        fixture.sim.houses()[&fixture.owner]
            .economy()
            .spent_credits(),
        spent_before
    );
    assert_eq!(fixture.sim.state_hash(), hash_before);
    assert_eq!(
        (
            fixture.sim.main_rng().logical_state(),
            fixture.sim.scenario_rng().logical_state(),
            fixture.sim.mapgen_rng().logical_state(),
        ),
        rng_before,
        "input admission has no simulated RNG side effects"
    );
    assert!(
        !entered,
        "Manual_Place refuses every entry while another placement is pending"
    );
    assert_eq!(
        fixture
            .input
            .targeting_mode
            .as_ref()
            .and_then(TargetingMode::as_building_placement),
        Some("GAPOWR"),
        "the first completed building remains pending"
    );
    assert_eq!(
        fixture.input.targeting_mode, pending_before,
        "a refused entry also retains the actual product and House issuer"
    );
    let after = fixture
        .input
        .building_placement_preview
        .as_ref()
        .expect("pending preview is retained");
    assert_same_preview(after, &preview);
}

#[test]
fn same_ready_cameo_retains_pending_building_and_preview() {
    assert_pending_repeat("GAPOWR", SidebarTab::Building);
}

#[test]
#[ignore = "slow; run when changing what it covers"]
fn own_ready_cameo_right_clears_other_category_pending_before_abandon() {
    for shift in [false, true] {
        let Some(mut fixture) = paid_ready_fixture() else {
            return;
        };
        arm_gapowr_with_preview(&mut fixture);
        let identities_before = ready_identities(&fixture);
        let credits_before = production::credits_for_owner(&fixture.sim, "Americans");
        let spent_before = fixture.sim.houses()[&fixture.owner]
            .economy()
            .spent_credits();
        let hash_before = fixture.sim.state_hash();
        let click = press_cameo(
            &mut fixture,
            "GAPILL",
            SidebarTab::Defense,
            CameoPress::Right { shift },
        );

        assert!(click.clear_building_placement);
        assert!(click.sound);
        assert_eq!(click.eva, Some(sidebar_eva::EVA_CANCELED));
        assert_eq!(click.order, Some(CameoOrder::Abandon { all: shift }));
        assert!(fixture.input.targeting_mode.is_none());
        assert!(fixture.input.building_placement_preview.is_none());
        assert_eq!(ready_identities(&fixture), identities_before);
        assert_eq!(
            production::credits_for_owner(&fixture.sim, "Americans"),
            credits_before
        );
        assert_eq!(
            fixture.sim.houses()[&fixture.owner]
                .economy()
                .spent_credits(),
            spent_before
        );
        assert_eq!(
            fixture.sim.state_hash(),
            hash_before,
            "the local prefix clears input before the later Abandon receiver"
        );
        let queue = production::queue_view_for_owner(&fixture.sim, &fixture.rules, "Americans");
        assert_eq!(queue.len(), 2);
        assert!(queue.iter().all(|item| item.state == BuildQueueState::Done));
    }
}

#[test]
#[ignore = "slow; run when changing what it covers"]
fn queued_only_cameo_right_retains_pending_and_preview_before_abandon() {
    for shift in [false, true] {
        let Some(mut fixture) = paid_ready_fixture() else {
            return;
        };
        // Infantry genuinely queues in native. Keep the existing completed
        // building strips separate from this real barracks queue; no building
        // queue fixture relies on VERA's recorded BeginProduction residual.
        let options =
            production::all_build_options_for_owner(&fixture.sim, &fixture.rules, "Americans");
        for name in ["E1", "ENGINEER"] {
            let type_id = fixture.sim.interner().get(name).unwrap();
            assert!(
                options
                    .iter()
                    .any(|option| option.type_id == type_id && option.visible_in_sidebar()),
                "the retail barracks fixture must expose {name}"
            );
            assert!(
                production::enqueue_by_type(
                    &mut fixture.sim,
                    &fixture.rules,
                    "Americans",
                    name,
                    &mut FrameEffects::default(),
                    false,
                )
                .is_ok()
            );
        }
        let engineer = fixture.sim.interner().get("ENGINEER").unwrap();
        let queue = production::queue_view_for_owner(&fixture.sim, &fixture.rules, "Americans");
        assert!(queue.iter().any(|item| {
            item.type_id == engineer
                && item.queue_category == ProductionCategory::Infantry
                && item.state == BuildQueueState::Queued
        }));
        let preview = arm_gapowr_with_preview(&mut fixture);
        let pending_before = fixture.input.targeting_mode.clone();
        let identities_before = ready_identities(&fixture);
        let hash_before = fixture.sim.state_hash();
        let credits_before = production::credits_for_owner(&fixture.sim, "Americans");
        let click = press_cameo(
            &mut fixture,
            "ENGINEER",
            SidebarTab::Infantry,
            CameoPress::Right { shift },
        );

        assert!(!click.clear_building_placement);
        assert!(click.sound);
        assert_eq!(click.eva, None);
        assert_eq!(click.order, Some(CameoOrder::Abandon { all: shift }));
        assert_eq!(
            fixture
                .input
                .targeting_mode
                .as_ref()
                .and_then(TargetingMode::as_building_placement),
            Some("GAPOWR")
        );
        assert_eq!(fixture.input.targeting_mode, pending_before);
        assert_same_preview(
            fixture.input.building_placement_preview.as_ref().unwrap(),
            &preview,
        );
        assert_eq!(ready_identities(&fixture), identities_before);
        assert_eq!(
            production::credits_for_owner(&fixture.sim, "Americans"),
            credits_before
        );
        assert_eq!(fixture.sim.state_hash(), hash_before);
        let after = production::queue_view_for_owner(&fixture.sim, &fixture.rules, "Americans");
        assert_eq!(
            after
                .iter()
                .map(|item| (item.type_id, item.queue_category, item.state, item.progress))
                .collect::<Vec<_>>(),
            queue
                .iter()
                .map(|item| (item.type_id, item.queue_category, item.state, item.progress))
                .collect::<Vec<_>>(),
            "the gadget prefix does not execute the requested queued-copy Abandon"
        );
    }
}

#[test]
#[ignore = "slow; run when changing what it covers"]
fn abandon_then_place_rejects_early_without_retry_or_cannot_deploy() {
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let product = ready_product(&fixture, "GAPOWR");
    let place = submit_ready_building(&mut fixture, "GAPOWR", SidebarTab::Building, (8, 4));
    let abandon = cancel_envelope(&fixture, "GAPOWR");
    let frame = advance_commands(&mut fixture, &[abandon, place]);

    assert_eq!(frame.tick.executed_commands, 2);
    assert!(!frame.tick.spawned_entities);
    assert_eq!(
        placement_facts(&frame),
        vec![LifecycleOutput::BuildingProductionAbandoned {
            owner: fixture.owner
        }]
    );
    assert!(!frame.sound_events.iter().any(|event| {
        matches!(
            event,
            SimSoundEvent::CannotDeployHere { .. } | SimSoundEvent::BuildingPlaced { .. }
        )
    }));
    let owner = fixture.owner;
    assert_eq!(consume_frame_outputs(&mut fixture, &frame, Some(owner)), 0);
    assert!(fixture.input.targeting_mode.is_none());
    assert!(fixture.input.saved_building_placement.is_none());
    assert!(fixture.sim.entities().get(product).is_none());
    assert_eq!(
        production::ready_buildings_for_owner(
            fixture.sim.interner(),
            fixture.sim.production(),
            &fixture.rules,
            "Americans"
        )
        .len(),
        1
    );
}

#[test]
fn remote_success_and_retry_facts_do_not_consume_the_local_backup() {
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let first = submit_ready_building(&mut fixture, "GAPOWR", SidebarTab::Building, (8, 4));
    let second_product = ready_product(&fixture, "GAPILL");
    let second = submit_ready_building(&mut fixture, "GAPILL", SidebarTab::Defense, (8, 4));
    let frame = advance_commands(&mut fixture, &[first, second]);
    // Supplied nonlocal House identity for the output consumer; this does
    // not claim a second House's production or native player initialization.
    let remote = fixture.sim.intern("Russians");
    for local_house in [None, Some(remote)] {
        assert_eq!(consume_frame_outputs(&mut fixture, &frame, local_house), 0);
        assert!(fixture.input.targeting_mode.is_none());
        let saved = fixture.input.saved_building_placement.as_ref().unwrap();
        assert_eq!(saved.target.type_id(), "GAPILL");
        assert_eq!(saved.target.product_id, Some(second_product));
        assert_eq!(saved.target.owner, fixture.owner);
    }
    let owner = fixture.owner;
    assert_eq!(consume_frame_outputs(&mut fixture, &frame, Some(owner)), 0);
    assert!(fixture.input.targeting_mode.is_none());
    assert!(fixture.input.saved_building_placement.is_none());
}

#[test]
fn remote_other_category_abandon_does_not_clear_the_current_building() {
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let preview = arm_gapowr_with_preview(&mut fixture);
    let pending = fixture.input.targeting_mode.clone();
    let abandon = cancel_envelope(&fixture, "GAPILL");
    let frame = advance_commands(&mut fixture, &[abandon]);
    let remote = fixture.sim.intern("Russians");
    assert_eq!(consume_frame_outputs(&mut fixture, &frame, Some(remote)), 0);
    assert_eq!(fixture.input.targeting_mode, pending);
    assert_same_preview(
        fixture.input.building_placement_preview.as_ref().unwrap(),
        &preview,
    );
    let owner = fixture.owner;
    assert_eq!(consume_frame_outputs(&mut fixture, &frame, Some(owner)), 0);
    assert!(fixture.input.targeting_mode.is_none());
    assert!(fixture.input.building_placement_preview.is_none());
}

#[test]
fn fresh_targeting_reset_drops_current_and_saved_without_consuming_factories() {
    let Some(mut fixture) = paid_ready_fixture() else {
        return;
    };
    let identities = ready_identities(&fixture);
    submit_ready_building(&mut fixture, "GAPOWR", SidebarTab::Building, (8, 4));
    assert!(press_ready_cameo(
        &mut fixture,
        "GAPILL",
        SidebarTab::Defense
    ));
    assert!(fixture.input.saved_building_placement.is_some());
    let hash = fixture.sim.state_hash();
    fixture.input.reset_targeting_for_new_world();

    assert!(fixture.input.targeting_mode.is_none());
    assert!(fixture.input.building_placement_preview.is_none());
    assert!(fixture.input.saved_building_placement.is_none());
    assert!(fixture.input.building_placement_issuer().is_none());
    assert_eq!(ready_identities(&fixture), identities);
    assert_eq!(fixture.sim.state_hash(), hash);
    assert!(press_ready_cameo(
        &mut fixture,
        "GAPOWR",
        SidebarTab::Building
    ));
    assert_eq!(
        fixture.input.building_placement_issuer(),
        Some(fixture.owner)
    );
    // Exercises the input owner's reset; fresh-world production integration
    // is validated separately at the scenario-installation boundary.
    // It does not execute held saved-load/scenario replacement or claim that
    // native RuleType pointers live across a world replacement.
}
