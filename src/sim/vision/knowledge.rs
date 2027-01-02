//! Read-only simulation knowledge. The presentation's tint, radar estimates,
//! and last known silhouettes cannot grant access to a live object.
use super::{FLAG_GAP_COVERED, FLAG_REVEALED, FLAG_VISIBLE, FogState, InternedId, cell_shroud_lattice};
use crate::map::cell_index::NativeCellIdentity;
use crate::map::entities::EntityCategory;
use crate::map::resolved_terrain::ResolvedTerrainGrid;
use crate::sim::game_entity::GameEntity;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CellKnowledge {
    explored: bool,
    open: bool,
    current: bool,
}

impl CellKnowledge {
    fn from_plane(flags: u8) -> Self {
        let clear = flags & FLAG_GAP_COVERED == 0;
        let explored = flags & FLAG_REVEALED != 0;
        Self {
            explored,
            open: clear && explored,
            current: clear && flags & FLAG_VISIBLE != 0,
        }
    }

    /// Join after evaluating each side's hostile gap independently. A clear
    /// unknown neighbour cannot cancel the gap on an otherwise visible half.
    fn either(self, other: Self) -> Self {
        Self {
            explored: self.explored || other.explored,
            open: self.open || other.open,
            current: self.current || other.current,
        }
    }

    /// Ground history, including previously explored terrain covered by a gap.
    pub fn explored(self) -> bool {
        self.explored
    }

    pub fn visible_now(self) -> bool {
        self.current
    }

    /// A location gate only. The caller still owns cloak, lifecycle,
    /// ownership and the live object's individual freeze flag.
    pub fn shows_live_objects(self, current_sight_only: bool) -> bool {
        if current_sight_only {
            self.visible_now()
        } else {
            self.open
        }
    }
}

impl FogState {
    pub fn cell_knowledge(
        &self,
        viewer: InternedId,
        rx: u16,
        ry: u16,
        terrain: Option<&ResolvedTerrainGrid>,
    ) -> CellKnowledge {
        let Some(view) = self.by_owner.get(&viewer) else {
            return CellKnowledge::default();
        };
        let sample = |x, y| {
            view.index(x, y)
                .map(|i| CellKnowledge::from_plane(view.cells[i]))
                .unwrap_or_default()
        };
        let Some(terrain) = terrain else {
            return sample(rx, ry);
        };
        let (first, next) = cell_shroud_lattice(terrain, (rx, ry));
        let at = |cell| match cell {
            NativeCellIdentity::Real(index) => {
                let cell = &terrain.cells()[index];
                sample(cell.rx, cell.ry)
            }
            NativeCellIdentity::Dummy => {
                let open = self.is_dummy_ground_unshrouded(viewer);
                CellKnowledge {
                    explored: open,
                    open,
                    current: false,
                }
            }
        };
        let base = at(first);
        next.map_or(base, |cell| base.either(at(cell)))
    }

    /// A structure is exposed at any occupied foundation cell. Holes in a
    /// custom foundation reveal nothing. An empty definition uses the anchor.
    pub fn shows_entity_site(
        &self,
        viewer: InternedId,
        entity: &GameEntity,
        current_sight_only: bool,
        terrain: Option<&ResolvedTerrainGrid>,
    ) -> bool {
        let (rx, ry) = (entity.position.rx(), entity.position.ry());
        let shows = |(x, y)| self.shows_objects_to(viewer, x, y, current_sight_only, terrain);
        if entity.category() == EntityCategory::Structure {
            let mut cells = entity
                .seldom
                .type_facts
                .foundation()
                .cell_offsets()
                .filter_map(|(dx, dy)| {
                    Some((rx.checked_add_signed(dx)?, ry.checked_add_signed(dy)?))
                })
                .peekable();
            if cells.peek().is_some() {
                return cells.any(shows);
            }
        }
        shows((rx, ry))
    }
}

/// Allied entities are shared. Hostile buildings additionally obey their freeze flag.
pub fn conceals_entity(
    sim: &crate::sim::world::Simulation,
    viewer: InternedId,
    entity: &crate::sim::game_entity::GameEntity,
) -> bool {
    let interner = sim.interner();
    let owner = entity.owner();
    if owner == viewer || sim.house_alliances().is_allied(interner, viewer, owner) {
        return false;
    }
    conceals_hostile_entity(sim, viewer, entity, sim.effective_fog_of_war(Some(viewer)))
}

/// [`conceals_entity`] when the caller already verified the
/// entity is neither owned by nor allied to `viewer` and computed
/// `sim.effective_fog_of_war(Some(viewer))` once for the frame.
pub fn conceals_hostile_entity(
    sim: &crate::sim::world::Simulation,
    viewer: InternedId,
    entity: &crate::sim::game_entity::GameEntity,
    fog_of_war: bool,
) -> bool {
    (fog_of_war
        && entity.category() == EntityCategory::Structure
        && sim.fog().is_object_fogged(viewer, entity.stable_id()))
        || !sim
            .fog()
            .shows_entity_site(viewer, entity, fog_of_war, sim.resolved_terrain())
}

