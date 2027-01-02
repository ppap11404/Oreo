//! Collect marks after draw admission. Draw order alone is insufficient:
//! an enemy can be drawn behind opaque shroud, or an explosion above ground.
use crate::app::match_runtime::sim_host::SimHost;
use crate::app::presentation::instances;
use crate::map::entities::EntityCategory;
use crate::render::landscape::Contact;
use crate::rules::locomotor_type::LocomotorKind;
use crate::sim::movement::ground_pose::position_world_xy;

// Allow wheel/impact offsets on sloped ground. Compare to the actual
// local floor, so a high plateau still receives ground impacts.
pub(super) fn touches_ground(z: i32, floor: i32) -> bool {
    z.abs_diff(floor) <= 48
}

// Intact and damaged low spans and their ramps share ground height.
// Use the live overlay identity, so fallen spans no longer mask the shore.
pub(super) fn deck(overlay: Option<u8>) -> bool {
    matches!(overlay, Some(74..=99 | 205..=230 | 122..=125 | 233..=236))
}

fn rolls(kind: Option<LocomotorKind>) -> bool {
    matches!(kind, Some(LocomotorKind::Drive | LocomotorKind::Mech))
}

/// Visit the committed picture, including units outside the viewport and
/// ticks between two draws. A terrain without plants can still accumulate ruts.
pub(crate) fn observe_ground_cover(
    surface: &mut crate::render::landscape::Landscape,
    host: &SimHost,
    local: Option<&str>,
    unrestricted: bool,
    updates: &[crate::map::overlay::OverlayEntry],
) {
    let Some(rt) = host.presentation() else {
        return;
    };
    let sim = &rt.simulation;
    let Some(terrain) = sim.resolved_terrain() else {
        return;
    };
    let time = sim.session().binary_frame();
    let tracks = surface.begin_tracks(time);
    let first = surface.cover.as_ref().is_some_and(|c| c.fresh(time));
    let roots = surface.cover.as_mut().is_some_and(|c| c.begin(time));
    if !tracks && !roots {
        return;
    }
    let Some(frame) = host.frame() else {
        return;
    };
    let viewer = local.and_then(|v| sim.interner().get(v));
    let current_sight = sim.effective_fog_of_war(viewer);
    let visible = |x, y| {
        unrestricted
            || (viewer.is_some()
                && !instances::fog_conceals_cell(
                    viewer,
                    Some(sim.fog()),
                    x,
                    y,
                    current_sight,
                    Some(terrain),
                ))
    };
    if let Some(cover) = surface.cover.as_mut() {
        cover.advance_front(time, visible);
    }
    // A wall (including auto-filled segments) is a live overlay once
    // placed. Remember concealed candidates only until seen or removed.
    if let Some(cover) = surface.cover.as_mut()
        && let Some(grid) = sim.overlay_grid()
    {
        let registry = rt.resources.rules.overlay_registry();
        let wall = |id| registry.flags(id).is_some_and(|v| v.wall);
        if first && grid.has_any_wall(registry) {
            for (x, y, c) in grid.iter_occupied() {
                if c.overlay_id.is_some_and(wall) {
                    cover.queue_wall(x, y);
                }
            }
        }
        for c in updates {
            if wall(c.overlay_id) {
                cover.queue_wall(c.rx, c.ry);
            }
        }
        cover.reveal_walls(|x, y| {
            let c = grid.cell(x, y);
            if !wall(c.overlay_id?) {
                return None;
            }
            Some(visible(x, y) || (viewer.is_some() && c.wall_owner == viewer))
        });
    }
    let dry = |x, y| {
        terrain.cell(x, y).is_some_and(|c| {
            c.land_type != crate::rules::terrain_rules::LandType::Water.as_index()
                && !deck(sim.overlay_grid().and_then(|g| g.cell(x, y).overlay_id))
        })
    };

    for e in frame.objects() {
        if !matches!(
            e.category(),
            EntityCategory::Unit | EntityCategory::Structure
        ) || e.in_limbo()
            || !e.is_object_alive()
            || e.is_warped_out()
            || e.is_warping_in()
            || e.is_falling_down()
            || e.on_carryall
            || e.in_tube
            || e.sinking.is_active()
            || e.seen.visual_character == 5
            || (!unrestricted && e.seen.fog_concealed)
        {
            continue;
        }
        let known = |x, y| e.seen.observer.owner_is_allied || visible(x, y);
        if e.category() == EntityCategory::Structure {
            let Some(cover) = surface.cover.as_mut() else {
                continue;
            };
            let base = [e.position.rx(), e.position.ry()];
            let Some(object) = sim
                .interner()
                .object_type(e.type_ref(), &rt.resources.rules)
            else {
                continue;
            };
            // Seeing any occupied cell admits a multi-cell structure. The
            // build cursor, clearance ring, bib and bounding box do not.
            if unrestricted
                || e.seen.observer.owner_is_allied
                || object.foundation.cell_offsets().any(|(dx, dy)| {
                    base[0]
                        .checked_add_signed(dx)
                        .zip(base[1].checked_add_signed(dy))
                        .is_some_and(|(x, y)| visible(x, y))
                })
            {
                cover.build(
                    e.stable_id(),
                    base,
                    e.type_ref().index(),
                    object.foundation.cell_offsets(),
                );
            }
            continue;
        }
        if e.on_bridge()
            || e.ion_blast_lift_pixels() != 0
            || !rolls(e.locomotor.as_ref().map(|l| l.active_kind()))
        {
            continue;
        }
        let [x, y] = position_world_xy(&e.position);
        let (Ok(rx), Ok(ry)) = (
            u16::try_from(x.div_euclid(256)),
            u16::try_from(y.div_euclid(256)),
        ) else {
            continue;
        };
        if !known(rx, ry) || !dry(rx, ry) {
            continue;
        }
        let Some(cell) = terrain.cell(rx, ry) else {
            continue;
        };
        let Ok(floor) =
            crate::util::lepton::ground_height_leptons(cell.level, cell.slope_type, x, y)
        else {
            continue;
        };
        if touches_ground(e.place.world_z_leptons, floor) {
            if let Some(cover) = surface.cover.as_mut() {
                if first {
                    cover.starting_vehicle(rx, ry);
                }
                cover.vehicle(e.stable_id(), [x, y], |x, y| known(x, y) && dry(x, y));
            }
            if tracks {
                let ty = sim
                    .interner()
                    .object_type(e.type_ref(), &rt.resources.rules);
                let mass = ty.map_or(1., |t| {
                    (0.46 + t.weight.to_num::<f32>() * 0.14 + (t.size as f32) * 0.07)
                        .clamp(0.46, 1.86)
                });
                let tyre = ty.is_some_and(|t| {
                    t.speed_type == crate::rules::locomotor_type::SpeedType::Wheel
                });
                surface.tracks(e.stable_id(), [x, y], mass, tyre);
            }
        }
    }
}

