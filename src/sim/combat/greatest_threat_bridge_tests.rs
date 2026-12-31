//! Native G27 comparisons plus retained-list integration regressions.
//! Full retail passive-caller comparisons live with techno_ai::target_scan.

use super::*;
use crate::map::resolved_terrain::test_flat_cell;
use crate::rules::ini_parser::IniFile;
use crate::sim::intern::test_interner;
use crate::sim::occupancy::CellListInsertion;
fn list_fixture() -> (RuleSet, EntityStore, OccupancyGrid, ResolvedTerrainGrid) {
    list_fixture_options("")
}

fn list_fixture_options(
    options: &str,
) -> (RuleSet, EntityStore, OccupancyGrid, ResolvedTerrainGrid) {
    // Synthetic traversal fixture, not a retail type or native AI admission
    // claim. The native G27 values are compared independently above.
    let rules = RuleSet::from_ini(&IniFile::from_str(&format!(
        "[VehicleTypes]\n0=SCANNER\n1=TARGET\n\
         [SCANNER]\nStrength=200\nPrimary=GUN\nGuardRange=8\n{options}\n\
         [TARGET]\nStrength=200\n\
         [WeaponTypes]\n0=GUN\n\
         [GUN]\nDamage=20\nRange=8\nProjectile=SHOT\nWarhead=WH\n\
         [SHOT]\nAG=yes\nAA=no\n\
         [WH]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
    )))
    .unwrap();
    let mut entities = EntityStore::new();
    let mut occupancy = OccupancyGrid::new();
    for (id, kind, owner, x, on_bridge) in [
        (1, "SCANNER", "Americans", 5, false),
        (2, "TARGET", "Russians", 6, true),
        (3, "TARGET", "Russians", 6, false),
    ] {
        let mut entity = GameEntity::test_default(id, kind, owner, x, 5);
        entity.lifecycle.set_in_limbo_for_test(false);
        entity.lifecycle.set_cell_marked_for_test(true);
        entity.set_on_bridge(on_bridge);
        occupancy.add(
            x,
            5,
            id,
            if on_bridge {
                MovementLayer::Bridge
            } else {
                MovementLayer::Ground
            },
            None,
            CellListInsertion::PrependNonBuilding,
        );
        entities.insert(entity);
    }
    let cells = (0..20)
        .flat_map(|y| {
            (0..20).map(move |x| {
                let mut cell = test_flat_cell(x, y);
                if y == 5 && (x == 5 || x == 6) {
                    cell.bridge_facts.raw_flags = 0x100;
                }
                cell
            })
        })
        .collect();
    (
        rules,
        entities,
        occupancy,
        ResolvedTerrainGrid::from_cells(20, 20, cells),
    )
}

fn pick(
    rules: &RuleSet,
    entities: &EntityStore,
    occupancy: &OccupancyGrid,
    terrain: &ResolvedTerrainGrid,
    mission: super::super::ScanMission,
) -> Option<u64> {
    super::super::combat_targeting::greatest_threat_for_entity(
        entities,
        occupancy,
        rules,
        &test_interner(),
        1,
        None,
        Some(terrain),
        false,
        mission,
        None,
        super::super::line_of_fire::LineOfFireInputs::default(),
        None,
        None,
    )
    .object()
}

#[test]
fn bridge_layer_rejection_does_not_retry_the_ground_list() {
    let (rules, entities, occupancy, terrain) = list_fixture();
    assert_eq!(
        pick(
            &rules,
            &entities,
            &occupancy,
            &terrain,
            super::super::ScanMission::Guard
        ),
        None,
        "the selected hostile deck head rejects; the ground list is not tried"
    );
    assert_eq!(
        pick(
            &rules,
            &entities,
            &occupancy,
            &terrain,
            super::super::ScanMission::Hunt
        ),
        Some(3),
        "the flat caller reaches each object and can choose the legal ground target"
    );
}

