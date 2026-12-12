//! Compile optional building hit locations once, after the art foundation
//! has been projected. The empty list preserves native building behaviour.
use super::{foundation::Foundation, ini_parser::IniSection};
use std::collections::BTreeSet;

pub(super) fn read(section: &IniSection, foundation: &Foundation) -> Box<[[i32; 3]]> {
    let mode = section.read_string("TargetPoints.Mode", "", 32);
    let mut points = Vec::new();
    if mode.eq_ignore_ascii_case("Custom") {
        for i in 0..section.read_int("TargetPoints.Count", 0).clamp(0, 256) {
            if let Some(p) = section.read_coord3_value(&format!("TargetPoints.{i}"))
                && p.iter().all(|v| i16::try_from(*v).is_ok())
                && !points.contains(&p)
            {
                points.push(p);
            }
        }
    } else if mode.eq_ignore_ascii_case("Foundation") {
        let spacing = section.read_int("TargetPoints.Spacing", 1).clamp(1, 256);
        let z = section.read_int("TargetPoints.Height", 0).clamp(0, 32767);
        let (w, h) = foundation.dimensions();
        let cells: BTreeSet<_> = foundation
            .cell_offsets()
            .map(|(x, y)| (i32::from(x), i32::from(y)))
            .collect();
        for &(x, y) in &cells {
            // Keep corners and thin tips, including the edges of cutouts.
            let vertical = !cells.contains(&(x - 1, y)) || !cells.contains(&(x + 1, y));
            let horizontal = !cells.contains(&(x, y - 1)) || !cells.contains(&(x, y + 1));
            if (vertical && horizontal)
                || (vertical && y % spacing == 0)
                || (horizontal && x % spacing == 0)
            {
                points.push([
                    x * 256 + 128 - i32::from(w) * 128,
                    y * 256 + 128 - i32::from(h) * 128,
                    z,
                ]);
            }
        }
    }
    points.into_boxed_slice()
}
