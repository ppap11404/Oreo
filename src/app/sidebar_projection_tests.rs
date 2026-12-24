//! Production rules/admission -> retained strip -> displayed/clicked identity.
//! Native ordering goldens are separate from the bounded admission fixture.

use std::collections::HashSet;
use super::sidebar_projection::{SidebarModel, SidebarProjectionState, cameo_candidates};
use crate::assets::csf_file::CsfFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::house_state::HouseState;
use crate::sim::intern::InternedId;
use crate::sim::production::{BuildOption, all_build_options_for_owner};
use crate::sim::world::{LifecycleOutput, Simulation};
use crate::ui::sidebar::cameo_order::{Cameo, CameoId, CameoReconcile};
use crate::ui::sidebar::gadget_flash::SidebarGadgetState;
use crate::ui::sidebar::{
    ArmedSidebarEntry, SidebarAction, SidebarChromeLayoutSpec, SidebarTab, SidebarView,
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

impl SidebarModel {
    /// Strip/projection fixtures below supply their admitted identities;
    /// real Building admission is exercised separately through production.
    pub(super) fn reconcile_fixture(
        &mut self,
        owner: InternedId,
        candidates: &[Cameo],
        rows: usize,
        ares: bool,
    ) -> CameoReconcile {
        let additions: Vec<_> = candidates
            .iter()
            .filter_map(|item| match item.id {
                CameoId::Object(id) if item.available => Some(id),
                _ => None,
            })
            .collect();
        for &type_id in &additions {
            self.apply_lifecycle_output(
                &LifecycleOutput::SidebarConstructionOption { owner, type_id },
                Some(owner),
                ares,
            );
        }
        self.reconcile_cameos(owner, candidates, rows, &additions, ares)
    }
}

fn world(rules: &RuleSet, factories: &[&str]) -> (Simulation, InternedId) {
    let mut sim = Simulation::with_seed(0x6A84_2000);
    sim.intern_rule_type_ids(rules);
    sim.resolve_type_handles(rules);
    let owner = sim.intern("Americans");
    let mut house = HouseState::new(owner, 0, None, true, 50_000, 10);
    house.project_country_mults(rules, sim.interner());
    sim.houses_mut_for_test().register(house);
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(owner));
    crate::sim::arena_fixture::flat_ground(&mut sim, rules);
    for (index, name) in factories.iter().enumerate() {
        let x = 4 + (index % 4) as u16 * 7;
        let y = 4 + (index / 4) as u16 * 7;
        sim.spawn_object(name, "Americans", x, y, 0, rules)
            .unwrap_or_else(|| panic!("place sidebar fixture factory {name}"));
    }
    (sim, owner)
}

/// The view revision is the redraw gate's sidebar input: an equal view
/// republished by the per-pass gadget refresh keeps it, any change moves it.
#[test]
fn only_a_changed_view_moves_the_view_revision() {
    let rules = RuleSet::from_ini_with_fixed_art_for_test(
        &crate::sim::arena_fixture::clear_ground_ini("[Countries]\n0=Americans\n"),
        &crate::rules::ini_parser::IniFile::empty(),
    )
    .unwrap();
    let (sim, owner) = world(&rules, &[]);
    let options = all_build_options_for_owner(&sim, &rules, "Americans");
    let mut projection = SidebarProjectionState::default();
    projection.model.reconcile_fixture(owner, &[], 4, false);
    let drawn = view(&sim, &options, &projection, SidebarTab::Building, 600.0);
    projection.replace_view(Some(drawn.clone()));
    let first = projection.view_revision();
    let placement = projection.placement_revision();
    projection.replace_view(Some(drawn.clone()));
    assert_eq!(projection.view_revision(), first);
    let mut richer = drawn;
    richer.credits += 25;
    projection.replace_view(Some(richer.clone()));
    let second = projection.view_revision();
    assert_ne!(second, first);
    assert_eq!(projection.placement_revision(), placement);
    richer.scroll_down_button.disabled = !richer.scroll_down_button.disabled;
    projection.replace_view(Some(richer));
    assert_ne!(projection.placement_revision(), placement);
    let third = projection.view_revision();
    projection.replace_view(None);
    assert_ne!(projection.view_revision(), third);
}

