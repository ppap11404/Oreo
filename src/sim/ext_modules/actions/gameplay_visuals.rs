//! Gameplay timeline cues borrow the engine's existing 3D world coordinates.
//! Only emit presentation facts. There is no projectile, weapon firing, random
//! draw, spark system with simulation state, or implicit damage at the target.
use super::{Act, Run, Status, Target, decode, status};
use crate::sim::{
    combat::{CombatLightRequest, electric_bolt::ElectricBoltBirth},
    projectile::ProjectileCoord,
    world::LifecycleOutput,
};

impl Run<'_, '_, '_, '_> {
    fn visual_anchor(&self, reference: i64) -> Act<ProjectileCoord> {
        match decode(reference)? {
            Target::Object(id) => {
                let Some(unit) = self.sim.entities().get(id) else {
                    return status(Status::Gone);
                };
                let point = crate::sim::movement::ground_pose::object_target_coords(
                    unit,
                    self.sim.resolved_terrain(),
                    self.sim
                        .interner
                        .object_type(unit.type_ref(), self.ctx.rules),
                );
                // Lift the contact off the floor while keeping the unit's
                // true height (flight, bridge, slope or building offset).
                Ok(ProjectileCoord::new(
                    point.x,
                    point.y,
                    point.z.saturating_add(72),
                ))
            }
            Target::Cell(..) | Target::Waypoint(_) => {
                let (x, y) = self.map_cell(reference)?;
                let center = self.cell_center((x as u16, y as u16))?;
                Ok(ProjectileCoord::new(center.x, center.y, center.z))
            }
            _ => status(Status::Refused),
        }
    }

    pub(super) fn gameplay_light(&mut self, target: i64) -> Act<i64> {
        let coord = self.visual_anchor(target)?;
        let base_size = match self.params.value {
            1 => 21,
            2 => 42,
            3 => 63,
            _ => return status(Status::Refused),
        };
        self.sim
            .combat_light_requests
            .emit(CombatLightRequest::Spark { coord, base_size });
        Ok(0)
    }

    pub(super) fn gameplay_bolt(&mut self, target: i64) -> Act<i64> {
        let from = self.visual_anchor(self.params.other)?;
        let to = self.visual_anchor(target)?;
        if from == to {
            return status(Status::Refused);
        }
        let frame = self.sim.session.binary_frame() as i32;
        let phase = (frame
            ^ from.x.rotate_left(9)
            ^ from.y.rotate_right(8)
            ^ to.x.rotate_right(6)
            ^ to.y.rotate_right(7))
            & 255;
        let bolt = ElectricBoltBirth {
            beam_light: Default::default(),
            frame,
            from,
            to,
            z_adjust: 0,
            phase,
            alternate_color: false,
            draw_as_laser: true,
            random_range: 130,
            segment_length: 14,
            colors: [
                Some([58, 151, 255]),
                Some([86, 221, 255]),
                Some([244, 255, 255]),
            ],
            owner: None,
        };
        self.sim
            .lifecycle_outputs
            .emit(LifecycleOutput::ElectricBoltCreated(bolt));
        Ok(0)
    }
}
