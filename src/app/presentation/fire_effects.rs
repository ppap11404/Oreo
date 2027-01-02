//! App-owned persistent weapon wave geometry.
//!
//! The sim owns the fire coordinate (`sim::combat::fire_coord`) and constructs
//! muzzle animations and positioned sound requests; this module lowers waves
//! to render geometry.

use crate::sim::world::Simulation;

/// DrawIt75F9F0's shared endpoint fog admission. Each raster consumes the
/// same simulation coordinates and the same native gate.
fn weapon_wave_visible(
    sim: &Simulation,
    observer: Option<crate::sim::intern::InternedId>,
    wave: &crate::sim::wave::Wave,
) -> bool {
    let Some(observer) = observer else {
        return true;
    };
    let scenario_fog = sim.effective_fog_of_war(Some(observer));
    let endpoint_fogged = |point: crate::sim::projectile::ProjectileCoord| {
        let (Ok(x), Ok(y)) = (
            u16::try_from(point.x.div_euclid(256)),
            u16::try_from(point.y.div_euclid(256)),
        ) else {
            // An off-map endpoint cannot reveal the other end of the wave.
            return true;
        };
        !sim.fog()
            .cell_knowledge(observer, x, y, sim.resolved_terrain())
            .shows_live_objects(scenario_fog)
    };
    wave.visible_through_fog(
        true,
        endpoint_fogged(wave.source()),
        endpoint_fogged(wave.target()),
    )
}

/// Ares GetWaveColorData (Ares.dll 10055270), which WaveClass_Draw_Colors
/// (10057080, hook 0x75FA29) computes once per DrawIt: the colours of the
/// weapon CreateWave registered, with `Wave.IsHouseColor` taking the
/// owner's House+56F9 through the shared colour-map lookup.
pub(crate) fn ares_wave_blend(
    sim: &Simulation,
    frame: &crate::app::presentation::frame::PresentationFrame,
    rules: &crate::rules::ruleset::RuleSet,
    house_colors: &crate::map::houses::HouseColorMap,
    wave: &crate::sim::wave::Wave,
) -> crate::render::wave_geometry::WaveBlend {
    use crate::render::wave_geometry::{WaveBlend, WaveColor};
    let Some(weapon) = sim.ares_wave_weapon(wave, rules) else {
        return WaveBlend::Native;
    };
    let owner_rgb = wave
        .owner_id()
        .and_then(|owner| frame.object(owner))
        .map(|owner| {
            let index = house_colors
                .get(sim.interner().resolve(owner.owner()))
                .copied()
                .unwrap_or(crate::rules::house_colors::NO_REMAP);
            crate::render::palette_light::house_color_rgb(&rules.house_color_ramps, index)
        });
    match weapon
        .ares_visuals
        .wave_color_data(weapon.is_mag_beam, weapon.is_sonic, owner_rgb)
    {
        Some((intensity, color)) => WaveBlend::Ares(WaveColor { intensity, color }),
        None => WaveBlend::AresDisabled,
    }
}

/// Native type0..3 geometry is owned by WaveClass, including projected fade
/// and the type3 Unit endpoint reversal. Rendering translates it once and supplies the
/// current packed destination; it never rebuilds a quad from world endpoints.
/// `blend` answers each wave's pixel colouring; `ares`, whether Ares plays.
pub(crate) fn build_weapon_wave_draws(
    sim: &Simulation,
    observer: Option<crate::sim::intern::InternedId>,
    camera: [i32; 2],
    ares: bool,
    blend: impl Fn(&crate::sim::wave::Wave) -> crate::render::wave_geometry::WaveBlend,
) -> Vec<(u64, crate::render::wave_geometry::WaveDraw)> {
    use crate::render::wave_geometry::{WaveClipPath, WaveDraw, WavePolygon};

    sim.waves()
        .iter()
        .filter_map(|(&id, wave)| {
            let (polygon, source_point) = match wave.wave_type() {
                0 => {
                    let geometry = wave.sonic_draw_geometry(camera)?;
                    (WavePolygon::Sonic(geometry.polygon), geometry.source_point)
                }
                // DrawIt75F9F0's Draw_Laser arm for the TS laser types. Its
                // detail-level-2 gate always passes: Ares
                // WaveClass_Draw_NodLaser_Details (10057120, hook 0x7609E3)
                // reads the level as 2, and only Ares creates lasers.
                1 | 2 => {
                    let geometry = wave.sonic_draw_geometry(camera)?;
                    (WavePolygon::Laser(geometry.polygon), geometry.source_point)
                }
                3 => {
                    let geometry = wave.magnetic_draw_geometry(camera)?;
                    (
                        WavePolygon::Magnetic(geometry.polygon),
                        geometry.source_point,
                    )
                }
                _ => return None,
            };
            if !weapon_wave_visible(sim, observer, wave) {
                return None;
            }
            Some((
                id,
                WaveDraw {
                    polygon,
                    source_point,
                    source_z: wave.source().z,
                    phase: match polygon {
                        WavePolygon::Laser(_) => wave.intensity(),
                        _ => wave.lifetime(),
                    },
                    direction: u8::try_from(wave.direction_octant()).ok()?,
                    // VERA's existing scene Z is contiguous. Native ring
                    // fallback can differ by one clipping-edge pixel; C32's
                    // production footprints remain inside both margins.
                    clip_path: WaveClipPath::Fast,
                    blend: blend(wave),
                    ares,
                },
            ))
        })
        .collect()
}

#[cfg(all(test, tests_app_presentation))]
mod tests {
    use super::*;

    #[test]
    fn wave_visibility_does_not_drop_negative_edge_coordinates() {
        let mut sim = Simulation::new();
        let observer = sim.intern("Americans");
        let edge_wave = crate::sim::wave::Wave::new(
            0,
            crate::sim::projectile::ProjectileCoord::new(-16, 128, 0),
            crate::sim::projectile::ProjectileCoord::new(256, 256, 0),
        );
        assert!(!weapon_wave_visible(&sim, Some(observer), &edge_wave));
        assert!(weapon_wave_visible(&sim, None, &edge_wave));
        sim.fog_mut_for_test()
            .mark_visible_for_owner(observer, 1, 1);
        assert!(weapon_wave_visible(&sim, Some(observer), &edge_wave));

        // Under FogOfWar=yes, both-unrevealed in-bounds waves stay hidden while
        // negative edge coordinates do not fail u16 conversion and drop valid waves.
        sim.session_mut_for_test()
            .game_options_mut_for_test()
            .fog_of_war = true;
        let fogged_wave = crate::sim::wave::Wave::new(
            0,
            crate::sim::projectile::ProjectileCoord::new(512, 512, 0),
            crate::sim::projectile::ProjectileCoord::new(768, 768, 0),
        );
        assert!(!weapon_wave_visible(&sim, Some(observer), &fogged_wave));
        assert!(weapon_wave_visible(&sim, Some(observer), &edge_wave));
        *sim.fog_mut_for_test() = crate::sim::vision::FogState::new(8, 8);
        sim.fog_mut_for_test()
            .set_ground_bits_for_test(observer, 1, 1, 0x08);
        assert!(!weapon_wave_visible(&sim, Some(observer), &edge_wave));
        sim.session_mut_for_test()
            .game_options_mut_for_test()
            .fog_of_war = false;
        assert!(weapon_wave_visible(&sim, Some(observer), &edge_wave));
    }
}