/// A render notes the revision of the view it drew and reads that view
/// back from the projection: found while it stands, gone once replaced.
#[test]
fn a_noted_view_revision_finds_its_view_until_it_changes() {
    let rules = RuleSet::from_ini_with_fixed_art_for_test(
        &crate::sim::arena_fixture::clear_ground_ini("[Countries]\n0=Americans\n"),
        &crate::rules::ini_parser::IniFile::empty(),
    )
    .unwrap();
    let (sim, owner) = world(&rules, &[]);
    let options = all_build_options_for_owner(&sim, &rules, "Americans");
    let mut projection = SidebarProjectionState::default();
    projection.model.reconcile_fixture(owner, &[], 4, false);
    let mut drawn = view(&sim, &options, &projection, SidebarTab::Building, 600.0);
    projection.replace_view(Some(drawn.clone()));
    let noted = projection.view_revision();
    assert_eq!(projection.view_at(noted), Some(&drawn));
    drawn.credits += 25;
    projection.replace_view(Some(drawn));
    assert_eq!(projection.view_at(noted), None);
    assert!(projection.view_at(projection.view_revision()).is_some());
}

/// The per-pass gadget refresh keeps a view built from the same inputs,
/// strips and Factory links; a change to any of them builds it again.
#[test]
fn a_built_view_holds_only_while_its_inputs_and_strips_hold() {
    use super::sidebar_projection::{SidebarSimInputs, SidebarViewInputs};
    use std::sync::Arc;
    let rules = RuleSet::from_ini_with_fixed_art_for_test(
        &crate::sim::arena_fixture::clear_ground_ini("[Countries]\n0=Americans\n"),
        &crate::rules::ini_parser::IniFile::empty(),
    )
    .unwrap();
    let (sim, owner) = world(&rules, &[]);
    let options = all_build_options_for_owner(&sim, &rules, "Americans");
    let mut projection = SidebarProjectionState::default();
    projection.model.reconcile_fixture(owner, &[], 4, false);
    let kept = Arc::new(SidebarSimInputs::derive(
        &sim,
        &rules,
        "Americans",
        &Default::default(),
    ));
    let inputs = |sim: &Arc<SidebarSimInputs>, tab| SidebarViewInputs {
        spec: SidebarChromeLayoutSpec::stock(),
        frame: crate::ui::sidebar::SidebarFrame::native(800, 600),
        tab,
        credits: 50_000,
        sim: Arc::clone(sim),
        button_sizes: [None; 7],
        armed: None,
        supers: Vec::new(),
        gadgets: SidebarGadgetState::new(),
        grids: Vec::new(),
    };
    let drawn = view(&sim, &options, &projection, SidebarTab::Building, 600.0);
    projection.replace_built_view(drawn, inputs(&kept, SidebarTab::Building));
    assert!(projection.view_holds_for(&inputs(&kept, SidebarTab::Building)));
    assert!(!projection.view_holds_for(&inputs(&kept, SidebarTab::Defense)));
    let derived = Arc::new(SidebarSimInputs::derive(
        &sim,
        &rules,
        "Americans",
        &Default::default(),
    ));
    assert!(!projection.view_holds_for(&inputs(&derived, SidebarTab::Building)));
    projection.model.set_scroll_row(SidebarTab::Building, 1);
    assert!(!projection.view_holds_for(&inputs(&kept, SidebarTab::Building)));
}

fn view(
    sim: &Simulation,
    options: &[BuildOption],
    projection: &SidebarProjectionState,
    tab: SidebarTab,
    height: f32,
) -> SidebarView {
    view_with_gadgets(
        sim,
        options,
        projection,
        tab,
        height,
        &SidebarGadgetState::new(),
    )
}

fn view_with_gadgets(
    sim: &Simulation,
    options: &[BuildOption],
    projection: &SidebarProjectionState,
    tab: SidebarTab,
    height: f32,
    gadgets: &SidebarGadgetState,
) -> SidebarView {
    build_sidebar_view_with_spec(
        SidebarChromeLayoutSpec::stock(),
        crate::ui::sidebar::SidebarFrame::native(800, height as u32),
        tab,
        50_000,
        1_000,
        0,
        None,
        &[],
        options,
        &[],
        None,
        Some(sim.interner()),
        &[],
        gadgets,
        None,
        None,
        None,
        None,
        [None; 2],
        projection.model.cameo_strips(),
    )
}

