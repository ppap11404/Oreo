//! Phobos fast entry for mobile transports, after the passenger's movement.

use crate::map::entities::EntityCategory;
use crate::map::resolved_terrain::{NativeCellQuery, ResolvedTerrainGrid};
use crate::rules::overlay_types::OverlayTypeRegistry;
use crate::rules::ruleset::RuleSet;
use crate::rules::terrain_rules::LandType;
use crate::sim::components::NavTargetRef;
use crate::sim::game_entity::GameEntity;
use crate::sim::mission::MissionType;
use crate::sim::movement::ground_pose::object_location;
use crate::sim::world::{FrameEffects, Simulation};
use crate::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS;

use crate::sim::passenger::{BoardingArm, board_passenger};

fn within_boarding_range(
    a: &GameEntity,
    b: &GameEntity,
    terrain: Option<&ResolvedTerrainGrid>,
    distance: i32,
) -> bool {
    let Some(distance) = u32::try_from(distance).ok().filter(|d| *d > 0) else {
        return false;
    };
    let a = object_location(a, terrain);
    let b = object_location(b, terrain);
    a.x.abs_diff(b.x) < distance
        && a.y.abs_diff(b.y) < distance
        && a.z.abs_diff(b.z) < GROUND_LEVEL_HEIGHT_LEPTONS as u32
}

impl Simulation {
    /// The ordinary Enter order retains its radio slot for the first rider
    /// and its pending entry for waiters. A waiter can board by its actual
    /// position, or start approaching while the radio slot is occupied.
    pub(super) fn try_quick_boarding(
        &mut self,
        id: u64,
        rules: &RuleSet,
        registry: Option<&OverlayTypeRegistry>,
        effects: &mut FrameEffects<'_>,
    ) -> bool {
        let Some(passenger) = self.substrate.entities.get(id) else {
            return false;
        };
        let arm = match passenger.category() {
            EntityCategory::Infantry => BoardingArm::InfantryTransport,
            EntityCategory::Unit => BoardingArm::UnitTransport,
            _ => return false,
        };
        if passenger.deactivated.is_offline()
            || passenger.is_under_emp()
            || passenger.is_warping_in()
            || passenger.is_warped_out()
            || passenger.lifecycle.in_limbo()
        {
            return false;
        }
        let pending = passenger.pending_entry();
        let target = if passenger.mission.current().known() == Some(MissionType::Enter) {
            passenger.seldom.radio_contacts.slot(0).or(pending)
        } else {
            pending
        };
        let Some((carrier_id, carrier, transport_type)) = target.and_then(|carrier_id| {
            let carrier = self.substrate.entities.get(carrier_id)?;
            let object = self.object_type(carrier.type_ref(), rules)?;
            Some((carrier_id, carrier, object))
        }) else {
            return false;
        };
        if id == carrier_id
            || carrier.category() != EntityCategory::Unit
            || carrier.on_bridge()
            || carrier.lifecycle.in_limbo()
        {
            return false;
        }
        let Some(distance) = rules.quick_boarding_distance(transport_type) else {
            return false;
        };
        if !self.can_enter_transport(rules, id, carrier_id) {
            return false;
        }
        let terrain = self.map.resolved_terrain.as_ref();
        if within_boarding_range(passenger, carrier, terrain, distance) {
            if terrain.is_some_and(|terrain| {
                let cells = NativeCellQuery::canonical(terrain);
                let at = (carrier.position.rx() as i16, carrier.position.ry() as i16);
                cells.land_type(cells.lookup(at)) == i32::from(LandType::Water.as_index())
            }) {
                return false;
            }
            // A linked rider who is already in range keeps its reservation.
            // Approaching riders farther away cannot block a nearer waiter.
            let reserved = carrier
                .seldom
                .radio_contacts
                .slot(0)
                .filter(|&linked| linked != id)
                .and_then(|linked| self.substrate.entities.get(linked))
                .filter(|linked| {
                    linked.navigation.nav_com() == Some(NavTargetRef::object(carrier_id))
                })
                .filter(|linked| within_boarding_range(linked, carrier, terrain, distance))
                .and_then(|linked| self.object_type(linked.type_ref(), rules));
            if let Some(reserved) = reserved
                && let Some(passenger_type) = self.object_type(passenger.type_ref(), rules)
                && !crate::sim::radio::receive::transport_has_room(
                    carrier,
                    transport_type,
                    passenger_type,
                    rules,
                    Some(reserved),
                )
            {
                return false;
            }
            if !board_passenger(self, rules, id, carrier_id, arm, registry, effects) {
                return false;
            }
            let has_plan =
                crate::sim::world::planning::planning_has_remaining_nodes(&self.planning, id);
            if let Some(passenger) = self.substrate.entities.get_mut(id) {
                passenger.pending_entry.clear();
                if !has_plan {
                    passenger.navigation.stop_moving();
                }
            }
            return true;
        }

        if pending == Some(carrier_id)
            && passenger.navigation.nav_com().is_none()
            && carrier.navigation.nav_com().is_none()
            && crate::sim::docking::building_dock::park_pending_entry(
                self.playfield_bounds(),
                self.playfield_size_height(),
                &self.substrate.occupancy,
                &self.substrate.raw_cell_occupation,
                &mut self.substrate.entities,
                &mut self.substrate.call_follow_ups,
                &self.substrate.voxel_anims,
                &self.interner,
                &self.terrain_objects,
                &self.session,
                &self.house_alliances,
                &self.houses,
                self.map.zone_grid.as_ref(),
                self.map.path_grid.as_deref(),
                self.map.resolved_terrain.as_ref(),
                self.map.overlay_grid.as_ref(),
                rules,
                id,
            )
        {
            self.apply_call_follow_ups(rules, effects);
        }
        false
    }
}
