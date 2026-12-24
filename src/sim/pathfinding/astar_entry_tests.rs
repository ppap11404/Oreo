//! Native AStar height and cost fragments. These compare original
//! instruction results, not a second Rust model; they do not establish
//! full-route equivalence.

use super::*;
use std::cell::RefCell;

struct SuppliedEntry {
    answer: Result<u8, String>,
    queries: RefCell<Vec<SearchEntryQuery>>,
}

impl SearchFootEntry for SuppliedEntry {
    fn classify(&self, query: SearchEntryQuery) -> Result<u8, String> {
        self.queries.borrow_mut().push(query);
        self.answer.clone()
    }
}

#[test]
fn unavailable_live_entry_is_not_an_ordinary_blocked_route() {
    let entry = SuppliedEntry {
        answer: Err("unavailable canonical Cell input".into()),
        queries: RefCell::new(Vec::new()),
    };
    assert!(matches!(
        astar_search(
            &PathGrid::new(2, 1),
            (0, 0),
            MovementLayer::Ground,
            (1, 0),
            &AStarOptions::new(&entry),
        ),
        Err(PathSearchFailure::CellEntryUnavailable(cause))
            if cause == "unavailable canonical Cell input"
    ));
    assert_eq!(entry.queries.borrow().len(), 1);
}

/// The live Foot `+0x1AC` class decides how A* crosses a wall line. Classes 4
/// and 5 still expand (`AStar_main_loop @ 0x00429A90` refuses only 7), at 60x
/// and 20x the step (`AStar_compute_edge_cost @ 0x00429830`, table
/// `0x0081870C`): crossing one 20x cell beats a 32-step detour, 60x does not.
/// An `IsTrain=` mover prices every admitted class as class 0
/// (`0x00429F5C..0x00429F69`).
#[test]
fn a_wall_class_from_the_live_entry_prices_the_crossing() {
    // Column x=3 is a wall line on a 7x17 board, open only at its foot.
    struct WallLine(u8, bool);
    impl SearchFootEntry for WallLine {
        fn train_pose(&self) -> Option<TrainSearchPose> {
            self.1.then_some(TrainSearchPose {
                facing_octant: 2,
                level: 0,
            })
        }

        fn classify(&self, query: SearchEntryQuery) -> Result<u8, String> {
            Ok(match query.candidate {
                SearchEntryCandidate::CopiedCoord((3, y)) if y < 16 => self.0,
                _ => 0,
            })
        }
    }
    let grid = PathGrid::new(7, 17);
    let crosses = |class: u8, mover_is_train: bool| {
        let entry = WallLine(class, mover_is_train);
        let route = astar_search(
            &grid,
            (0, 0),
            MovementLayer::Ground,
            (6, 0),
            &AStarOptions::new(&entry),
        )
        .unwrap();
        assert_eq!(route.last().map(|step| (step.rx, step.ry)), Some((6, 0)));
        route.iter().any(|step| step.rx == 3 && step.ry < 16)
    };
    assert!(crosses(5, false), "an enemy wall costs 20x: cross it");
    assert!(!crosses(4, false), "an allied wall costs 60x: take the gap");
    assert!(!crosses(7, false), "a refused wall never expands");
    assert!(crosses(4, true), "a train prices an allied wall as clear");
    assert!(!crosses(7, true), "a train never expands a refused wall");
}
