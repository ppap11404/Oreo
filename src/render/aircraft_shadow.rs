//! Aircraft DrawIt414687..4148C4's shadow placement, without temporary writes
//! to simulation height/Foot+6B6. The atlas owns the stencil; this caller owns
//! its ground anchor and locomotor-specific inputs. Executable controls:
//! tools/voxel_oracle/aircraft_shadow.py (original Fly/Rocket dispatch).

use crate::render::foot_depth::DepthCell;
use crate::rules::locomotor_type::LocomotorKind;
use crate::util::lepton::absolute_leptons_to_screen;
use crate::util::native_x87::adjust_for_z_standard;

pub(crate) struct AircraftShadowContext {
    pub xyz: [i32; 3],
    pub on_bridge: bool,
    pub locomotor: LocomotorKind,
    pub is_dropship: bool,
    pub primary_facing: u16,
    pub secondary_facing: u16,
}

// Copy: a declared model's shadow (VERA-only, docs/en/picture-model-art.md)
// reads the pose after the voxel arm has passed on it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AircraftShadowPose {
    /// Absolute screen coordinates, including VERA's common +15 row bias.
    pub anchor: [f32; 2],
    /// Native temporary SetHeight's world Z, for the shared depth query.
    pub world_z: i32,
    pub facing: u8,
    pub slope: u8,
}

pub(crate) fn pose(
    context: AircraftShadowContext,
    mut lookup: impl FnMut([i16; 2]) -> DepthCell,
) -> Option<AircraftShadowPose> {
    let facing = match context.locomotor {
        LocomotorKind::Fly => context.secondary_facing,
        LocomotorKind::Rocket => context.primary_facing,
        _ => return None,
    };
    let [x, y, z] = context.xyz;
    let coord = [(x / 256) as i16, (y / 256) as i16];
    let cell = lookup(coord);
    let floor =
        crate::util::lepton::ground_height_leptons(cell.level as u8, cell.ramp, x, y).ok()?;
    let deck = cell.deck_z(floor);
    let deck_lift = deck.wrapping_sub(floor);
    let surface = if context.on_bridge { deck } else { floor };
    let height = z.wrapping_sub(surface);
    //414775..4147EC checks the neighboring bridge segment as well as the
    //current Cell's bridge flag. It uses the Cell's stored coordinate.
    let bridge_height =
        if height >= if context.on_bridge { 0 } else { deck_lift } && cell.flags & 0x100 != 0 {
            let delta = if cell.flags & 0x800 != 0 {
                [0, -1]
            } else {
                [-1, 0]
            };
            let neighbor = [
                cell.coord[0].wrapping_add(delta[0]),
                cell.coord[1].wrapping_add(delta[1]),
            ];
            if lookup(neighbor).flags & 0x100 != 0 {
                deck_lift
            } else {
                0
            }
        } else {
            0
        };
    let fixed_deck = cell
        .fixed_deck_z
        .filter(|_| context.on_bridge || bridge_height != 0);
    let (sx, mut sy) = absolute_leptons_to_screen(x, y, fixed_deck.unwrap_or(floor));
    if fixed_deck.is_none() {
        sy -= adjust_for_z_standard(bridge_height) as f32;
    }
    if context.locomotor == LocomotorKind::Rocket {
        //55A8C0 is called twice: before SetHeight by Aircraft, then after it
        //by Foot4DB0D0. Keep both integer conversions and their rounding.
        sy += adjust_for_z_standard(height) as f32;
        sy += adjust_for_z_standard(bridge_height) as f32;
    }
    Some(AircraftShadowPose {
        anchor: [sx, sy],
        world_z: fixed_deck.unwrap_or_else(|| surface.wrapping_add(bridge_height)),
        facing: crate::render::vxl_raster::voxel_facing_step_u16(facing) * 8,
        slope: if fixed_deck.is_some()
            || context.locomotor == LocomotorKind::Fly && context.is_dropship
        {
            0
        } else {
            cell.ramp
        },
    })
}
