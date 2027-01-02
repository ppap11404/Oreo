//! Collect visible building states and explosion animations in world coordinates.
use super::super::draw_plan_lowering::PlannedObjects;
use crate::app::match_runtime::sim_host::SimHost;
use crate::app::renderer_state::RendererState;

/// Prepare once, before any pose or terrain mask for the new view. This
/// also clears the previous level when entering a map without a landscape.
pub(super) fn begin(
    renderer: &mut RendererState,
    match_state: &SimHost,
    presentation: &crate::app::presentation::state::MatchPresentationState,
    tactical: [u32; 4],
) {
    if let Some(effects) = renderer.reshade.as_mut() {
        let sunlight = presentation
            .tile_atlas
            .as_ref()
            .and_then(|a| a.landscape.as_ref())
            .zip(match_state.presentation())
            .and_then(|(map, r)| {
                map.sun_at(r.simulation.session().binary_frame(), &presentation.climate)
            });
        effects.prepare_sun(&renderer.gpu, sunlight);
    }
    let cast = renderer
        .reshade
        .as_ref()
        .and_then(|fx| fx.map_sun())
        .map(|[x, y, _, power]| [x * power, y * power]);
    renderer.unit_frame.models().borrow_mut().map_cast = cast;
    if let Some(atlas) = presentation.unit_atlas.as_ref() {
        let direction = renderer
            .reshade
            .as_ref()
            .and_then(|fx| fx.map_sun())
            .map(|[x, y, _, _]| [x, y]);
        let camera = renderer.batch_renderer.camera_uniform();
        atlas.projected_shadows().begin(direction, camera, tactical);
    }
}

