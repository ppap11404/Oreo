//! Pure integer geometry shared by native simulation queries and script
//! targeting. A point and its shape must be in the same units: cell or
//! world. Coordinates here never include a camera or a presentation offset.

pub type Point = [i32; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Inclusive boundary.
    Circle { center: Point, radius: i32 },
    /// Include the low corner. Exclude the two far edges.
    Rect { corner: Point, size: Point },
    /// A strip with flat end caps. A zero direction is invalid.
    Segment {
        from: Point,
        to: Point,
        half_width: i32,
    },
    /// Full angle in degrees. The ray sets direction, not the radius.
    Cone {
        from: Point,
        through: Point,
        radius: i32,
        angle: i32,
    },
}

const SCALE: u128 = 1_000_000;
/// Squared cosine of half the opening angle, in millionths.
pub const fn cone_threshold(angle: i32) -> Option<u128> {
    Some(match angle {
        30 => 933_013,
        45 => 853_553,
        60 => 750_000,
        90 => 500_000,
        120 => 250_000,
        180 => 0,
        _ => return None,
    })
}

fn delta(p: Point, o: Point) -> [i128; 2] {
    [
        i128::from(p[0]) - i128::from(o[0]),
        i128::from(p[1]) - i128::from(o[1]),
    ]
}

fn squared([x, y]: [i128; 2]) -> u128 {
    (x * x + y * y) as u128
}

pub fn distance_squared(a: Point, b: Point) -> u128 {
    squared(delta(a, b))
}

impl Shape {
    /// Inclusive bounds in the same units, without narrowing the far
    /// corners to i32. None indicates invalid geometry, never the world.
    pub fn bounds(self) -> Option<([i64; 2], [i64; 2])> {
        let (a, b, r) = match self {
            Self::Rect {
                corner,
                size: [w, h],
            } => {
                let [x, y] = corner.map(i64::from);
                return (w > 0 && h > 0)
                    .then_some(([x, y], [x + i64::from(w) - 1, y + i64::from(h) - 1]));
            }
            Self::Circle { center, radius } => (center, center, radius),
            Self::Segment {
                from,
                to,
                half_width,
            } if from != to => (from, to, half_width),
            Self::Cone {
                from,
                through,
                radius,
                angle,
            } if from != through && cone_threshold(angle).is_some() => (from, from, radius),
            _ => return None,
        };
        let r = i64::from(r);
        (r >= 0).then(|| {
            (
                [i64::from(a[0].min(b[0])) - r, i64::from(a[1].min(b[1])) - r],
                [i64::from(a[0].max(b[0])) + r, i64::from(a[1].max(b[1])) + r],
            )
        })
    }

    /// On a hit return squared distance to the reference point used for
    /// ranking: the circle center, rectangle corner, or origin of the ray.
    /// Height, occupation, permissions and business priority belong to the
    /// query owner.
    pub fn hit(self, point: Point) -> Option<u128> {
        let (origin, end) = match self {
            Self::Rect {
                corner,
                size: [w, h],
            } => {
                let [x, y] = delta(point, corner);
                return ((0..i128::from(w)).contains(&x) && (0..i128::from(h)).contains(&y))
                    .then(|| squared([x, y]));
            }
            Self::Circle { center, radius } => {
                let d = distance_squared(center, point);
                return (radius >= 0 && d <= u128::from(radius.unsigned_abs()).pow(2)).then_some(d);
            }
            Self::Cone { from, through, .. } => (from, through),
            Self::Segment { from, to, .. } => (from, to),
        };
        let axis = delta(end, origin);
        let p = delta(point, origin);
        let dot = axis[0] * p[0] + axis[1] * p[1];
        let length = squared(axis);
        if dot < 0 || length == 0 {
            return None;
        }
        let dot = dot as u128;
        match self {
            Self::Segment { half_width, .. } => {
                if half_width < 0 || dot > length {
                    return None;
                }
                let cross = (axis[0] * p[1] - axis[1] * p[0]).unsigned_abs();
                // The right side fits in 127 bits. A larger left side is
                // therefore a definite miss, not a saturated comparison.
                let limit = u128::from(half_width as u32).pow(2) * length;
                (cross.checked_mul(cross)? <= limit).then(|| squared(p))
            }
            Self::Cone { radius, angle, .. } => {
                let d = squared(p);
                if radius < 0 || d > u128::from(radius as u32).pow(2) {
                    return None;
                }
                let scale = cone_threshold(angle)?;
                // After the radial test, d < 2^62 and length < 2^65.
                // Compare dot² to ceil(product * scale / SCALE). Split
                // before multiplying so extreme coordinates cannot overflow.
                let product = length * d;
                let threshold =
                    (product / SCALE) * scale + ((product % SCALE) * scale).div_ceil(SCALE);
                (dot * dot >= threshold).then_some(d)
            }
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
#[path = "geometry_tests.rs"]
mod tests;
