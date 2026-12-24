use super::*;
use crate::sim::rng::MainRng;
fn phobos_style() -> FlareStyle {
    FlareStyle {
        color: [0, 0, 255],
        z_adjust: -5,
        phobos: true,
    }
}

#[test]
fn phobos_step_draws_its_own_main_range() {
    let mut shades = AirstrikeShades::default();
    let main = MainRng::new(31);
    let reference = MainRng::new(31);
    let calls = [TacticalLineCall::Designation {
        id: 7,
        coords: [
            DriveCoord {
                x: 5248,
                y: 5248,
                z: 0,
            },
            DriveCoord {
                x: 5504,
                y: 5248,
                z: 0,
            },
        ],
        style: phobos_style(),
    }];
    shades.step(&calls, &main.draws(), true);
    reference.draws().ranged(745, 1000);
    assert_eq!(main.logical_state(), reference.logical_state());
}
