//! Original Unit73CF70 body-light controls through the production selector.

use super::*;
use crate::app::presentation::frame::ObjectRecord;
use crate::map::entities::EntityCategory;
use crate::map::resolved_terrain::{test_grid, test_smudge_cell};
use crate::rules::ini_parser::IniFile;
use crate::sim::combat::Health;
use crate::sim::components::DriveCoord;
use crate::sim::game_entity::GameEntity;
use crate::sim::scenario_session::{ScenarioLightProfileUnits, ScenarioLightingState};
/// A smoothed body's side-cell arm (`0x0073D078..0x0073D0BB`) reads the
/// cell the body is drawn in: a tank drawn over a flagged side cell a cell
/// east of its Location loses 500 there, and keeps its light at its own cell.
#[test]
fn a_smoothed_tank_reads_its_side_cell_where_it_is_drawn() {
    use crate::map::bridge_facts::BRIDGE_FLAG_EXTRA_SIDE;
    let terrain = test_grid(8, 8, |x, y| {
        let mut cell = test_smudge_cell(x, y);
        if (x, y) == (3, 2) {
            cell.bridge_facts.raw_flags = BRIDGE_FLAG_EXTRA_SIDE;
        }
        cell
    });
    let mut rules = RuleSet::from_ini(&IniFile::from_str("[VehicleTypes]\n0=TANK\n")).unwrap();
    rules.general.extra_unit_light = 200;
    let mut sim = Simulation::new();
    let owner = sim.intern("OWNER");
    let kind = sim.intern("TANK");
    let mut unit = GameEntity::new_at_frame_zero_for_test(
        1,
        2,
        2,
        0,
        0,
        owner,
        Health::new(100),
        kind,
        EntityCategory::Unit,
        0,
        5,
        true,
    );
    unit.position.put_location(DriveCoord {
        x: 2 * 256 + 128,
        y: 2 * 256 + 128,
        z: 0,
    });
    let cells = NativeCellQuery::isolated(&terrain);
    let record = ObjectRecord::of_test_in(&unit, Some(&terrain), &rules);
    let drawn_in_side_cell = DriveCoord {
        x: 3 * 256 + 16,
        y: 2 * 256 + 128,
        z: 0,
    };
    assert_eq!(body_extra_light(&record, &rules, &sim, Some(&cells)), 200);
    assert_eq!(
        body_extra_light_at(&record, None, &rules, &sim, Some(&cells)),
        200
    );
    assert_eq!(
        body_extra_light_at(
            &record,
            Some(drawn_in_side_cell),
            &rules,
            &sim,
            Some(&cells)
        ),
        -300
    );
    assert_eq!(body_light_cell((2, 2), Some(drawn_in_side_cell)), (3, 2));
    assert_eq!(body_light_cell((2, 2), None), (2, 2));
}

/// A smoothed aircraft's height term reads where it is drawn, as its cell
/// does: AircraftClass::Draw_It takes both at its Location (GetHeight at
/// `0x004148F9`, the cell at `0x00414919`). Its tick has it 1000 leptons
/// over flat ground; drawn still over the four-level cliff top it left, it
/// is lit by its height over that cliff top.
#[test]
fn a_smoothed_aircraft_reads_its_height_where_it_is_drawn() {
    let terrain = test_grid(8, 8, |x, y| {
        let mut cell = test_smudge_cell(x, y);
        if (x, y) == (3, 2) {
            cell.level = 4;
        }
        cell
    });
    let mut rules = RuleSet::from_ini(&IniFile::from_str("[AircraftTypes]\n0=PLANE\n")).unwrap();
    rules.general.extra_aircraft_light = 50;
    let mut sim = Simulation::new();
    let mut normal = ScenarioLightProfileUnits::normal_default();
    normal.level_units = 10;
    *sim.session_mut_for_test().lighting_mut() = ScenarioLightingState::new(
        normal,
        ScenarioLightProfileUnits::ion_default(),
        ScenarioLightProfileUnits::dominator_default(),
        1,
        1,
    );
    let owner = sim.intern("OWNER");
    let kind = sim.intern("PLANE");
    let mut plane = GameEntity::new_at_frame_zero_for_test(
        1,
        2,
        2,
        0,
        0,
        owner,
        Health::new(100),
        kind,
        EntityCategory::Aircraft,
        0,
        5,
        true,
    );
    plane.position.put_location(DriveCoord {
        x: 2 * 256 + 128,
        y: 2 * 256 + 128,
        z: 1000,
    });
    let cells = NativeCellQuery::isolated(&terrain);
    let record = ObjectRecord::of_test_in(&plane, Some(&terrain), &rules);
    assert_eq!(record.place.flight_height, 1000);
    let over_the_cliff_top = DriveCoord {
        x: 3 * 256 + 16,
        y: 2 * 256 + 128,
        z: 1000,
    };
    // A level for each two levels of height: 1000 is four, 584 two.
    let lit = |height| aircraft_extra_light(50, height, false, &sim.session().lighting());
    assert_eq!(lit(1000), 90);
    assert_eq!(lit(1000 - 4 * 104), 70);
    assert_eq!(
        body_extra_light_at(&record, None, &rules, &sim, Some(&cells)),
        90
    );
    assert_eq!(
        body_extra_light_at(
            &record,
            Some(over_the_cliff_top),
            &rules,
            &sim,
            Some(&cells)
        ),
        70
    );
}

/// Ares UnitClass_DrawVXL_Deactivated1004CEA0 (hook73C143): the dim factors
/// replace the stock halving, EMP first, then the operator test.
#[test]
fn ares_deactivate_dims_replace_the_stock_unit_halving() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=TANK\n1=ROBO\n[ROBO]\nOperator=_ANY_\n\
         [AudioVisual]\nDeactivateDimPowered=.25\n",
    ))
    .unwrap();
    let mut sim = Simulation::new();
    let owner = sim.intern("OWNER");
    for (id, name) in [(1, "TANK"), (2, "ROBO")] {
        let kind = sim.intern(name);
        sim.entities_mut_for_test()
            .insert(GameEntity::new_at_frame_zero_for_test(
                id,
                40,
                50,
                0,
                0,
                owner,
                Health::new(100),
                kind,
                EntityCategory::Unit,
                0,
                5,
                true,
            ));
    }
    let light = crate::render::palette_light::PaletteLight::color_scheme([1000; 3], 1000);
    let level = |sim: &Simulation, id: u64| {
        let unit = crate::app::presentation::frame::ObjectRecord::of_test_sim(sim, &rules, id);
        unit_voxel_effect_light(&unit, [1.; 3], light, Some(&rules), sim, 0)
            .1
            .brightness()
    };
    assert_eq!(level(&sim, 1), 1000);
    for id in [1, 2] {
        sim.entity_mut_for_test(id)
            .unwrap()
            .deactivated
            .set_for_test(true);
    }
    assert_eq!(level(&sim, 1), 250, "DeactivateDimPowered, not 500");
    assert_eq!(level(&sim, 2), 650, "an empty Operator hull uses 0.65");
    sim.entity_mut_for_test(1)
        .unwrap()
        .set_emp_remaining_for_test(3);
    assert_eq!(level(&sim, 1), 800, "EMP's 0.8 takes precedence");
}
