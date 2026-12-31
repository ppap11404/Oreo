//! BulletClass AI pre-commit ordinary admission and post-commit shared probe.
//! Native owners: 4666E0 (467494..467B7A), 468BB0, 4CC360. World state is
//! read at each native receiver boundary; collision does not own a second map.

use crate::rules::capability::Capability as Policy;
use super::*;
use crate::sim::cell_rect::PlayfieldBounds;
use crate::sim::cell_rect::{CellRef, get_cellclass_fallback};
use crate::sim::projectile::{
    ImpactLadderTarget, ImpactLadderWorld, ProjectileCollisionMotion, ProjectileCollisionPhase,
    ProjectileTarget, ProjectileTargetQuery, ProjectileTrajectory, ProjectileVelocity,
    coord_distance, fixed_deck_z_for_cell_ref, is_structural_bridge_cell, projectile_cell_at,
    projectile_ground_z, projectile_surface_z,
};
#[cfg(all(test, tests_sim_world_p_s))]
use crate::sim::terrain_object::TerrainObjectStore;

pub(crate) struct ProjectileCollisionWorld<'a> {
    pub terrain: Option<&'a ResolvedTerrainGrid>,
    pub dummy: &'a SharedCellDummy,
    pub occupancy: &'a OccupancyGrid,
    pub entities: &'a EntityStore,
    pub terrain_objects:
        &'a std::collections::BTreeMap<u64, crate::sim::terrain_object::TerrainObjectState>,
    pub interner: &'a crate::sim::intern::StringInterner,
    pub alliances: &'a HouseAlliances,
    pub overlays: Option<&'a crate::sim::overlay_grid::OverlayGrid>,
    pub rules: &'a RuleSet,
    pub map_size: Option<(i32, i32)>,
    /// The Houses whose Ares firestorm is up (`sim::ares_firestorm`).
    pub ares_firestorm: &'a crate::sim::ares_firestorm::FirestormHouses,
}