// The native insertion order and top row: Ares 3.0 inserts at its own
// lower bound (1002C2D0, hook 0x6A8710) and keeps the top cameo row after
// a removal (1002C660, hook 0x6AA600); see docs/en/ares-sidebar-ui-hooks.md.
// The native insertion order and top row: Ares 3.0 inserts at its own
// lower bound (1002C2D0, hook 0x6A8710) and keeps the top cameo row after
// a removal (1002C660, hook 0x6AA600); see docs/en/ares-sidebar-ui-hooks.md.
// The native insertion order and top row: Ares 3.0 inserts at its own
// lower bound (1002C2D0, hook 0x6A8710) and keeps the top cameo row after
// a removal (1002C660, hook 0x6AA600); see docs/en/ares-sidebar-ui-hooks.md.
#[test]
fn a_house_recheck_stays_pending_until_the_projection_runs_it() {
    for ares_way in [false, true] {
        let _ares = crate::rules::ares_switch::read_ares_way(ares_way);
        // House4F92E2 is event-driven, so the strip pass it requested must run in
        // the frame that produced it rather than wait for the next player input.
        let mut projection = SidebarProjectionState::default();
        let owner = InternedId::default();
        assert!(!projection.model.cameo_recheck_pending());
        projection.model.apply_lifecycle_output(
            &LifecycleOutput::SidebarRecalculated { owner },
            Some(owner),
            ares_way,
        );
        assert!(projection.model.cameo_recheck_pending());
        projection.model.reconcile_cameos(owner, &[], 3, &[], false);
        assert!(!projection.model.cameo_recheck_pending());
    }
}

