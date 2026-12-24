//! Native6591B0 histories exercise this production registry, including
//! reverse traversal, stable compaction, same-frame and clipped retirement.
use super::*;
/// Kind2 in 6591B0/659CA0: at the requested rate nothing is culled, yet each
/// active eruption spends one Main 0..99 draw and draws ftol(length / 20)
/// segments. At Logic rate 0 the rate cube is 0, so the draw culls it; a
/// culled eruption then ages out without lines or Main draws.
#[test]
fn eruptions_cull_below_the_requested_rate_and_draw_twenty_lepton_segments() {
    use crate::sim::projectile::ProjectileCoord;
    let birth = RadiationBeamBirth {
        frame: 0,
        from: ProjectileCoord::new(2048, 2048, 0),
        to: ProjectileCoord::new(3048, 2048, 0),
        z_adjust: 0,
        color: [0, 255, 0],
        house: None,
        house_color: crate::sim::combat::radiation_beam::BeamHouseColor::None,
        duration: 10,
        amplitude: crate::util::native_x87::NativeF64Bits::from_bits(300.0_f64.to_bits()),
        eruption: true,
    };
    let viewport = SurfaceLineViewport {
        camera: [0, 0],
        clip: [-8192, -8192, 16384, 16384],
        z_origin_y: 0,
        zoom: 1.0,
    };
    let length = f64::from_bits(BeamGeometry::new(birth.from, birth.to).length().bits());
    let main = crate::sim::rng::MainRng::new(5);
    let mut reference = crate::sim::rng::SimRng::new(5);
    let mut beams = RadiationBeams::default();
    beams.create(birth, |_, _| [0; 3]);
    beams.composite(30, viewport, &main.draws(), |_| true);
    reference.next_range_i32_inclusive(0, 99);
    assert_eq!(main.logical_state(), reference.logical_state());
    assert_eq!(beams.draws().len(), (length / 20.0) as usize);
    beams.composite(0, viewport, &main.draws(), |_| true);
    reference.next_range_i32_inclusive(0, 99);
    assert!(beams.draws().is_empty());
    for _ in 2..birth.duration {
        beams.composite(0, viewport, &main.draws(), |_| true);
    }
    assert_eq!(main.logical_state(), reference.logical_state());
    assert!(beams.live.is_empty());
}

#[test]
fn docked_viewport_origin_clips_radiation_beams_against_client_size() {
    use crate::sim::projectile::ProjectileCoord;
    let from = ProjectileCoord::new(1280, 1280, 0);
    let to = ProjectileCoord::new(1536, 1280, 0);
    let (fx, fy) = crate::util::lepton::absolute_leptons_to_screen(from.x, from.y, from.z);
    let viewport = SurfaceLineViewport {
        camera: [fx as i32 - 20, fy as i32 - 10],
        clip: [120, 40, 200, 150],
        z_origin_y: 80,
        zoom: 1.0,
    };
    let birth = RadiationBeamBirth {
        frame: 0,
        from,
        to,
        z_adjust: 0,
        color: [0, 255, 0],
        house: None,
        house_color: crate::sim::combat::radiation_beam::BeamHouseColor::None,
        duration: 15,
        amplitude: crate::util::native_x87::NativeF64Bits::from_bits(12.0_f64.to_bits()),
        eruption: false,
    };
    let main = crate::sim::rng::MainRng::new(5);
    let mut beams = RadiationBeams::default();
    beams.create(birth, |_, _| [0; 3]);
    beams.composite(30, viewport, &main.draws(), |_| true);
    assert!(!beams.draws().is_empty());

    // A beam positioned past the right edge of the client viewport (`x >= 200`,
    // even though `< 120 + 200`) must be clipped out instead of leaking into the sidebar.
    let overflow_viewport = SurfaceLineViewport {
        camera: [fx as i32 - 220, fy as i32 - 10],
        clip: [120, 40, 200, 150],
        z_origin_y: 80,
        zoom: 1.0,
    };
    let mut overflow = RadiationBeams::default();
    overflow.create(birth, |_, _| [0; 3]);
    overflow.composite(30, overflow_viewport, &main.draws(), |_| true);
    assert!(overflow.draws().is_empty());
}