impl ProjectileCollisionWorld<'_> {
    fn cell(&self, coord: ProjectileCoord) -> CellRef<'_> {
        projectile_cell_at(self.terrain, self.dummy, coord)
    }

    fn packed_cell(&self, coord: ProjectileCoord) -> CellRef<'_> {
        if self.terrain.is_some() {
            get_cellclass_fallback(self.terrain, coord.x / 256, coord.y / 256)
        } else {
            self.cell(coord)
        }
    }

    fn ground(&self, coord: ProjectileCoord) -> i32 {
        projectile_ground_z(self.terrain, self.dummy, coord)
    }

    fn building(&self, cell: &CellRef<'_>) -> Option<u64> {
        let CellRef::Real(cell) = cell else {
            return None;
        };
        self.occupancy
            .first_building_on_layer(cell.rx, cell.ry, MovementLayer::Ground)
    }

    /// The object's Location (+0x9C).
    fn raw_location(&self, object: &crate::sim::game_entity::GameEntity) -> ProjectileCoord {
        let coord = crate::sim::movement::ground_pose::object_location(object, self.terrain);
        ProjectileCoord::new(coord.x, coord.y, coord.z)
    }

    /// The object's GetCoords (vt+0x48).
    fn location(&self, object: &crate::sim::game_entity::GameEntity) -> ProjectileCoord {
        let coord = crate::sim::movement::ground_pose::object_get_coords(object, self.terrain);
        ProjectileCoord::new(coord.x, coord.y, coord.z)
    }

    fn allied(&self, source: Option<u64>, other: u64) -> bool {
        let Some(source) = source.and_then(|id| self.entities.get(id)) else {
            return false;
        };
        let Some(other) = self.entities.get(other) else {
            return false;
        };
        self.alliances
            .is_allied(self.interner, source.owner(), other.owner())
    }

    fn overlay(&self, cell: &CellRef<'_>) -> (Option<u8>, Option<crate::sim::intern::InternedId>) {
        match cell {
            CellRef::Real(cell) => self.overlays.map_or((None, None), |grid| {
                let overlay = grid.cell(cell.rx, cell.ry);
                (overlay.overlay_id, overlay.wall_owner)
            }),
            CellRef::Dummy { cell } => (cell.overlay_fields().0, None),
        }
    }

    /// 47C3D0(0,0,ground,null) chooses minimum truncated distance of low-byte
    /// XY, with strict ties retaining E4 list order. Nonbuilding Techno
    /// insertions prepend; Building insertions append (47E8A0).
    fn nearest(&self, cell: &CellRef<'_>) -> Option<(u64, ProjectileCoord)> {
        let CellRef::Real(cell) = cell else {
            return None;
        };
        // 47C427 tests Techno identity, set only by6F322F. Terrain's
        // Object base sets bit1 (5F3B37), so Terrain is not eligible.
        let objects = self
            .occupancy
            .get(cell.rx, cell.ry)
            .into_iter()
            .flat_map(|occupants| occupants.iter_layer(MovementLayer::Ground))
            .filter_map(|occupant| self.entities.get(occupant.entity_id))
            .map(|object| {
                let location = self.location(object);
                (
                    object.stable_id(),
                    true,
                    crate::sim::cell_kernel::CellQueryPoint {
                        x: location.x,
                        y: location.y,
                    },
                )
            });
        let id = crate::sim::cell_kernel::nearest_eligible_in_order(
            crate::sim::cell_kernel::CellQueryPoint { x: 0, y: 0 },
            objects,
        )?;
        Some((id, self.raw_location(self.entities.get(id)?)))
    }

    pub fn collide(
        &self,
        projectile: &Projectile,
        candidate: ProjectileCoord,
        phase: ProjectileCollisionPhase,
    ) -> Option<ProjectileCollisionResponse> {
        match phase {
            ProjectileCollisionPhase::Ordinary {
                persistent_velocity,
                motion,
            } => Some(self.ordinary(projectile, motion, persistent_velocity)),
            ProjectileCollisionPhase::Shared => self
                .shared(projectile, candidate)
                .then_some(ProjectileCollisionResponse::TargetZClamp(candidate)),
            ProjectileCollisionPhase::ImpactLadder => {
                Some(ProjectileCollisionResponse::ImpactLadder(
                    self.impact_ladder(projectile, candidate),
                ))
            }
            ProjectileCollisionPhase::AresFirestorm => self
                .ares_firestorm(projectile, candidate)
                .then_some(ProjectileCollisionResponse::AresFirestorm),
        }
    }

    /// Ares BulletClass_Update_Ranged (`1001AC90`, hook `0x467B94`): while
    /// any firestorm is up, a bullet whose type is not `IgnoresFirestorm=`
    /// burns at `candidate` when its cell's building (MapClass::GetCellAt,
    /// CellClass::GetBuilding) is an active firestorm wall not of its
    /// firer's House.
    fn ares_firestorm(&self, projectile: &Projectile, candidate: ProjectileCoord) -> bool {
        if !self.ares_firestorm.any_active()
            || projectile
                .payload()
                .projectile_type()
                .and_then(|id| self.interner.projectile_type(id, self.rules))
                .is_some_and(|kind| kind.bullet_type_ext.ignores_firestorm)
        {
            return false;
        }
        let Some(building) = self.building(&self.cell(candidate)) else {
            return false;
        };
        let firer_house = self
            .entities
            .get(projectile.source_id())
            .map(|firer| firer.owner());
        crate::sim::ares_firestorm::is_active_firestorm_wall(
            self.ares_firestorm,
            self.entities,
            self.interner,
            self.rules,
            building,
            firer_house,
        )
    }

    /// The Target and warhead facts `0x00468D80` reads, with the bullet at
    /// `location`.
    fn impact_ladder(
        &self,
        projectile: &Projectile,
        location: ProjectileCoord,
    ) -> ImpactLadderWorld {
        let em_effect = self
            .interner
            .warhead_type(projectile.payload().warhead, self.rules)
            .is_some_and(|warhead| warhead.em_effect);
        let target = match projectile.target() {
            ProjectileTarget::Entity(id) => self.entities.get(id).map(|target| {
                if let Some(point) = projectile.building_point() {
                    return ImpactLadderTarget {
                        coords: point, aim: point, offset_coords: point,
                        in_air: false, ground_layer: true, building_offset: false,
                        distance: crate::util::native_x87::object_distance(
                            [location.x, location.y, location.z], [point.x, point.y, point.z], None,
                        ),
                    };
                }
                let coords = self.location(target);
                let object_type = self.interner.object_type(target.type_ref(), self.rules);
                let offset_coords = crate::sim::movement::ground_pose::object_target_coords(
                    target,
                    self.terrain,
                    object_type,
                );
                ImpactLadderTarget {
                    coords,
                    aim: coords,
                    offset_coords: ProjectileCoord::new(
                        offset_coords.x,
                        offset_coords.y,
                        offset_coords.z,
                    ),
                    in_air: self.high_flying(projectile.target()),
                    ground_layer: super::display_registry::entity_layer(
                        target,
                        self.terrain,
                        Some((self.rules, self.interner)),
                    ) == super::display_layers::DisplayLayer::GROUND,
                    distance: self
                        .target_distance(location, projectile.target())
                        .expect("represented impact target"),
                    building_offset: target.category() == EntityCategory::Structure
                        && object_type.is_some_and(|kind| kind.target_coord_offset() != [0; 3]),
                }
            }),
            // Terrain is Object RTTI36, not a Techno or Building. Its +48,
            // +58 (410540) and +A4 (41BDD0) all use the retained Location.
            ProjectileTarget::Terrain(id) => self.terrain_objects.get(&id).map(|target| {
                let coords = target.world_coord();
                ImpactLadderTarget {
                    coords,
                    aim: coords,
                    offset_coords: coords,
                    in_air: self.high_flying(projectile.target()),
                    ground_layer: target.display_layer(self.terrain, self.rules)
                        == super::display_layers::DisplayLayer::GROUND,
                    distance: self
                        .target_distance(location, projectile.target())
                        .expect("represented impact target"),
                    building_offset: false,
                }
            }),
            cell @ (ProjectileTarget::Cell { .. } | ProjectileTarget::DummyCell) => {
                // 468DEA/468E88 and DistanceTo468F71 use Cell+48 ground.
                // Only the last replacement468F88 reads the +58 deck aim.
                // Conflating them moves the 32/42-lepton admission sphere
                // from the ground to the deck and changes the final impact.
                let coords = match cell {
                    ProjectileTarget::Cell { rx, ry } => {
                        crate::sim::projectile::cell_ground_coord(self.terrain, rx, ry)
                    }
                    ProjectileTarget::DummyCell => {
                        crate::sim::projectile::dummy_cell_ground_coord(self.dummy)
                    }
                    _ => unreachable!("Cell impact target"),
                };
                self.target_coordinate(cell, ProjectileTargetQuery::TargetAim)
                    .map(|aim| ImpactLadderTarget {
                        coords,
                        aim,
                        offset_coords: coords,
                        in_air: false,
                        ground_layer: true,
                        distance: crate::util::native_x87::object_distance(
                            [location.x, location.y, location.z],
                            [coords.x, coords.y, coords.z],
                            None,
                        ),
                        building_offset: false,
                    })
            }
            ProjectileTarget::None => None,
        };
        ImpactLadderWorld { target, em_effect }
    }

    fn ordinary(
        &self,
        projectile: &Projectile,
        motion: ProjectileCollisionMotion,
        persistent_velocity: ProjectileVelocity,
    ) -> ProjectileCollisionResponse {
        let (motion, impact) = self.ordinary_geometry(projectile, motion);
        self.ordinary_tail(
            projectile,
            motion.candidate_coord(),
            persistent_velocity,
            ProjectileVelocity::from_native(motion.velocity),
            motion.velocity,
            impact,
        )
    }

    fn ordinary_geometry(
        &self,
        projectile: &Projectile,
        mut motion: ProjectileCollisionMotion,
    ) -> (ProjectileCollisionMotion, bool) {
        use crate::util::native_x87::NativeF64Bits;
        let candidate = motion.candidate_coord();
        let mut candidate_z = f64::from_bits(motion.candidate[2].bits());
        let vertical = matches!(
            projectile.trajectory(),
            ProjectileTrajectory::Vertical { .. }
        );
        let source = self
            .entities
            .get(projectile.source_id())
            .map(|_| projectile.source_id());
        let mut impact = false;
        if !vertical {
            let floor = self.ground(candidate);
            // 0x00467494..0x00467778 tests the candidate Cell first. At the
            // bridge exit the old Cell can still supply the crossing plane.
            let cell = self.cell(candidate);
            let previous_cell =
                (!is_structural_bridge_cell(&cell)).then(|| self.cell(projectile.position()));
            let structural_cell = previous_cell.as_ref().unwrap_or(&cell);
            let structural = is_structural_bridge_cell(structural_cell);
            let fixed_deck =
                fixed_deck_z_for_cell_ref(self.terrain, structural_cell).filter(|&deck| {
                    // At a stock bridge exit the candidate floor owns the
                    // crossing threshold. Use the old cell only when its
                    // retained deck really replaces its local ground + 4.
                    previous_cell.is_none()
                        || deck
                            != crate::sim::movement::ground_pose::z_at_height(
                                self.ground(projectile.position()),
                                0,
                                true,
                            )
                });
            let deck = fixed_deck
                .unwrap_or_else(|| crate::sim::movement::ground_pose::z_at_height(floor, 0, true));
            let crossing = if structural {
                projectile_bridge_crossing(projectile.position().z, candidate.z, deck)
            } else {
                ProjectileBridgeCrossing::None
            };
            let mut obstacle = false;
            if crossing == ProjectileBridgeCrossing::None
                && candidate_z >= f64::from(floor)
                && candidate_z < f64::from(floor) + 150.0
            {
                let building = self.building(&cell);
                obstacle = building.is_some()
                    || matches!(
                        crate::sim::cell_kernel::wall_connection_step(
                            self.overlay(&cell).0.map_or(-1, i32::from),
                            -1,
                            Some(self.rules.overlay_registry()),
                            self.rules.allows(Policy::WorldSpatialWallOverlay),
                            self.rules
                                .allows(Policy::WorldSpatialWallList)
                                .then_some(&self.rules.general.building_types),
                        ),
                        crate::sim::cell_kernel::WallConnectionStep::Return(true)
                    );
                if let Some(id) = building {
                    let exempt = self
                        .entities
                        .get(id)
                        .and_then(|object| self.interner.object_type(object.type_ref(), self.rules))
                        .is_some_and(|kind| {
                            kind.is_1x1_with_undeploy()
                                && kind
                                    .undeploys_into
                                    .as_deref()
                                    .is_some_and(|name| self.rules.object(name).is_some())
                        });
                    // LaserFence+stage>=8 has no active retail type/data writer.
                    obstacle &= Some(id) != source && !exempt && !self.allied(source, id);
                }
            }
            if candidate_z < f64::from(floor)
                || crossing != ProjectileBridgeCrossing::None
                || obstacle
            {
                if source.is_none() {
                    match crossing {
                        ProjectileBridgeCrossing::Down => candidate_z = f64::from(deck),
                        ProjectileBridgeCrossing::Up => {
                            candidate_z = f64::from(deck.wrapping_sub(20))
                        }
                        ProjectileBridgeCrossing::None
                            if candidate_z > f64::from(floor.wrapping_sub(100)) =>
                        {
                            candidate_z = f64::from(floor)
                        }
                        ProjectileBridgeCrossing::None => {}
                    }
                    let ground_slope = match self.cell(candidate) {
                        CellRef::Real(c) => c.slope_type,
                        CellRef::Dummy { cell } => cell.snapshot().slope_type,
                    };
                    let slope =
                        if fixed_deck.is_some() && crossing != ProjectileBridgeCrossing::None {
                            0
                        } else {
                            ground_slope
                        };
                    // The reflection refuses a result its f32 store cannot
                    // hold (an `Elasticity=` near 1e36 or not finite, which
                    // only a mod sets; native `0x00467666..0x00467778` just
                    // stores it). The bullet then impacts with its velocity
                    // as it was.
                    if let Some(reflected) = crate::sim::projectile::projectile_slope_reflect_double(
                        motion.velocity,
                        slope,
                        projectile.collision().elasticity_bits,
                    ) {
                        motion.velocity = reflected;
                    }
                    impact = true;
                } else if crossing != ProjectileBridgeCrossing::None {
                    candidate_z = f64::from(if crossing == ProjectileBridgeCrossing::Down {
                        deck
                    } else {
                        deck.wrapping_sub(20)
                    });
                    impact = true;
                }
            }
        }
        motion.candidate[2] = NativeF64Bits::from_bits(candidate_z.to_bits());
        (motion, impact)
    }

    fn ordinary_tail(
        &self,
        projectile: &Projectile,
        mut candidate: ProjectileCoord,
        persistent_velocity: ProjectileVelocity,
        mut velocity: ProjectileVelocity,
        native_velocity: [crate::util::native_x87::NativeF64Bits; 3],
        mut impact: bool,
    ) -> ProjectileCollisionResponse {
        let vertical = matches!(
            projectile.trajectory(),
            ProjectileTrajectory::Vertical { .. }
        );
        let source = self
            .entities
            .get(projectile.source_id())
            .map(|_| projectile.source_id());
        let mut near_target = false;
        let mut left_map = false;
        let target_cell_coord = (
            (projectile.launch_target().x / 256) as i16,
            (projectile.launch_target().y / 256) as i16,
        );
        let same_cell =
            ((candidate.x / 256) as i16, (candidate.y / 256) as i16) == target_cell_coord;
        // `ObjectClass::GetHeight @ 0x005F5F40` on the pre-move coordinate,
        // from the bridge deck for an OnBridge bullet.
        let old_height = || {
            let position = projectile.position();
            position.z.wrapping_sub(projectile_surface_z(
                self.terrain,
                self.dummy,
                position,
                projectile.on_bridge(),
            ))
        };
        // A point-defence round may share its target's cell hundreds of
        // leptons below it. Timed rounds likewise own their arrival tick.
        let ground_target = !vertical
            && !matches!(
                projectile.trajectory(),
                ProjectileTrajectory::Interceptor { .. } | ProjectileTrajectory::Flight { .. }
            );
        if ground_target && same_cell && old_height() < 208 {
            impact = true;
            near_target = true;
            velocity = persistent_velocity;
        } else {
            let candidate_cell = self.packed_cell(candidate);
            let target_cell = self.packed_cell(projectile.launch_target());
            let candidate_building = self.building(&candidate_cell);
            let target_building = self.building(&target_cell);
            if ground_target
                && candidate_building.is_some()
                && candidate_building == target_building
                && old_height() < 208
            {
                impact = true;
                near_target = true;
                velocity = persistent_velocity;
            } else {
                let nearest = self.nearest(&self.cell(candidate));
                if let Some((id, position)) = nearest.filter(|(id, position)| {
                    Some(*id) != source
                        && !self.allied(source, *id)
                        && coord_distance(candidate, *position) < 128
                }) {
                    let _ = id;
                    impact = true;
                    if !projectile.collision().inaccurate {
                        candidate = position;
                    }
                    velocity = persistent_velocity;
                } else if !self.inside_map(candidate) {
                    impact = true;
                    left_map = true;
                    candidate = projectile.position();
                    velocity = persistent_velocity;
                } else {
                    if vertical {
                        velocity = persistent_velocity;
                    }
                    if crate::sim::projectile::projectile_velocity_magnitude_double(if vertical {
                        ProjectileCollisionMotion::from_coordinate(candidate, persistent_velocity)
                            .velocity
                    } else {
                        native_velocity
                    }) < 10.0
                        && old_height() < 10
                    {
                        impact = true;
                    }
                }
            }
        }
        ProjectileCollisionResponse::Ordinary {
            candidate,
            velocity,
            impact,
            near_target,
            left_map,
        }
    }

    fn inside_map(&self, candidate: ProjectileCoord) -> bool {
        if let Some(map_size) = self.map_size {
            map_size_contains(map_size, candidate.x, candidate.y)
        } else {
            self.terrain.is_none() || matches!(self.cell(candidate), CellRef::Real(_))
        }
    }

    fn shared(&self, projectile: &Projectile, candidate: ProjectileCoord) -> bool {
        let cell = self.cell(candidate);
        // Ares BulletClass_ShouldDetonate_Obstacle 1001AB10 (hook 0x468BE2)
        // adds SubjectToBuildings to the gate and passes the bullet's owner
        // and target to GetObstacle 1006E540.
        let solid = self.rules.allows(Policy::CombatProjectileSolid)
            && projectile.collision().subject_to_solid;
        if (projectile.collision().subject_to_cliffs
            || projectile.collision().subject_to_walls
            || solid)
            && self.cliff_wall(projectile, candidate)
        {
            return true;
        }
        // 468C8A/468CF2 dispatch Object.GetHeight5F5F40 with the Bullet's
        // retained OnBridge byte. Keep these ground queries at their original
        // boundaries, including Flak's target-height prerequisite below.
        let floor = self.ground(candidate);
        let fixed_deck =
            projectile.on_bridge() && fixed_deck_z_for_cell_ref(self.terrain, &cell).is_some();
        // Native's OnBridge height <= -416 is a ground penetration check.
        // With variable clearance, test the actual ground for that arm.
        if if fixed_deck {
            candidate.z.wrapping_sub(floor) <= 0
        } else {
            crate::sim::movement::ground_pose::height_at_z(
                candidate.z,
                floor,
                projectile.on_bridge(),
            ) <= -crate::util::lepton::BRIDGE_DECK_HEIGHT_LEPTONS
        } {
            return true;
        }
        if projectile.collision().flak_scatter
            && self
                .target_coordinate(projectile.target(), ProjectileTargetQuery::TargetAim)
                .is_some_and(|target| candidate.z < target.z)
            && candidate.z.wrapping_sub(projectile_surface_z(
                self.terrain,
                self.dummy,
                candidate,
                projectile.on_bridge(),
            )) < 0
        {
            return true;
        }
        if projectile.collision().level {
            // Cell ctor47BC11 stores DWORD 0xFFFF; ordinary IsoMap loading
            // rejects/reconstructs the dummy, and Recalc skips it entirely.
            let tile = match &cell {
                CellRef::Real(c) => c.final_tile_index,
                CellRef::Dummy { .. } => 0xFFFF,
            };
            // Cell vt+0x50 (`0x004867E0`): outside the WaterSet window. Without
            // a map the cell is the dummy, whose tile is outside every window.
            if !self
                .terrain
                .is_some_and(|terrain| terrain.tile_is_water_set(tile))
            {
                return true;
            }
        }
        if projectile.collision().anti_air
            && self.high_flying(projectile.target())
            && self
                .target_distance(candidate, projectile.target())
                .is_some_and(|distance| distance < 128)
        {
            return true;
        }
        false
    }

    fn target_distance(&self, candidate: ProjectileCoord, target: ProjectileTarget) -> Option<i32> {
        // ObjectClass::Distance 5F6360 between the virtual +48 positions,
        // with a building target's foundation term.
        let (location, building) = match target {
            ProjectileTarget::Entity(id) => {
                let target = self.entities.get(id)?;
                let building = (target.category() == EntityCategory::Structure)
                    .then(|| self.interner.object_type(target.type_ref(), self.rules))
                    .flatten()
                    .map(|kind| {
                        let (width, height) = kind.foundation.dimensions();
                        (i32::from(width), i32::from(height))
                    });
                (self.location(target), building)
            }
            ProjectileTarget::Terrain(id) => (self.terrain_objects.get(&id)?.world_coord(), None),
            _ => return None,
        };
        Some(crate::util::native_x87::object_distance(
            [candidate.x, candidate.y, candidate.z],
            [location.x, location.y, location.z],
            building,
        ))
    }

    fn cliff_wall(&self, projectile: &Projectile, candidate: ProjectileCoord) -> bool {
        use crate::sim::combat::line_of_fire::{
            CellObstructionProbe, LineOfFireInputs, LineOfFireParties, LineOfFireShot,
            cell_blocks_line_of_fire,
        };
        // Shared468BB0 resolves the three retained inputs before4CC360.
        // Source/target use565730; previous and sampled queries use5657A0.
        let source = self.cell(projectile.launch_origin());
        let target = self.cell(projectile.launch_target());
        let previous = if self.terrain.is_some() {
            get_cellclass_fallback(
                self.terrain,
                i32::from(projectile.previous_cell().0),
                i32::from(projectile.previous_cell().1),
            )
        } else {
            self.dummy.stamp_coord(
                i32::from(projectile.previous_cell().0),
                i32::from(projectile.previous_cell().1),
            );
            CellRef::Dummy {
                cell: self.dummy.clone(),
            }
        };
        let los = LineOfFireInputs {
            overlay_grid: self.overlays,
            overlay_registry: Some(self.rules.overlay_registry()),
            alliances: Some(self.alliances),
            // The walk itself answers on the switch; a game without Ares
            // never asks a cell for its buildings.
            buildings: Some(crate::sim::combat::line_of_fire::CellBuildings {
                occupancy: self.occupancy,
                entities: self.entities,
            }),
        };
        let owner = self.entities.get(projectile.source_id());
        cell_blocks_line_of_fire(
            CellObstructionProbe {
                source: &source,
                target: &target,
                previous: &previous,
                sample: crate::sim::components::DriveCoord {
                    x: candidate.x,
                    y: candidate.y,
                    z: candidate.z,
                },
                shot: LineOfFireShot {
                    subject_to_cliffs: projectile.collision().subject_to_cliffs,
                    subject_to_walls: projectile.collision().subject_to_walls,
                    subject_to_solid: projectile.collision().subject_to_solid,
                    parties: LineOfFireParties {
                        firing_house: owner.map(|source| source.owner()),
                        // The bullet's Owner (+0xB0) and Target (+0x10C).
                        source_object: owner.map(|source| source.stable_id()),
                        target_object: match projectile.target() {
                            ProjectileTarget::Entity(id) => Some(id),
                            _ => None,
                        },
                    },
                },
            },
            self.interner,
            self.rules,
            &los,
            self.terrain,
            |(x, y)| {
                self.packed_cell(ProjectileCoord::new(
                    i32::from(x) * 256,
                    i32::from(y) * 256,
                    0,
                ))
            },
        )
        .is_some()
    }

    /// Resolve each native virtual through its existing coordinate owner.
    /// Bullet AI466B95 uses Object+A4 for guidance (Building4500A0), while
    /// Fire468707, shared Flak and final snap467CA9..467E4D retain their own queries.
    /// Native building inputs/getter evidence: tools/projectile_oracle/shipyard_offsets.json.
    pub(crate) fn target_coordinate(
        &self,
        target: ProjectileTarget,
        query: ProjectileTargetQuery,
    ) -> Option<ProjectileCoord> {
        match target {
            ProjectileTarget::Entity(id) => {
                let target = self.entities.get(id)?;
                if query == ProjectileTargetQuery::GuidanceAim {
                    let kind = self.interner.object_type(target.type_ref(), self.rules);
                    let coord = crate::sim::movement::ground_pose::object_target_coords(
                        target,
                        self.terrain,
                        kind,
                    );
                    Some(ProjectileCoord::new(coord.x, coord.y, coord.z))
                } else {
                    Some(self.location(target))
                }
            }
            // All three Terrain virtuals preserve construction height.
            ProjectileTarget::Terrain(id) => self
                .terrain_objects
                .get(&id)
                .map(crate::sim::terrain_object::TerrainObjectState::world_coord),
            ProjectileTarget::Cell { rx, ry } => {
                Some(if query == ProjectileTargetQuery::GetCoords {
                    crate::sim::projectile::cell_ground_coord(self.terrain, rx, ry)
                } else {
                    crate::sim::projectile::cell_target_coord(self.terrain, rx, ry)
                })
            }
            ProjectileTarget::DummyCell => Some(if query == ProjectileTargetQuery::GetCoords {
                crate::sim::projectile::dummy_cell_ground_coord(self.dummy)
            } else {
                crate::sim::projectile::dummy_cell_target_coord(self.dummy)
            }),
            ProjectileTarget::None => None,
        }
    }

    /// The target's vt+0x54, IsInAir.
    fn high_flying(&self, target: ProjectileTarget) -> bool {
        match target {
            ProjectileTarget::Entity(id) => self.entities.get(id).is_some_and(|target| {
                crate::sim::movement::air_movement::is_high_flying(
                    target,
                    self.terrain,
                    Some((self.rules, self.interner)),
                )
            }),
            ProjectileTarget::Terrain(id) => self
                .terrain_objects
                .get(&id)
                .is_some_and(|target| target.is_in_air(self.terrain)),
            _ => false,
        }
    }
}

