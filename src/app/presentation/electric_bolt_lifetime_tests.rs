//! Original EBolt manager visits, including repeated tactical draws at the
//! same binary frame, rejected clips, reverse order and scene clearing.

use super::*;
use crate::sim::projectile::ProjectileCoord;
/// A Unit's `+0x6DC` holds one owned bolt: a second bolt while the first
/// lives gets no owner (`0x006FD5F2`), and once the first has faded the next
/// one links again. Each pass moves an owned bolt to its owner's FLH, keeps
/// it on the static zero answer, and detaches it at its last source when the
/// Unit is gone (`0x004C2830`, `0x00735789`).
#[test]
fn a_unit_owns_one_bolt_whose_source_follows_it() {
    use crate::sim::combat::electric_bolt::ElectricBoltOwner;
    let owner = ElectricBoltOwner {
        unit: 7,
        weapon_index: 0,
    };
    let birth = |x| ElectricBoltBirth {
        frame: 0,
        from: ProjectileCoord::new(x, 0, 0),
        to: ProjectileCoord::new(0, 0, 0),
        z_adjust: 0,
        phase: 0,
        alternate_color: false,
        draw_as_laser: false,
        random_range: 100,
        beam_light: Default::default(),
        segment_length: 0,
        colors: [None; 3],
        owner: Some(owner),
    };
    let mut bolts = ElectricBolts::default();
    bolts.create(birth(10));
    bolts.create(birth(20));
    let owners: Vec<_> = bolts.live.iter().map(|bolt| bolt.birth.owner).collect();
    assert_eq!(owners, [Some(owner), None]);

    let host = SimHost::default();
    bolts.live[0].owner_source = Some(ProjectileCoord::new(99, 1, 2));
    bolts.follow_owners(&host);
    let sources: Vec<_> = bolts.live.iter().map(|bolt| bolt.birth.from.x).collect();
    assert_eq!(sources, [99, 20], "only the owned bolt follows");
    bolts.live[0].owner_source = Some(ProjectileCoord::new(0, 0, 0));
    bolts.follow_owners(&host);
    assert_eq!(bolts.live[0].birth.from, ProjectileCoord::new(99, 1, 2));
    bolts.live[0].owner_source = None;
    bolts.follow_owners(&host);
    assert_eq!(bolts.live[0].birth.owner, None, "the gone Unit detaches");
    assert_eq!(bolts.live[0].birth.from, ProjectileCoord::new(99, 1, 2));

    let mut bolts = ElectricBolts::default();
    bolts.create(birth(10));
    bolts.live[0].decay = 0;
    bolts.live.retain(|bolt| bolt.decay != 0);
    bolts.create(birth(30));
    assert_eq!(
        bolts.live[0].birth.owner,
        Some(owner),
        "the slot is free again"
    );
}

#[test]
fn docked_viewport_origin_accepts_electric_bolts_inside_client_top_left_band() {
    let from = ProjectileCoord::new(1280, 1280, 0);
    let to = ProjectileCoord::new(1360, 1280, 0);
    let (fx, fy) = crate::util::lepton::absolute_leptons_to_screen(from.x, from.y, from.z);
    let viewport = SurfaceLineViewport {
        camera: [fx as i32 - 20, fy as i32 - 10],
        clip: [120, 40, 200, 150],
        z_origin_y: 80,
        zoom: 1.0,
    };
    let palette = ElectricBoltPalette {
        ordinary: 0xFFFF,
        alternate: 0x07E0,
        center: 0x001F,
    };
    let mut bolts = ElectricBolts::default();
    bolts.create(ElectricBoltBirth {
        frame: 0,
        from,
        to,
        z_adjust: 0,
        phase: 0,
        alternate_color: false,
        draw_as_laser: false,
        random_range: 100,
        beam_light: Default::default(),
        segment_length: 0,
        colors: [None; 3],
        owner: None,
    });
    let main = crate::sim::rng::MainRng::new(5);
    let lines = bolts.composite(viewport, Some(palette), &mut main.draws(), |_| true);
    assert!(!lines.is_empty());

    // A bolt past the client viewport's right edge (`x >= 200`, though `< 120 + 200`)
    // must be rejected rather than accepted by the frame-offset clip rect.
    let overflow_viewport = SurfaceLineViewport {
        camera: [fx as i32 - 220, fy as i32 - 10],
        clip: [120, 40, 200, 150],
        z_origin_y: 80,
        zoom: 1.0,
    };
    let mut overflow = ElectricBolts::default();
    overflow.create(ElectricBoltBirth {
        frame: 0,
        from,
        to,
        z_adjust: 0,
        phase: 0,
        alternate_color: false,
        draw_as_laser: false,
        random_range: 100,
        beam_light: Default::default(),
        segment_length: 0,
        colors: [None; 3],
        owner: None,
    });
    let lines = overflow.composite(overflow_viewport, Some(palette), &mut main.draws(), |_| true);
    assert!(lines.is_empty());
}