pub(super) fn update(
    renderer: &mut RendererState,
    match_state: &SimHost,
    presentation: &crate::app::presentation::state::MatchPresentationState,
    sandbox_full_visibility: bool,
    local_owner: Option<String>,
    planned_objects: &mut PlannedObjects,
    sprites_glow: bool,
    mut probe: Option<&mut crate::app::studio_trial::Visual>,
) -> bool {
    let have_sources = sprites_glow
        || !presentation.lasers.is_empty()
        || !presentation.electric_bolts.is_empty()
        || !presentation.radiation_beams.is_empty();
    if let Some(effects) = renderer.reshade.as_mut().filter(|effects| {
        effects.solar_lighting()
            || (have_sources && effects.indexed_bloom_enabled())
            || probe.is_some()
    }) && effects.live_mut().ensure_loaded(&renderer.gpu)
    {
        // The built-in sun and an external day/night filter are exclusive.
        // Both reuse the same fog-checked visible building volumes.
        let sun = effects.solar_lighting();
        // Use the same projection as vera_world_at, including Options and wheel zoom.
        let camera = renderer.batch_renderer.camera_uniform();
        let world_size = camera.screen_size.map(|pixels| pixels / camera.zoom);
        let mut grid = crate::render::live_light::LightGrid::new(camera.camera_pos, world_size);
        if let Some([sx, sy, light, power]) = effects.map_sun() {
            // The additive lighting pass owns local occlusion. Blocking an
            // explosion must never darken the unlit scene beneath it.
            grid.local_shadows = have_sources && effects.indexed_bloom_enabled();
            let mut casters = presentation
                .unit_atlas
                .as_ref()
                .map(|atlas| atlas.projected_shadows());
            planned_objects.project_voxels(
                &mut grid,
                [sx, 0.8660254 + sy * 0.5],
                light,
                power,
                casters.as_deref_mut(),
            );
        }
        let mut active = crate::util::lookup_hash::LookupSet::default();
        let mut tick = 0;
        if let (Some(runtime), Some(frame)) = (match_state.presentation(), match_state.frame()) {
            let sim = &runtime.simulation;
            tick = sim.session().binary_frame();
            let viewer = local_owner.and_then(|name| sim.interner().get(&name));
            let bodies = planned_objects.building_body_origins();
            for building in frame.structures() {
                let id = sim.interner().resolve(building.type_ref());
                let Some((asset, raw_rect, bounds)) = effects.live().lookup(id) else {
                    continue;
                };
                if building.in_limbo()
                    || !building.is_object_alive()
                    || building.building_up()
                    || building.building_down()
                    || building.local_look().hidden
                    || building.place.structure.is_none_or(|art| {
                        art.invisible_in_game
                            || (sun && art.current_body_frame != 0)
                            || art.gate_open_body_frame.unwrap_or(0) != 0
                    })
                    || !crate::render::draw_state::DrawState::for_entity(
                        building,
                        tick,
                        0,
                        building.seen.observer,
                    )
                    .visible
                {
                    continue;
                }
                let pos = &building.position;
                let cell = (pos.rx(), pos.ry());
                if !sandbox_full_visibility && building.seen.fog_concealed {
                    continue;
                }
                let x = (f32::from(cell.0) - f32::from(cell.1)) * 30.;
                let lift = f32::from(pos.z() as i8) * 15.;
                let y = (f32::from(cell.0) + f32::from(cell.1)) * 15. - lift;
                let (x, y) = if let Some([fx, fy]) = raw_rect {
                    let Some(pos) = bodies.get(&building.stable_id()) else {
                        continue;
                    };
                    (pos[0] - f32::from(fx), pos[1] - f32::from(fy))
                } else {
                    (x, y)
                };
                let [left, top, right, bottom] = if sun {
                    bounds.map(f32::from)
                } else {
                    effects
                        .live()
                        .front_bounds(asset)
                        .unwrap_or_else(|| bounds.map(f32::from))
                };
                grid.insert(
                    [x, y, lift, -1. - f32::from(asset)],
                    [x + left, y + top, x + right, y + bottom],
                );
                if sun {
                    active.insert(building.stable_id());
                }
            }
            if sun {
                let drawn: crate::util::lookup_hash::LookupSet<_> = planned_objects
                    .iter()
                    .filter(|p| !planned_objects.object_pieces(p).is_empty())
                    .map(|p| p.parent.id)
                    .collect();
                for (id, coord) in frame.anim_coords() {
                    let Some(anim) = sim.anim(id) else { continue };
                    let name = sim.interner().resolve(anim.type_id());
                    // One emitter per rendered AnimClass. Its simulation frame drives decay.
                    let peak = match name {
                        "TWLT100" => 1.0,
                        "TWLT070" | "S_BANG48" | "S_CLSN58" => 0.75,
                        "TWLT050" | "S_BANG34" | "S_CLSN42" => 0.50,
                        _ => continue,
                    };
                    if anim.hidden_for(viewer) {
                        continue;
                    }
                    let (rx, ry, sub_x, sub_y, _) = coord.to_cell_sub_z();
                    if !drawn.contains(&id)
                        && !sandbox_full_visibility
                        && viewer.is_some_and(|v| {
                            !sim.fog().shows_objects_to(
                                v,
                                rx,
                                ry,
                                sim.effective_fog_of_war(Some(v)),
                                sim.resolved_terrain(),
                            )
                        })
                    {
                        continue;
                    }
                    let (x, y) = crate::util::lepton::lepton_to_screen_exact_z(
                        rx, ry, sub_x, sub_y, coord.z,
                    );
                    let lift = crate::util::native_x87::adjust_for_z_standard(coord.z) as f32;
                    let age = anim.runtime().current_frame.max(0) as f32;
                    let power = peak * ((age + 1.) / 4.).min(1.) * (-age / 13.).exp();
                    let record = [x, y - 12., lift + 12., power];
                    grid.insert(record, [x - 245., y - 195., x + 245., y + 155.]);
                    if let Some(view) = probe.as_deref_mut() {
                        view.observe_explosion(id, name, age as i32, record);
                    }
                }
            }
        }
        if (!have_sources || !effects.indexed_bloom_enabled())
            && let Some([x, y, _, _]) = effects.map_sun()
        {
            grid.cull_sun(effects.live(), [x, y]);
        }
        if sun {
            planned_objects.replace_embedded_shadows(&active);
        }
        effects.live_mut().update(&renderer.gpu, grid, tick, |records| {
            if let Some(view) = probe {
                view.submitted_lights(records);
            }
        });
        true
    } else {
        false
    }
}
