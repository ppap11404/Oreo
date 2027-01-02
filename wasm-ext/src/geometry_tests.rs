use super::*;

fn covered(shape: Shape, p: Point, hit: bool) {
    assert_eq!(shape.hit(p).is_some(), hit, "{shape:?} at {p:?}");
    if hit {
        let (lo, hi) = shape.bounds().expect("a hit needs finite bounds");
        assert!((0..2).all(|i| (lo[i]..=hi[i]).contains(&i64::from(p[i]))));
    }
}

#[test]
fn rectangle_circle_and_segment_do_not_change_their_boundary_policy() {
    let rect = Shape::Rect {
        corner: [-3, -1],
        size: [4, 3],
    };
    let circle = Shape::Circle {
        center: [0, 0],
        radius: 5,
    };
    let line = Shape::Segment {
        from: [-3, -1],
        to: [4, -1],
        half_width: 1,
    };
    for x in -8..=8 {
        for y in -8..=8 {
            covered(rect, [x, y], (-3..1).contains(&x) && (-1..2).contains(&y));
            covered(circle, [x, y], x * x + y * y <= 25);
            covered(line, [x, y], (-3..=4).contains(&x) && (-2..=0).contains(&y));
        }
    }
    for shape in [
        Shape::Segment {
            from: [2, 2],
            to: [2, 2],
            half_width: 10,
        },
        Shape::Segment {
            from: [2, 2],
            to: [3, 2],
            half_width: -1,
        },
        Shape::Cone {
            from: [0, 0],
            through: [1, 1],
            radius: 4,
            angle: 75,
        },
        Shape::Cone {
            from: [0, 0],
            through: [0, 0],
            radius: 4,
            angle: 45,
        },
        Shape::Rect {
            corner: [0, 0],
            size: [0, 1],
        },
        Shape::Circle {
            center: [0, 0],
            radius: -1,
        },
    ] {
        assert!(shape.bounds().is_none());
        covered(shape, [0, 0], false);
    }
}

#[test]
fn aimed_cell_queries_match_the_sdk_integer_reference_in_every_octant() {
    let angles = [
        (30, 933_013i64),
        (45, 853_553),
        (60, 750_000),
        (90, 500_000),
        (120, 250_000),
        (180, 0),
    ];
    for u in -4i64..=4 {
        for v in -4i64..=4 {
            let axis = u * u + v * v;
            let end = [u as i32, v as i32];
            for x in -10i64..=10 {
                for y in -10i64..=10 {
                    let p = [x as i32, y as i32];
                    let dot = u * x + v * y;
                    let d = x * x + y * y;
                    let cross = u * y - v * x;
                    let front = axis != 0 && dot >= 0;
                    covered(
                        Shape::Segment {
                            from: [0, 0],
                            to: end,
                            half_width: 2,
                        },
                        p,
                        front && dot <= axis && cross * cross <= 4 * axis,
                    );
                    for (angle, coefficient) in angles {
                        let shape = Shape::Cone {
                            from: [0, 0],
                            through: end,
                            radius: 8,
                            angle,
                        };
                        let hit =
                            front && d <= 64 && dot * dot * 1_000_000 >= coefficient * axis * d;
                        covered(shape, p, hit);
                        if hit {
                            assert_eq!(shape.hit(p), Some(d as u128));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn full_signed_coordinate_domain_does_not_wrap_or_clamp_to_a_hit() {
    let (low, high) = (i32::MIN, i32::MAX);
    let diag = Shape::Segment {
        from: [low, low],
        to: [high, high],
        half_width: high,
    };
    covered(diag, [low, high], false);
    covered(diag, [high, high], true);
    covered(diag, [0, 0], true);
    assert_eq!(
        diag.hit([high, high]),
        Some(2 * u128::from(u32::MAX).pow(2))
    );
    let extreme = Shape::Cone {
        from: [low, low],
        through: [high, high],
        radius: high,
        angle: 90,
    };
    covered(extreme, [-1, low], true);
    covered(extreme, [low, -1], true);
    covered(extreme, [low, 0], false);
    covered(extreme, [high, high], false);
    covered(
        Shape::Rect {
            corner: [high, low],
            size: [high, high],
        },
        [high, -2],
        true,
    );
    covered(
        Shape::Circle {
            center: [high, high],
            radius: high,
        },
        [low, low],
        false,
    );
    assert_eq!(
        distance_squared([high, low], [low, high]),
        2 * u128::from(u32::MAX).pow(2)
    );
}