#[test]
#[ignore = "slow; CI runs it"]
fn building_production_darkens_other_cameos_until_cancelled() {
    for ares_way in [false, true] {
        let _ares = crate::rules::ares_switch::read_ares_way(ares_way);
        let Some(rules) =
            crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")
                .map(|retail| retail.rules)
        else {
            return;
        };
        let (mut sim, owner) = world(&rules, &["GACNST", "GAPOWR", "GAPILE"]);
        let options = all_build_options_for_owner(&sim, &rules, "Americans");
        let candidates = cameo_candidates(&sim, &rules, None, owner, &options, &[]);
        let mut projection = SidebarProjectionState::default();
        projection.model.reconcile_fixture(owner, &candidates, 12, false);
        let drawn = view(&sim, &options, &projection, SidebarTab::Building, 1200.0);
        projection.replace_view(Some(drawn));
        assert!(
            crate::sim::production::enqueue_by_type(
                &mut sim,
                &rules,
                "Americans",
                "GAPOWR",
                &mut crate::sim::world::FrameEffects::default(),
                false,
            )
            .is_ok()
        );
        for output in sim.take_lifecycle_outputs_for_test() {
            projection.model.apply_lifecycle_output(&output, Some(owner), ares_way);
        }
        projection.model.reconcile_factory_links(&sim, owner);
        projection.refresh_cameo_draw_state(
            &sim,
            &frame_for(&sim, &rules, owner),
            &rules,
            owner,
            None,
        );
        let items = &projection.view().unwrap().items;
        assert!(
            items
                .iter()
                .find(|item| item.type_id == "GAPOWR")
                .unwrap()
                .enabled
        );
        assert!(
            !items
                .iter()
                .find(|item| item.type_id == "GAPILE")
                .unwrap()
                .enabled,
            "StripDraw6A95C8..6A95E9 sees an active request anywhere in the strip"
        );
        assert!(sim.suspend_production_for_test(
            "Americans",
            crate::sim::production::ProductionCategory::Building,
        ));
        projection.refresh_cameo_draw_state(
            &sim,
            &frame_for(&sim, &rules, owner),
            &rules,
            owner,
            None,
        );
        assert!(
            projection
                .view()
                .unwrap()
                .items
                .iter()
                .find(|item| item.type_id == "GAPOWR")
                .unwrap()
                .is_on_hold
        );
        assert!(
            !projection
                .view()
                .unwrap()
                .items
                .iter()
                .find(|item| item.type_id == "GAPILE")
                .unwrap()
                .enabled
        );
        assert!(
            crate::sim::production::enqueue_by_type(
                &mut sim,
                &rules,
                "Americans",
                "GAPOWR",
                &mut crate::sim::world::FrameEffects::default(),
                false,
            )
            .is_ok()
        );
        for _ in 0..4096 {
            let frame = sim
                .advance_app_frame(
                    &[],
                    &rules,
                    67,
                    crate::sim::world::TickLane::Ordinary,
                    &mut crate::sim::world::FrameEffects::default(),
                )
                .unwrap();
            for output in &frame.lifecycle_outputs {
                projection.model.apply_lifecycle_output(output, Some(owner), ares_way);
            }
            projection.refresh_cameo_draw_state(
                &sim,
                &frame_for(&sim, &rules, owner),
                &rules,
                owner,
                None,
            );
            if projection
                .view()
                .unwrap()
                .items
                .iter()
                .any(|item| item.type_id == "GAPOWR" && item.is_ready)
            {
                break;
            }
        }
        let items = &projection.view().unwrap().items;
        let power = items.iter().find(|item| item.type_id == "GAPOWR").unwrap();
        assert!(power.enabled && power.is_ready && power.progress == 1.0);
        assert!(
            !items
                .iter()
                .find(|item| item.type_id == "GAPILE")
                .unwrap()
                .enabled,
            "ready-to-place still owns the strip"
        );
        assert!(crate::sim::production::cancel_production_for_owner(
            &mut sim,
            &rules,
            "Americans",
            crate::sim::production::ProductionCancellation::Type {
                type_id: "GAPOWR".into(),
                naval: false
            },
            false,
            &mut crate::sim::world::FrameEffects::default(),
        ));
        for output in sim.take_lifecycle_outputs_for_test() {
            projection.model.apply_lifecycle_output(&output, Some(owner), ares_way);
        }
        projection.model.reconcile_factory_links(&sim, owner);
        projection.refresh_cameo_draw_state(
            &sim,
            &frame_for(&sim, &rules, owner),
            &rules,
            owner,
            None,
        );
        assert!(
            projection
                .view()
                .unwrap()
                .items
                .iter()
                .find(|item| item.type_id == "GAPILE")
                .unwrap()
                .enabled,
            "cancellation releases the strip without another input"
        );
        let power = projection
            .view()
            .unwrap()
            .items
            .iter()
            .find(|item| item.type_id == "GAPOWR")
            .unwrap();
        assert!(!power.is_ready && !power.is_on_hold && power.progress == 0.0);
    }
}

