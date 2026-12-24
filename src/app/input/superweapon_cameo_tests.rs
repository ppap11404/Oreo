use super::*;
use crate::app::input::commands::{PlaceAction, special_place_type};
use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
use crate::sim::superweapon::{SuperWeaponInstance, superweapon_views_for_owner};
use crate::sim::world::Simulation;
use crate::ui::sidebar::{self, SidebarAction, SidebarChromeLayoutSpec, SidebarItem, SidebarTab};

fn sidebar_item(
    sim: &Simulation,
    rules: &RuleSet,
    owner: InternedId,
    section: &str,
) -> SidebarItem {
    let views = superweapon_views_for_owner(sim, rules, &owner);
    let cameos = sidebar::cameo_order::CameoStrips::layout_fixture(&[], &[], &views);
    let view = sidebar::build_sidebar_view_with_spec(
        SidebarChromeLayoutSpec::stock(),
        sidebar::SidebarFrame::native(800, 600),
        SidebarTab::Defense,
        0,
        0,
        0,
        None,
        &[],
        &[],
        &[],
        None,
        Some(sim.interner()),
        &views,
        &SidebarGadgetState::default(),
        None,
        None,
        None,
        None,
        [None; 2],
        &cameos,
    );
    view.items
        .into_iter()
        .find(|item| item.super_weapon_section.as_deref() == Some(section))
        .expect("visible Super cameo")
}

/// The chrome's cameo node and hit_test_item the retained driver uses.
/// Unavailable drawing does not disable the native press event.
fn gadget_press(item: &SidebarItem, right: bool) -> SidebarAction {
    let r = item.rect;
    let rect = vera20k_gui::Rect::new(r.x as i32, r.y as i32, r.w as i32, r.h as i32);
    let (slot, right_marker) = crate::app::input::chrome_input::press_cameo(
        &[rect],
        r.x as i32 + 2,
        r.y as i32 + 2,
        right,
    )
    .expect("the cameo fires on the press");
    assert_eq!(slot, 0, "the one cameo, id ID_CAMEO_BASE");
    sidebar::hit_test_item(item, right_marker, false)
}

#[test]
fn npatch_action_name_names_the_armed_type_and_drops_when_off() {
    let ini = IniFile::from_str(
        "[SuperWeaponTypes]\n0=IronCurtainSpecial\n\
         [IronCurtainSpecial]\nType=IronCurtain\nAction=NewIronCurtain\n",
    );
    let rules = RuleSet::from_ini(&ini).unwrap();
    assert_eq!(
        special_place_type(
            &rules,
            "IronCurtainSpecial",
            PlaceAction::Stock("NewIronCurtain"),
        ),
        Some("IronCurtainSpecial")
    );

    let off = RuleSet::from_ini(&IniFile::from_str(
        "[General]\nNPatch=no\n\
         [SuperWeaponTypes]\n0=IronCurtainSpecial\n\
         [IronCurtainSpecial]\nType=IronCurtain\nAction=NewIronCurtain\n",
    ))
    .unwrap();
    assert_eq!(
        special_place_type(
            &off,
            "IronCurtainSpecial",
            PlaceAction::Stock("NewIronCurtain"),
        ),
        None
    );
}

#[path = "superweapon_cameo_retail_tests.rs"]
mod retail_tests;
