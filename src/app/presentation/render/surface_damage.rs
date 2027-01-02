//! Resolve committed impacts with the installed weapon and the viewer's
//! present sight. Never derive a kill from a missing sprite or a camera pan.
use super::surface_contacts::{deck, touches_ground};
use crate::app::match_runtime::sim_host::SimHost;
use crate::app::presentation::instances;
use crate::render::landscape::{Brush, ImpactStyle, Landscape, VegetationWave};
use crate::rules::terrain_impact::ImpactKind;
use crate::rules::terrain_rules::LandType;
use crate::sim::world::SurfaceImpact;

fn category(
    wh: &crate::rules::warhead_type::WarheadType,
    weapon: Option<&crate::rules::weapon_type::WeaponType>,
    damage: i32,
) -> ImpactKind {
    use ImpactKind::*;
    if wh.nuke_maker
        || wh.id.eq_ignore_ascii_case("Nuke")
        || wh.id.eq_ignore_ascii_case("NukePayload")
        || (wh.cell_spread_f64 >= 6.0 && damage >= 450)
    {
        return Nuclear;
    }
    if weapon.is_some_and(|w| w.is_laser || w.disk_laser || w.is_big_laser || w.is_electric_bolt) {
        return Laser;
    }
    if wh.fire || weapon.is_some_and(|w| w.use_fire_particles) {
        return Fire;
    }
    if wh.cell_spread_f64 >= 2.5 || damage >= 280 {
        return Bomb;
    }
    if wh.cell_spread_f64 >= 1.15 || damage >= 145 {
        return Artillery;
    }
    if damage <= 28 && wh.cell_spread_f64 <= 0.35 {
        return Bullet;
    }
    Explosive
}

// Resolve each occupied square independently. The origin can be in fog,
// on a bridge or water, or even be a hole in a custom foundation.
fn wreck_cells(
    [x, y]: [u16; 2],
    offsets: impl Iterator<Item = (i16, i16)>,
    dry: impl Fn(u16, u16) -> bool,
) -> impl Iterator<Item = (u16, u16)> {
    offsets.filter_map(move |(dx, dy)| {
        let a = x.checked_add_signed(dx)?;
        let b = y.checked_add_signed(dy)?;
        dry(a, b).then_some((a, b))
    })
}

pub(crate) fn observe_impacts(
    land: &mut Landscape,
    host: &SimHost,
    local: Option<&str>,
    unrestricted: bool,
    records: &[SurfaceImpact],
) {
    if records.is_empty() || !land.accepts_damage() {
        return;
    }
    let Some(rt) = host.presentation() else {
        return;
    };
    let sim = &rt.simulation;
    let Some(terrain) = sim.resolved_terrain() else {
        return;
    };
    let viewer = local.and_then(|v| sim.interner().get(v));
    let current_sight = sim.effective_fog_of_war(viewer);
    let surface = |x: u16, y: u16| {
        if !unrestricted
            && (viewer.is_none()
                || instances::fog_conceals_cell(
                    viewer,
                    Some(sim.fog()),
                    x,
                    y,
                    current_sight,
                    Some(terrain),
                ))
        {
            return None;
        }
        if deck(sim.overlay_grid().and_then(|g| g.cell(x, y).overlay_id)) {
            return None;
        }
        terrain.cell(x, y)
    };
    let dry = |x, y| surface(x, y).is_some_and(|c| c.land_type != LandType::Water.as_index());
    let frame = sim.session().binary_frame();
    let rules = &rt.resources.rules;
    let names = sim.interner();
    let mut left = 8192usize;
    for &event in records {
        if left == 0 {
            break;
        }
        let (id, [x, y, z]) = match event {
            SurfaceImpact::Detonation { id, at, .. } | SurfaceImpact::Wreck { id, at, .. } => {
                (id, at)
            }
        };
        let (Ok(rx), Ok(ry)) = (
            u16::try_from(x.div_euclid(256)),
            u16::try_from(y.div_euclid(256)),
        ) else {
            continue;
        };
        if let SurfaceImpact::Wreck {
            kind,
            foundation: Some([bx, by]),
            ..
        } = event
        {
            // Holes in the foundation and the apron are not occupied cells.
            let Some(t) = names.object_type(kind, rules) else {
                continue;
            };
            for (a, b) in wreck_cells([bx, by], t.foundation.cell_offsets().take(left), dry) {
                land.blast(
                    Brush {
                        id,
                        xy: [i32::from(a) * 256 + 128, i32::from(b) * 256 + 128],
                        style: ImpactStyle::wreck(true),
                    },
                    frame,
                    VegetationWave::default(),
                    terrain,
                    dry,
                );
                left -= 1;
            }
            continue;
        }
        let Some(c) = surface(rx, ry) else {
            continue;
        };
        let Ok(floor) = crate::util::lepton::ground_height_leptons(c.level, c.slope_type, x, y)
        else {
            continue;
        };
        if c.land_type == LandType::Water.as_index() {
            if matches!(event,SurfaceImpact::Detonation{damage,..} if damage>0)
                && (touches_ground(z, floor) || (z < floor && z.abs_diff(floor) <= 512))
            {
                land.impact_water(id, [x, y, i32::from(c.level as i8)], frame);
                left -= 1;
            }
            continue;
        }
        if !touches_ground(z, floor) {
            continue;
        }
        let (style, wave) = match event {
            SurfaceImpact::Detonation {
                weapon,
                warhead,
                damage,
                ..
            } => {
                let Some(wh) = names.warhead_type(warhead, rules) else {
                    continue;
                };
                land.note_shot([x, y], frame);
                let weapon = weapon.and_then(|e| names.weapon_type(e, rules));
                let kind = category(wh, weapon, damage);
                let Some(style) = ImpactStyle::for_weapon(
                    kind,
                    damage,
                    wh.cell_spread_f64 as f32,
                    wh.terrain_impact,
                ) else {
                    continue;
                };
                (
                    style,
                    VegetationWave {
                        frames: wh.terrain_impact.wave_frames,
                        radius: wh.terrain_impact.vegetation_radius,
                        charred_timber: wh.terrain_impact.charred_timber,
                    },
                )
            }
            SurfaceImpact::Wreck { .. } => (ImpactStyle::wreck(false), VegetationWave::default()),
        };
        land.blast(
            Brush {
                id,
                xy: [x, y],
                style,
            },
            frame,
            wave,
            terrain,
            dry,
        );
        left -= 1;
    }
}

#[cfg(all(test, tests_app_presentation_render))]
mod tests {
    use super::*;

    #[test]
    fn only_visible_dry_wreck_cells_receive_scars_even_with_an_unseen_anchor() {
        let occupied = [(0, 0), (0, 1), (1, 0), (1, 1)];
        let visible = wreck_cells([8, 11], occupied.into_iter(), |x, y| x == 9 && y == 12);
        assert_eq!(visible.collect::<Vec<_>>(), [(9, 12)]);
        assert_eq!(
            wreck_cells([8, 11], occupied.into_iter(), |_, _| false).count(),
            0
        );
        let edge = [(-1, 0), (0, 1), (1, 0)];
        let dry = wreck_cells([0, u16::MAX], edge.into_iter(), |_, _| true);
        assert_eq!(dry.collect::<Vec<_>>(), [(1, u16::MAX)]);
    }
}