#[test]
fn a_retained_cameo_darkens_on_the_frame_its_restriction_appears() {
    // `StripClass::Draw @ 0x006A9540` re-asks `FindFactory(1, 1, 1)`,
    // `CanBuild(type, 0, 0)` and `CheckBuildLimit` for every entry it draws.
    // A BuildLimit reached between two House passes must darken the retained
    // cameo without another projection rebuild or an unrelated input.
    let Some(rules) = crate::rules::retail_ini_fixture::retail_unlayered_rules_with_art() else {
        return;
    };
    let (mut sim, owner) = world(
        &rules,
        &[
            "GACNST", "GAPOWR", "GAPILE", "GAREFN", "GAWEAP", "GAAIRC", "GATECH",
        ],
    );
    let options = all_build_options_for_owner(&sim, &rules, "Americans");
    let candidates = cameo_candidates(&sim, &rules, None, owner, &options, &[]);
    let mut projection = SidebarProjectionState::default();
    projection.model.reconcile_fixture(owner, &candidates, 12, false);
    // Retail `BuildLimit=1` types on both factory kinds: the Chronosphere on
    // the Buildings factory and Tanya on the house's Infantry factory.
    let drawn_state = |projection: &SidebarProjectionState, type_id: &str| {
        let item = projection
            .view()
            .expect("reviewed projection")
            .items
            .iter()
            .find(|item| item.type_id == type_id)
            .unwrap_or_else(|| panic!("the base admits the {type_id} cameo"));
        (item.enabled, item.at_build_limit)
    };
    let drawn = view(&sim, &options, &projection, SidebarTab::Defense, 2400.0);
    projection.replace_view(Some(drawn));
    projection.refresh_cameo_draw_state(&sim, &frame_for(&sim, &rules, owner), &rules, owner, None);
    assert_eq!(drawn_state(&projection, "GACSPH"), (true, false));

    // The house builds the one Chronosphere its `BuildLimit=1` allows.
    sim.spawn_object("GACSPH", "Americans", 30, 4, 0, &rules)
        .expect("place the Chronosphere");
    projection.refresh_cameo_draw_state(&sim, &frame_for(&sim, &rules, owner), &rules, owner, None);
    assert_eq!(
        drawn_state(&projection, "GACSPH"),
        (false, true),
        "the retained cameo draws the unavailable overlay and gates the press"
    );

    let drawn = view(&sim, &options, &projection, SidebarTab::Infantry, 2400.0);
    projection.replace_view(Some(drawn));
    projection.refresh_cameo_draw_state(&sim, &frame_for(&sim, &rules, owner), &rules, owner, None);
    assert_eq!(drawn_state(&projection, "TANY"), (true, false));
    sim.spawn_object("TANY", "Americans", 4, 20, 0, &rules)
        .expect("place Tanya");
    projection.refresh_cameo_draw_state(&sim, &frame_for(&sim, &rules, owner), &rules, owner, None);
    assert_eq!(
        drawn_state(&projection, "TANY"),
        (false, true),
        "the same Draw queries cover a house factory's retained infantry cameo"
    );
}

#[test]
fn retail_rules_admission_and_csf_names_keep_the_same_identity_in_every_view() {
    // Extracted RULESMD/ARTMD are an explicit base-rules fixture, not a claim
    // about all mode/map layers. The separate native replay supplies order.
    let Some(rules) = crate::rules::retail_ini_fixture::retail_unlayered_rules_with_art() else {
        return;
    };
    let (sim, owner) = world(
        &rules,
        &[
            "GACNST", "GAPOWR", "GAPILE", "GAREFN", "GAWEAP", "GAAIRC", "GATECH",
        ],
    );
    let options = all_build_options_for_owner(&sim, &rules, "Americans");
    let csf = crate::rules::retail_ini_fixture::retail_assets().map(|(_, assets)| {
        let selected = assets
            .load_file_from_mix("ra2md.csf")
            .expect("retail active-YR string table");
        CsfFile::from_bytes(&selected.bytes).unwrap()
    });
    let candidates = cameo_candidates(&sim, &rules, csf.as_ref(), owner, &options, &[]);
    let mut projection = SidebarProjectionState::default();
    assert!(
        !projection
            .model.reconcile_fixture(owner, &candidates, 3, false)
            .build_inserted()
    );
    let visible: HashSet<_> = options
        .iter()
        .filter(|item| item.visible_in_sidebar())
        .map(|item| item.type_id)
        .collect();
    assert!(
        visible.contains(&sim.interner().get("E1").unwrap()),
        "placed Allied barracks exposes the GI"
    );
    assert!(
        !visible.contains(&sim.interner().get("E2").unwrap()),
        "foreign infantry is not admitted by the Allied factory"
    );
    let mut observed = HashSet::new();
    for tab in SidebarTab::all() {
        let view = view(&sim, &options, &projection, tab, 2400.0);
        for item in &view.items {
            let id = sim.interner().get(&item.type_id).unwrap();
            assert!(
                observed.insert(id),
                "no duplicate projected identity: {}",
                item.type_id
            );
            assert!(visible.contains(&id));
            let kind = rules.object(&item.type_id).unwrap();
            let label = kind.ui_name.as_deref().unwrap();
            let expected_name = csf
                .as_ref()
                .map_or_else(|| label.to_string(), |csf| csf.text(label).into_owned());
            assert_eq!(item.display_name, expected_name);
            assert_eq!(item.cost, Some(sim.cost_of(owner, kind, &rules)));
            assert!(
                matches!(hit_test_item(item, false, false), SidebarAction::CameoPress { type_id, .. } if type_id == item.type_id)
            );
        }
    }
    assert_eq!(observed, visible);
}

