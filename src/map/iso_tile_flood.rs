//! Original MapClass::FloodFillIsoTileType56EB80 control flow.
//!
//! Each cell write, Recalc47D2B0, and radar publication completes before the
//! next neighbor lookup. Membership is the live tile identity; no separate
//! visited set may replace it. The host retains real/dummy allocation identity.

pub(crate) type Coord = (i16, i16);

pub(crate) trait IsoTileFloodHost {
    type Cell: Copy;
    type Error;

    fn lookup(&mut self, requested: Coord) -> Self::Cell;
    fn tile(&self, cell: Self::Cell) -> i32;
    fn write_tile(&mut self, cell: Self::Cell, tile: i32) -> Result<(), Self::Error>;
    fn recalc(&mut self, cell: Self::Cell, level_override: i32) -> Result<(), Self::Error>;
    fn radar(&mut self, cell: Self::Cell);
    /// Native's initial tactical dirty rectangle precedes the equality guard.
    fn initial_screen(&mut self, requested: Coord, cell: Self::Cell);
}

enum Frame {
    Enter {
        requested: Coord,
        recursive_old: Option<i32>,
    },
    Neighbor {
        requested: Coord,
        old: i32,
        direction: u8,
    },
}

/// Explicit depth-first frames preserve native recursion order without tying
/// the connected terrain region's size to the Rust call-stack capacity.
pub(crate) fn replace_connected<H: IsoTileFloodHost>(
    host: &mut H,
    requested: Coord,
    replacement: i32,
    level_override: i32,
) -> Result<(), H::Error> {
    let mut frames = vec![Frame::Enter {
        requested,
        recursive_old: None,
    }];
    while let Some(frame) = frames.pop() {
        match frame {
            Frame::Enter {
                requested,
                recursive_old,
            } => {
                let cell = host.lookup(requested);
                let old = recursive_old.unwrap_or_else(|| {
                    host.initial_screen(requested, cell);
                    host.tile(cell)
                });
                if host.tile(cell) == replacement {
                    continue;
                }
                host.write_tile(cell, replacement)?;
                host.recalc(cell, level_override)?;
                host.radar(cell);
                frames.push(Frame::Neighbor {
                    requested,
                    old,
                    direction: 0,
                });
            }
            Frame::Neighbor {
                requested,
                old,
                direction,
            } => {
                if direction < 7 {
                    frames.push(Frame::Neighbor {
                        requested,
                        old,
                        direction: direction + 1,
                    });
                }
                let delta = crate::util::direction::DIRECTION_DELTAS[usize::from(direction)];
                // 56EB80 steps from its stack request, not retained Cell+24.
                let neighbor = (
                    requested.0.wrapping_add(delta.0 as i16),
                    requested.1.wrapping_add(delta.1 as i16),
                );
                let cell = host.lookup(neighbor);
                if host.tile(cell) == old {
                    // The recursive entry performs its own second lookup.
                    frames.push(Frame::Enter {
                        requested: neighbor,
                        recursive_old: Some(old),
                    });
                }
            }
        }
    }
    Ok(())
}