pub(super) fn update(
    surface: &mut crate::render::landscape::Landscape,
    host: &SimHost,
    local: Option<&str>,
    unrestricted: bool,
    objects: &mut super::draw_plan_lowering::PlannedObjects,
    queue: &wgpu::Queue,
    forecast: &crate::render::climate::Climate,
) {
    // Admit preplaced buildings and seed the first positions before the
    // first tick, including paused previews and restored matches.
    observe_ground_cover(surface, host, local, unrestricted, &[]);
    let (Some(rt), Some(frame)) = (host.presentation(), host.frame()) else {
        return;
    };
    let sim = &rt.simulation;
    let Some(terrain) = sim.resolved_terrain() else {
        return;
    };
    let viewer = local.and_then(|v| sim.interner().get(v));
    let current_sight = sim.effective_fog_of_war(viewer);
    let contacts = objects.iter().filter_map(|plan| {
        let id = plan.parent.id;
        let mut mover = None;
        let (x, y, z, contact) = if let Some([x, y, z]) = plan.effect_anchor {
            let effect = if plan.impact.is_some() {
                Contact::Blast(id, [x, y])
            } else if plan.burns_ground {
                Contact::Fire(id, [x, y])
            } else {
                return None;
            };
            (x, y, z, effect)
        } else {
            let e = frame.object(id)?;
            if !matches!(
                e.category(),
                EntityCategory::Unit | EntityCategory::Aircraft
            ) || e.on_bridge()
                || e.on_carryall
                || (!unrestricted && e.seen.fog_concealed)
                || e.seen.visual_character == 5
                || !e.is_object_alive()
                || e.sinking.is_active()
                || e.is_warped_out()
                || e.is_falling_down()
            {
                return None;
            }
            let kind = e.locomotor.as_ref()?.active_kind();
            if !rolls(Some(kind))
                && !matches!(
                    kind,
                    LocomotorKind::Ship
                        | LocomotorKind::Hover
                        | LocomotorKind::Jumpjet
                        | LocomotorKind::Fly
                )
            {
                return None;
            }
            mover = Some((e, kind));
            let [x, y] = position_world_xy(&e.position);
            (
                x,
                y,
                e.place.world_z_leptons,
                Contact::Wheels(id, [x, y], 0., false),
            )
        };
        let (rx, ry) = (
            u16::try_from(x.div_euclid(256)).ok()?,
            u16::try_from(y.div_euclid(256)).ok()?,
        );
        // Always require current sight, even if remembered terrain is visible.
        if !unrestricted
            && (viewer.is_none()
                || instances::fog_conceals_cell(
                    viewer,
                    Some(sim.fog()),
                    rx,
                    ry,
                    current_sight,
                    Some(terrain),
                ))
        {
            return None;
        }
        let cell = terrain.cell(rx, ry)?;
        if deck(sim.overlay_grid().and_then(|g| g.cell(rx, ry).overlay_id)) {
            return None;
        }
        let floor =
            crate::util::lepton::ground_height_leptons(cell.level, cell.slope_type, x, y).ok()?;
        let water = cell.land_type == crate::rules::terrain_rules::LandType::Water.as_index();
        if water && matches!(contact, Contact::Blast(..)) {
            return touches_ground(z, floor)
                .then_some(Contact::Splash(id, [x, y, i32::from(cell.level as i8)]));
        }
        if let Some((entity, kind)) = mover {
            let level = floor as f32 / crate::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS as f32;
            if !water
                && matches!(
                    kind,
                    LocomotorKind::Hover | LocomotorKind::Jumpjet | LocomotorKind::Fly
                )
            {
                let dz = z.saturating_sub(floor);
                let min = if kind == LocomotorKind::Hover { 0 } else { 35 };
                if !(min..322).contains(&dz) {
                    return None;
                }
                return Some(Contact::Downwash(
                    id,
                    [x, y],
                    level,
                    (1. - dz as f32 / 322.)
                        * if kind == LocomotorKind::Hover {
                            0.64
                        } else {
                            1.
                        },
                ));
            }
            if matches!(kind, LocomotorKind::Jumpjet | LocomotorKind::Fly) {
                return None;
            }
            if water {
                let rules = &rt.resources.rules;
                let object = sim.interner().object_type(entity.type_ref(), rules)?;
                if object.underwater || !object.makes_wake(kind, rules) || !touches_ground(z, floor)
                {
                    return None;
                }
                return Some(Contact::Wake(id, [x, y], floor));
            }
            if !rolls(Some(kind)) || !touches_ground(z, floor) {
                return None;
            }
            let tyre = sim
                .interner()
                .object_type(entity.type_ref(), &rt.resources.rules)
                .is_some_and(|t| t.speed_type == crate::rules::locomotor_type::SpeedType::Wheel);
            return Some(Contact::Wheels(id, [x, y], level, tyre));
        }
        touches_ground(z, floor).then_some(contact)
    });
    let homes = std::array::from_fn(|i| {
        let (x, y) = sim.session().waypoint_cell(i as i32).unwrap_or((0, 0));
        [f32::from(x), f32::from(y)]
    });
    surface.update(
        queue,
        sim.session().binary_frame(),
        contacts,
        forecast,
        &homes,
        terrain,
        |id| sim.anim(id).is_some(),
    );
    // Leave the animation in the simulation and replace only the stock
    // moving-ship rings where a visible churn trail is actually present.
    // Keep custom wakes, underwater effects and separate impact splashes.
    if surface.has_trails(|id| sim.anim(id).is_some()) {
        let name = &rt.resources.rules.general.wake.name;
        if (name.eq_ignore_ascii_case("WAKE1") || name.eq_ignore_ascii_case("WAKE"))
            && let Some(stock) = sim.interner().get(name)
        {
            objects.retain(|plan| {
                let Some(anim) = sim.anim(plan.parent.id) else {
                    return true;
                };
                if !anim.is_movement_wake()
                    || anim.type_id() != stock
                    || anim.draw_flags() != 0x600
                    || anim.owner_entity().is_some()
                {
                    return true;
                }
                let p = anim.world_coord();
                !surface.replaces_ring(plan.parent.id, [p.x, p.y])
            });
        }
    }
}

#[cfg(all(test, tests_app_presentation_render))]
mod tests {
    use super::*;

    #[test]
    fn live_spans_filter_all_contacts_and_only_ground_movers_leave_tracks() {
        for id in [74, 88, 99, 122, 125, 205, 224, 230, 233, 236] {
            assert!(deck(Some(id)));
        }
        for id in [24, 73, 100, 101, 204, 231, 232, 237] {
            assert!(!deck(Some(id)));
        }
        assert!(!deck(None));
        assert!(rolls(Some(LocomotorKind::Drive)));
        for kind in [
            LocomotorKind::Hover,
            LocomotorKind::Ship,
            LocomotorKind::Jumpjet,
        ] {
            assert!(!rolls(Some(kind)));
        }
    }

    #[test]
    fn accept_offsets_but_reject_airbursts_and_below_surface_effects() {
        for floor in [-104, 0, 416, 832] {
            for dh in [-48, 0, 48] {
                assert!(touches_ground(floor + dh, floor));
            }
            for dh in [-104, -49, 49, 104, 512] {
                assert!(!touches_ground(floor + dh, floor));
            }
        }
    }
}
