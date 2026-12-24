//! Native constructor/Logic/reset comparisons. The corpus executes retail
//! 54FE60, 550150 and scene-clear534949->550000; it does not replay IStream.

use super::*;
use crate::sim::projectile::ProjectileCoord;
#[test]
fn single_color_laser_draws_through_special_house_color_path_at_high_detail() {
    let mut lasers = Lasers::default();
    lasers.create(
        LaserBirth {
            frame: 100,
            from: ProjectileCoord::new(1280, 1280, 0),
            to: ProjectileCoord::new(1536, 1280, 0),
            z_adjust: 0,
            duration: 15,
            width: 3,
            supported: false,
            color: LaserColor::SingleColor([240, 80, 40]),
            fade_start: crate::util::native_x87::NativeF32Bits::ONE,
            fade_end: crate::util::native_x87::NativeF32Bits::POSITIVE_ZERO,
            tracking: None,
            beam_light: Default::default(),
        },
        |_| panic!("single-color laser must not query house color"),
    );
    let draw = lasers.draws().next().unwrap();
    assert_eq!(draw.color, LaserDrawColor::House([240, 80, 40]));
    let mut lines = Vec::new();
    draw.lines([0, 0], true, |line| lines.push(line));
    assert!(!lines.is_empty());
    let obs = serde_json::to_value(lasers.observations().next().unwrap()).unwrap();
    assert_eq!(obs["house_color"], true);
    assert_eq!(obs["rgb"], serde_json::json!([240, 80, 40]));
}