/// Supplied charge/hold flags isolate retained membership from the live click
/// decision. Native CanFire/Select controls and real retail power transitions
/// are covered separately by the superweapon cameo tests.
#[test]
fn superweapon_retained_cameo_keeps_identity_through_hold_and_recovery() {
    use crate::app::input::state::MatchInputState;
    use crate::app::input::superweapon_cameo::{self, SuperWeaponClick};
    use crate::app::types::TargetingMode;
    use crate::sim::superweapon::{SuperWeaponInstance, superweapon_views_for_owner};

    fn sw_cameo(
        sim: &Simulation,
        rules: &RuleSet,
        owner: InternedId,
        projection: &mut SidebarProjectionState,
        armed: Option<&ArmedSidebarEntry>,
    ) -> (crate::ui::sidebar::SidebarItem, CameoReconcile) {
        let sw_views = superweapon_views_for_owner(sim, rules, &owner);
        let candidates = cameo_candidates(sim, rules, None, owner, &[], &sw_views);
        let change = projection.model.reconcile_cameos(owner, &candidates, 3, &[], false);
        let ids: Vec<_> = projection
            .model.cameo_strips()
            .items(SidebarTab::Defense)
            .iter()
            .map(|entry| entry.id)
            .collect();
        assert_eq!(ids, vec![CameoId::SuperWeapon(sw_views[0].type_id)]);
        let mut sidebar = build_sidebar_view_with_spec(
            SidebarChromeLayoutSpec::stock(),
            crate::ui::sidebar::SidebarFrame::native(800, 430),
            SidebarTab::Defense,
            50_000,
            1_000,
            0,
            None,
            &[],
            &[],
            &[],
            armed,
            Some(sim.interner()),
            &sw_views,
            &SidebarGadgetState::new(),
            None,
            None,
            None,
            None,
            [None; 2],
            projection.model.cameo_strips(),
        );
        assert_eq!(
            sidebar.items.len(),
            1,
            "one retained Super, without duplicates"
        );
        // The per-frame receiver must restore the live Super display without
        // rebuilding membership; drain transitions use this same receiver.
        sidebar.items[0].super_weapon_display = None;
        projection.model.apply_cameo_draw_state(
            &mut sidebar,
            sim,
            &frame_for(sim, rules, owner),
            rules,
            owner,
            None,
        );
        assert_eq!(
            sidebar.items[0].super_weapon_display,
            Some(sw_views[0].display)
        );
        (sidebar.items[0].clone(), change)
    }

    fn click(
        sim: &Simulation,
        rules: &RuleSet,
        owner: InternedId,
        item: &crate::ui::sidebar::SidebarItem,
        right: bool,
        input: &mut MatchInputState,
        gadgets: &mut SidebarGadgetState,
    ) -> SuperWeaponClick {
        let SidebarAction::SuperWeaponPress {
            section,
            right: routed_right,
        } = hit_test_item(item, right, false)
        else {
            panic!("held and charging cameos must still forward their press");
        };
        assert_eq!(section, "NukeSpecial");
        assert_eq!(routed_right, right);
        let views = superweapon_views_for_owner(sim, rules, &owner);
        superweapon_cameo::press(
            input,
            gadgets,
            views.iter().find(|view| view.display_name == section),
            rules.super_weapon(&section).unwrap().action.as_deref(),
            right,
        )
    }

    let rules = RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(
        "[InfantryTypes]\n[VehicleTypes]\n[AircraftTypes]\n[BuildingTypes]\n\
         [SuperWeaponTypes]\n0=NukeSpecial\n\
         [NukeSpecial]\nType=MultiMissile\nAction=Nuke\nRechargeTime=10\nIsPowered=yes\n",
    ))
    .unwrap();
    let mut sim = Simulation::with_seed(0);
    let owner = sim.intern("Americans");
    sim.houses_mut_for_test()
        .register(HouseState::new(owner, 0, None, true, 0, 10));
    let sw_type = sim.intern("NukeSpecial");
    let mut instance = SuperWeaponInstance::new(sw_type, owner, 0);
    instance.set_is_active_for_test(true);
    instance.set_is_ready_for_test(true);
    sim.super_weapons_mut_for_test()
        .entry(owner)
        .or_default()
        .insert(sw_type, instance);
    let mut projection = SidebarProjectionState::default();
    let (online, initial) = sw_cameo(&sim, &rules, owner, &mut projection, None);
    assert!(online.enabled && online.is_ready);
    assert_eq!(
        initial
            .transitions()
            .tab_button_disabled(SidebarTab::Defense),
        Some(false)
    );

    sim.super_weapons_mut_for_test()
        .get_mut(&owner)
        .unwrap()
        .get_mut(&sw_type)
        .unwrap()
        .set_is_suspended_for_test(true);
    let (held, change) = sw_cameo(&sim, &rules, owner, &mut projection, None);
    assert_eq!(
        change,
        CameoReconcile::default(),
        "hold keeps the retained entry"
    );
    // A held Super cannot fire, so StripDraw never darkens it (6A99B5).
    assert!(held.enabled && held.is_ready);
    let mut input = MatchInputState::new(Default::default());
    let mut gadgets = SidebarGadgetState::new();
    input.begin_building_placement("BUILDING", 0, owner);
    gadgets.repair_mode_on = true;
    // Cached online draw flags cannot admit the newly held live Super.
    assert_eq!(
        click(
            &sim,
            &rules,
            owner,
            &online,
            false,
            &mut input,
            &mut gadgets
        ),
        SuperWeaponClick::Refused
    );
    assert!(
        input
            .targeting_mode
            .as_ref()
            .unwrap()
            .as_building_placement()
            .is_some()
    );
    assert!(gadgets.repair_mode_on);

    input.targeting_mode = Some(TargetingMode::SuperWeapon("NukeSpecial".into()));
    let (armed_held, change) = sw_cameo(
        &sim,
        &rules,
        owner,
        &mut projection,
        Some(&ArmedSidebarEntry::SuperWeapon("NukeSpecial".into())),
    );
    assert_eq!(change, CameoReconcile::default());
    assert!(armed_held.is_armed);
    assert_eq!(
        click(
            &sim,
            &rules,
            owner,
            &armed_held,
            false,
            &mut input,
            &mut gadgets
        ),
        SuperWeaponClick::Refused
    );
    assert_eq!(
        input.targeting_mode.as_ref().unwrap().as_super_weapon(),
        Some("NukeSpecial")
    );
    assert_eq!(
        click(&sim, &rules, owner, &held, true, &mut input, &mut gadgets),
        SuperWeaponClick::None
    );
    assert!(
        input.targeting_mode.is_none(),
        "held right-click cancels targeting"
    );

    sim.super_weapons_mut_for_test()
        .get_mut(&owner)
        .unwrap()
        .get_mut(&sw_type)
        .unwrap()
        .set_is_suspended_for_test(false);
    let (recovered, change) = sw_cameo(&sim, &rules, owner, &mut projection, None);
    assert_eq!(
        change,
        CameoReconcile::default(),
        "recovery does not reinsert the cameo"
    );
    assert!(recovered.enabled && recovered.is_ready);
    // Cached offline draw flags cannot veto the now-admitted live Super.
    assert_eq!(
        click(&sim, &rules, owner, &held, false, &mut input, &mut gadgets),
        SuperWeaponClick::Target
    );
    assert!(!gadgets.repair_mode_on);
    assert_eq!(
        input.targeting_mode.as_ref().unwrap().as_super_weapon(),
        Some("NukeSpecial")
    );

    sim.super_weapons_mut_for_test()
        .get_mut(&owner)
        .unwrap()
        .get_mut(&sw_type)
        .unwrap()
        .set_is_ready_for_test(false);
    let (charging, change) = sw_cameo(&sim, &rules, owner, &mut projection, None);
    assert_eq!(
        change,
        CameoReconcile::default(),
        "charging keeps membership too"
    );
    assert!(!charging.is_ready);
    assert_eq!(
        click(
            &sim,
            &rules,
            owner,
            &charging,
            false,
            &mut input,
            &mut gadgets
        ),
        SuperWeaponClick::Refused
    );
}
