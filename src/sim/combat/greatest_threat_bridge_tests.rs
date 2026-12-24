//! Native G27 comparisons plus retained-list integration regressions.
//! Full retail passive-caller comparisons live with techno_ai::target_scan.

use super::*;
use crate::map::resolved_terrain::test_flat_cell;
use crate::rules::ini_parser::IniFile;
use crate::sim::intern::test_interner;
use crate::sim::occupancy::CellListInsertion;
fn list_fixture() -> (RuleSet, EntityStore, OccupancyGrid, ResolvedTerrainGrid) {
    // Synthetic traversal fixture, not a retail type or native AI admission
    // claim. The native G27 values are compared independently above.
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=SCANNER\n1=TARGET\n\
         [SCANNER]\nStrength=200\nPrimary=GUN\nGuardRange=8\n\
         [TARGET]\nStrength=200\n\
         [WeaponTypes]\n0=GUN\n\
         [GUN]\nDamage=20\nRange=8\nProjectile=SHOT\nWarhead=WH\n\
         [SHOT]\nAG=yes\nAA=no\n\
         [WH]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
    ))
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