/// `MapClass::CoordinatesLegal @ 0x00568350`: the lepton coordinate's cell
/// (signed words) lies in the map's Size diamond.
fn map_size_contains((width, height): (i32, i32), x: i32, y: i32) -> bool {
    let cell = ((x / 256) as i16, (y / 256) as i16);
    crate::map::playfield::size_diamond_contains(width, height, cell)
}

/// `MapClass::CoordinatesLegal @ 0x00568350` for a lepton coordinate; a
/// world without a map Size admits every coordinate.
pub(crate) fn map_coordinates_legal(
    playfield_bounds: Option<PlayfieldBounds>,
    playfield_size_height: Option<i32>,
    x: i32,
    y: i32,
) -> bool {
    map_size_diamond(playfield_bounds, playfield_size_height)
        .is_none_or(|map_size| map_size_contains(map_size, x, y))
}

#[cfg(all(test, tests_sim_world_p_s))]
mod tests {
    use super::super::lifecycle_tests::{
        gsi_05_02_projectile, insert_entity, install_common_raw_terrain,
    };
    use super::*;
    use crate::sim::occupancy::CellListInsertion;
    use crate::util::fixed_math::SimFixed;

    fn world<'w>(
        occupancy: &'w crate::sim::occupancy::OccupancyGrid,
        entities: &'w crate::sim::entity_store::EntityStore,
        interner: &'w crate::sim::intern::StringInterner,
        terrain_objects: &'w TerrainObjectStore,
        alliances: &'w crate::sim::house_diplomacy::HouseAlliances,
        terrain: Option<&'w crate::map::resolved_terrain::ResolvedTerrainGrid>,
        shared_cell_dummy: &'w crate::map::resolved_terrain::SharedCellDummy,
        overlays: Option<&'w crate::sim::overlay_grid::OverlayGrid>,
        ares_firestorm: &'w crate::sim::ares_firestorm::FirestormHouses,
    ) -> ProjectileCollisionWorld<'w> {
        ProjectileCollisionWorld {
            terrain,
            dummy: shared_cell_dummy,
            occupancy,
            entities,
            terrain_objects: terrain_objects.objects(),
            interner,
            alliances,
            overlays,
            rules: crate::rules::ruleset::RuleSet::empty_for_test(),
            map_size: Some((2, 3)),
            ares_firestorm,
        }
    }

    fn place(sim: &mut Simulation, id: u64, position: ProjectileCoord, category: EntityCategory) {
        insert_entity(sim, id, category);
        let entity = sim.substrate.entities.get_mut(id).unwrap();
        entity.position.set_rx_for_test((position.x / 256) as u16);
        entity.position.set_ry_for_test((position.y / 256) as u16);
        entity
            .position
            .set_sub_x_for_test(SimFixed::from_num(position.x % 256));
        entity
            .position
            .set_sub_y_for_test(SimFixed::from_num(position.y % 256));
        entity
            .position
            .set_exact_z_leptons_for_test(Some(position.z));
    }

    /// A flat 8x8 map with building 2 (`SolidHeight=1`) on cell (4, 2), and
    /// the `SubjectToBuildings=` projectile `PROBE`.
    fn solid_building_scene() -> (Simulation, RuleSet) {
        let _ares = crate::rules::ares_switch::read_ares_way(true);
        use crate::rules::ini_parser::IniFile;
        let rules = RuleSet::from_ini_with_fixed_art_for_test(
            &IniFile::from_str(
                "[BuildingTypes]\n0=BLDG\n[BLDG]\nName=Bldg\n\
                 [VehicleTypes]\n0=TANK\n[TANK]\nPrimary=GUN\n\
                 [GUN]\nDamage=1\nRange=8\nProjectile=PROBE\nWarhead=WH\n\
                 [PROBE]\nInviso=yes\nSubjectToBuildings=yes\n[WH]\nVerses=100%\n",
            ),
            &IniFile::from_str("[BLDG]\nSolidHeight=1\n"),
        )
        .unwrap();
        let mut sim = Simulation::new();
        install_common_raw_terrain(&mut sim, 8, 8, 0, None);
        place(
            &mut sim,
            2,
            ProjectileCoord::new(4 * 256 + 128, 2 * 256 + 128, 0),
            EntityCategory::Structure,
        );
        let type_ref = sim.interner.intern("BLDG");
        sim.substrate
            .entities
            .get_mut(2)
            .unwrap()
            .set_type_ref_for_test(type_ref);
        sim.substrate.occupancy.add(
            4,
            2,
            2,
            MovementLayer::Ground,
            None,
            CellListInsertion::AppendBuilding,
        );
        (sim, rules)
    }

    /// Ares `BulletClass_ShouldDetonate_Obstacle 1001AB10` (hook 0x468BE2):
    /// a `SubjectToBuildings=` bullet detonates in a cell whose building's
    /// `SolidHeight=` reaches it (`GetObstacle 1006E540`), but not over its
    /// own target building, nor above that height.
    #[test]
    fn ares_shared_probe_stops_at_a_solid_building_except_its_target() {
        let _ares = crate::rules::ares_switch::read_ares_way(true);
        let (sim, rules) = solid_building_scene();
        let detonates = |target, z| {
            let mut spawn = gsi_05_02_projectile(1, None);
            spawn.origin = ProjectileCoord::new(128, 2 * 256 + 128, 0);
            spawn.initial_target_position = ProjectileCoord::new(7 * 256 + 128, 2 * 256 + 128, 0);
            spawn.target = target;
            spawn.collision.subject_to_solid = true;
            let mut projectiles = crate::sim::projectile::ProjectileStore::default();
            projectiles.spawn(100, spawn);
            let mut projectile = projectiles.get(100).unwrap().clone();
            let candidate = ProjectileCoord::new(4 * 256 + 128, 2 * 256 + 128, z);
            projectile.set_position_for_test(candidate);
            projectile.set_previous_cell_for_test((3, 2));
            let mut world = world(
                &sim.substrate.occupancy,
                &sim.substrate.entities,
                &sim.interner,
                &sim.terrain_objects,
                &sim.house_alliances,
                sim.map.resolved_terrain.as_ref(),
                &sim.map.shared_cell_dummy,
                sim.map.overlay_grid.as_ref(),
                &sim.ares_firestorm,
            );
            world.rules = &rules;
            world.shared(&projectile, candidate)
        };
        let cell = ProjectileTarget::Cell { rx: 7, ry: 2 };
        assert!(detonates(cell, 256), "SolidHeight=1 reaches 256 leptons");
        assert!(!detonates(cell, 257), "the bullet passes over it");
        assert!(!detonates(ProjectileTarget::Entity(2), 0), "its own target");
    }

}