#[cfg(all(test, tests_sim_t_z))]
mod tests {
    use super::*;
    use crate::sim::{intern::test_intern, vision::OwnerVisibility};
    use crate::map::resolved_terrain::test_flat_ground_grid;

    #[test]
    fn every_visibility_plane_state_preserves_its_own_authority() {
        let mut fog = FogState::new(8, 8);
        let owner = test_intern("Americans");
        let plane = OwnerVisibility::new(8, 8);
        let i = plane.index(4, 5).unwrap();
        assert_eq!(
            fog.cell_knowledge(owner, 4, 5, None),
            CellKnowledge::default()
        );
        fog.by_owner.insert(owner, plane);
        for bits in 0..=255u8 {
            fog.by_owner.get_mut(&owner).unwrap().cells[i] = bits;
            let knowledge = fog.cell_knowledge(owner, 4, 5, None);
            assert_eq!(knowledge.explored(), bits & FLAG_REVEALED != 0);
            for (current, flag) in [(true, FLAG_VISIBLE), (false, FLAG_REVEALED)] {
                let expected = bits & (flag | FLAG_GAP_COVERED) == flag;
                assert_eq!(knowledge.shows_live_objects(current), expected);
                assert_eq!(fog.shows_objects_to(owner, 4, 5, current, None), expected);
            }
        }
    }

    #[test]
    fn only_occupied_foundation_cells_can_expose_a_structure() {
        use crate::rules::{foundation::Foundation, ini_parser::IniFile};
        let art = IniFile::from_str(
            "[SITE]\nFoundation=Custom\nFoundation.X=3\nFoundation.Y=2\nFoundation.0=2,1\nFoundation.1=0,0\n",
        );
        let mut foundation = Foundation::default();
        foundation.read_custom_pass(art.section_or_empty("SITE"));
        let mut entity = GameEntity::test_default(1, "SITE", "Enemy", 2, 2);
        entity.set_category_for_test(EntityCategory::Structure);
        entity.seldom.type_facts.set_foundation_for_test(foundation);
        let viewer = test_intern("Americans");
        let mut fog = FogState::new(8, 8);
        let mut plane = OwnerVisibility::new(8, 8);
        let hole = plane.index(3, 3).unwrap();
        let edge = plane.index(4, 3).unwrap();
        plane.cells[hole] = FLAG_REVEALED | FLAG_VISIBLE;
        plane.cells[edge] = FLAG_REVEALED;
        fog.by_owner.insert(viewer, plane);
        assert!(fog.shows_entity_site(viewer, &entity, false, None));
        assert!(!fog.shows_entity_site(viewer, &entity, true, None));
        fog.by_owner.get_mut(&viewer).unwrap().cells[edge] |= FLAG_VISIBLE;
        assert!(fog.shows_entity_site(viewer, &entity, true, None));
        fog.by_owner.get_mut(&viewer).unwrap().cells[edge] |= FLAG_GAP_COVERED;
        assert!(!fog.shows_entity_site(viewer, &entity, true, None));
        assert!(!fog.shows_entity_site(viewer, &entity, false, None));
    }

    #[test]
    fn odd_floor_cannot_combine_a_gap_with_clear_empty_ground_to_see_a_target() {
        let mut terrain = test_flat_ground_grid(8);
        terrain.cell_mut_for_test(4, 4).unwrap().level = 1;
        let mut fog = FogState::new(8, 8);
        let owner = test_intern("Americans");
        let mut plane = OwnerVisibility::new(8, 8);
        let near = plane.index(3, 3).unwrap();
        let far = plane.index(4, 4).unwrap();
        plane.cells[near] = FLAG_VISIBLE | FLAG_REVEALED | FLAG_GAP_COVERED;
        plane.cells[far] = 0;
        fog.by_owner.insert(owner, plane);
        let knowledge = fog.cell_knowledge(owner, 4, 4, Some(&terrain));
        assert!(knowledge.explored());
        assert!(!knowledge.visible_now());
        assert!(!knowledge.shows_live_objects(false));
        fog.by_owner.get_mut(&owner).unwrap().cells[far] = FLAG_VISIBLE;
        assert!(fog.shows_objects_to(owner, 4, 4, true, Some(&terrain)));
        assert!(!fog.shows_objects_to(owner, 4, 4, false, Some(&terrain)));
        assert!(!fog.shows_objects_to(owner, 100, 100, true, Some(&terrain)));
        assert!(!fog.shows_objects_to(owner, 100, 100, false, None));
    }
}