#[test]
fn bridge_layer_gate_reads_current_flags_in_each_scan() {
    let (rules, entities, occupancy, mut terrain) = list_fixture();
    let target_cell = NativeCellQuery::canonical(&terrain).lookup((6, 5));
    for (flags, expected) in [(0x100, None), (0x400, Some(2)), (0x100, None)] {
        // Isolate publication visibility; full destruction/repair callbacks
        // and their object consequences are covered by world integration.
        terrain.write_native_cell_flags(target_cell, flags);
        assert_eq!(
            pick(
                &rules,
                &entities,
                &occupancy,
                &terrain,
                super::super::ScanMission::Guard
            ),
            expected,
            "raw target flags {flags:x}"
        );
    }
}

#[test]
fn frozen_owner_masks_preserve_real_scan_scores_bridge_priority_and_distributed_fire_order() {
    let (rules, mut entities, mut grid, _) = list_fixture_options("DistributedFire=yes");
    let mut terrain = crate::map::resolved_terrain::test_flat_ground_grid(64);
    let scanner_cell = NativeCellQuery::canonical(&terrain).lookup((5, 5));
    terrain.write_native_cell_flags(scanner_cell, 0x100);
    let target_cell = NativeCellQuery::canonical(&terrain).lookup((6, 5));
    for i in 0..512u16 {
        let id = 4 + u64::from(i);
        let (x, y) = (i % 64, 20 + i / 64);
        let mut actor = GameEntity::test_default(id, "TARGET", "Americans", x, y);
        actor.lifecycle.set_in_limbo_for_test(false);
        actor.lifecycle.set_cell_marked_for_test(true);
        entities.insert(actor);
        grid.add(
            x,
            y,
            id,
            MovementLayer::Ground,
            None,
            CellListInsertion::PrependNonBuilding,
        );
    }
    let scan = |grid: &OccupancyGrid, entities: &EntityStore, terrain: &ResolvedTerrainGrid| {
        super::super::combat_targeting::greatest_threat_for_entity(
            entities,
            grid,
            &rules,
            &test_interner(),
            1,
            None,
            Some(terrain),
            false,
            super::super::ScanMission::Guard,
            None,
            super::super::line_of_fire::LineOfFireInputs::default(),
            None,
            None,
        )
    };
    for (flags, expected) in [(0x100, None), (0x400, Some(2)), (0x100, None)] {
        terrain.write_native_cell_flags(target_cell, flags);
        let baseline = scan(&grid, &entities, &terrain);
        assert_eq!(baseline.object(), expected);
        grid.prepare_threat_scans(&entities, Some(&terrain), 512);
        assert!(grid.threat_filter(&entities, |_| true).is_some());
        let masked = scan(&grid, &entities, &terrain);
        assert_eq!(masked.target(), baseline.target());
        assert_eq!(masked.collected, baseline.collected);
        assert!(masked.collected.is_some());
        assert_eq!(masked.met_idle_disguise(), baseline.met_idle_disguise());
        assert!(!masked.drew_scenario_rng() && !baseline.drew_scenario_rng());
        grid.finish_threat_scans();
    }
    // Exercise both axes and several equal-score candidates at the same
    // radius, then transfer the bridge occupant without touching membership.
    for (id, x, y) in [
        (516, 4, 4),
        (517, 4, 6),
        (518, 5, 4),
        (519, 5, 6),
        (520, 4, 5),
    ] {
        let mut actor = GameEntity::test_default(id, "TARGET", "Russians", x, y);
        actor.lifecycle.set_in_limbo_for_test(false);
        actor.lifecycle.set_cell_marked_for_test(true);
        entities.insert(actor);
        grid.add(
            x,
            y,
            id,
            MovementLayer::Ground,
            None,
            CellListInsertion::PrependNonBuilding,
        );
    }
    terrain.write_native_cell_flags(target_cell, 0x400);
    let own = entities.get(1).unwrap().owner();
    let enemy = entities.get(3).unwrap().owner();
    for owner in [own, enemy] {
        entities.change_owner(2, owner);
        let baseline = scan(&grid, &entities, &terrain);
        grid.prepare_threat_scans(&entities, Some(&terrain), 512);
        let masked = scan(&grid, &entities, &terrain);
        assert_eq!(masked.target(), baseline.target());
        assert_eq!(masked.collected, baseline.collected);
        assert!(masked.collected.as_ref().unwrap().len() > 1);
        grid.finish_threat_scans();
    }
}
