//! Derive water coverage from the loaded tiles, in the native diamond's
//! coordinates. Each texel records the water component's edge links and its
//! confidence. The live map supplies the edges actually touching open water.

use std::collections::{HashMap, HashSet};

use crate::map::theater::{TileImage, TileKey, TilesetBounds};

pub(super) struct WaterMaterial {
    pub pixels: Vec<[u8; 2]>,
    pub contacts: [[u16; 4]; 4],
}

fn contains(bounds: Option<TilesetBounds>, tile: u16) -> bool {
    bounds.is_some_and(|range| {
        tile.checked_sub(range.start)
            .is_some_and(|offset| offset < range.count)
    })
}

pub(super) fn build(
    tiles: &HashMap<TileKey, TileImage>,
    water: Option<TilesetBounds>,
    mixed: [Option<TilesetBounds>; 4],
) -> HashMap<TileKey, WaterMaterial> {
    let is_mixed = |id| mixed.iter().any(|&set| contains(set, id));
    if !tiles.keys().any(|key| is_mixed(key.tile_id))
        || !tiles.keys().any(|key| contains(water, key.tile_id))
    {
        return HashMap::new();
    }
    let mut wet_colors = HashMap::<[u8; 3], u64>::new();
    let mut dry_colors = HashMap::<[u8; 3], u64>::new();
    let mut dry_images = HashSet::new();
    let mut depths = [[0u32; 256]; 30];
    let mut wet_total = 0;
    let mut dry_total = 0;
    for (key, tile) in tiles.iter().filter(|(_, tile)| valid_planes(tile)) {
        let wet = contains(water, key.tile_id);
        if !wet && is_mixed(key.tile_id) {
            continue;
        }
        if !wet {
            dry_images.insert((tile.width, tile.height, tile.rgba.as_slice()));
        }
        for (i, &[r, g, b, a]) in tile.rgba.as_chunks::<4>().0.iter().enumerate() {
            if a != 255 {
                continue;
            }
            let color = [r, g, b];
            if wet {
                *wet_colors.entry(color).or_default() += 1;
                wet_total += 1;
                let y = (i / tile.width as usize) as i32 + tile.offset_y;
                if (0..30).contains(&y) {
                    depths[y as usize][tile.depth[i] as usize] += 1;
                }
            } else {
                *dry_colors.entry(color).or_default() += 1;
                dry_total += 1;
            }
        }
    }
    if wet_total == 0 || dry_total == 0 {
        return HashMap::new();
    }
    // Use the water art's own depth signature. A row whose depth is
    // inconsistent provides no strong constraint.
    let flat = depths.map(|row| {
        let (depth, &count) = row.iter().enumerate().max_by_key(|&(_, n)| n).unwrap();
        (count != 0 && count * 10 >= row.iter().sum::<u32>() * 9).then_some(depth as u8)
    });
    let strong: HashSet<_> = wet_colors
        .iter()
        .filter_map(|(&color, &n)| {
            let dry = dry_colors.get(&color).copied().unwrap_or(0);
            (n >= 3 && n * dry_total >= 8 * dry * wet_total).then_some(color)
        })
        .collect();
    tiles
        .iter()
        .filter(|(key, tile)| {
            // A duplicate of known dry art provides no independent
            // evidence for filling this mixed tile.
            valid_planes(tile)
                && is_mixed(key.tile_id)
                && !contains(water, key.tile_id)
                && !dry_images.contains(&(tile.width, tile.height, tile.rgba.as_slice()))
        })
        .filter_map(|(&key, tile)| {
            connected_edges(tile, &wet_colors, &strong, flat).map(|material| (key, material))
        })
        .collect()
}

fn valid_planes(tile: &TileImage) -> bool {
    let pixels = tile.width as usize * tile.height as usize;
    pixels != 0 && tile.rgba.len() / 4 == pixels && tile.depth.len() == pixels
}

fn connected_edges(
    tile: &TileImage,
    wet: &HashMap<[u8; 3], u64>,
    strong: &HashSet<[u8; 3]>,
    flat: [Option<u8>; 30],
) -> Option<WaterMaterial> {
    let width = tile.width as usize;
    let mut mask = vec![[0; 2]; tile.rgba.len() / 4];
    let mut water_contacts = [[0; 4]; 4];
    let mut confidence = vec![0; mask.len()];
    let mut edges = vec![0; mask.len()];
    for (i, &[r, g, b, a]) in tile.rgba.as_chunks::<4>().0.iter().enumerate() {
        let x = (i % width) as i32 + tile.offset_x;
        let y = (i / width) as i32 + tile.offset_y;
        if !(0..29).contains(&y) || a != 255 {
            continue;
        }
        let left = 30 - 2 * (y + 1).min(29 - y);
        let right = 60 - left;
        if !(left..right).contains(&x)
            || flat[y as usize].is_some_and(|z| tile.depth[i].abs_diff(z) > 1)
            || !wet.contains_key(&[r, g, b])
        {
            continue;
        }
        confidence[i] = if strong.contains(&[r, g, b]) { 2 } else { 1 };
        let row_bits = if y < 15 { 0 } else { 2 };
        if x < left + 2 {
            edges[i] |= 1 << row_bits;
        }
        if x >= right - 2 {
            edges[i] |= 2 << row_bits;
        }
    }
    // Nearby uniquely wet colors increase the score of a shared palette
    // color. Isolated palette matches still have no water coverage.
    let scores: Vec<_> = confidence
        .iter()
        .enumerate()
        .map(|(i, &value)| {
            if value == 0 {
                return 0;
            }
            let (x, y) = (i % width, i / width);
            let mut possible = 0;
            let mut certain = 0;
            for row in y.saturating_sub(1)..=(y + 1).min(tile.height as usize - 1) {
                for col in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let sample = confidence[row * width + col];
                    possible += u32::from(sample != 0);
                    certain += u32::from(sample == 2);
                }
            }
            confidence_score(value, possible, certain)
        })
        .collect();
    let mut candidates: Vec<_> = scores.iter().map(|&score| score > 0).collect();

    // Preserve all four possible contacts in atlas space. The same art can
    // appear beside water or land in different cells on the same map.
    let mut component = Vec::new();
    for start in 0..candidates.len() {
        if !std::mem::take(&mut candidates[start]) {
            continue;
        }
        component.clear();
        component.push(start);
        let mut cursor = 0;
        let mut contacts = [0; 4];
        let mut contact_rows = [0; 4];
        while let Some(&i) = component.get(cursor) {
            cursor += 1;
            if edges[i] != 0 {
                let diamond_row = (i / width) as i32 + tile.offset_y;
                for (edge, n) in contacts.iter_mut().enumerate() {
                    if edges[i] & (1 << edge) != 0 {
                        *n += 1;
                        contact_rows[edge] |= 1u16 << (diamond_row % 15);
                    }
                }
            }
            let neighbors = [
                (i % width > 0).then(|| i - 1),
                (i % width + 1 < width).then_some(i + 1),
                i.checked_sub(width),
                Some(i + width),
            ];
            component.extend(
                neighbors
                    .into_iter()
                    .flatten()
                    .filter(|&index| candidates.get_mut(index).is_some_and(std::mem::take)),
            );
        }
        let edge_bits = contacts
            .iter()
            .enumerate()
            .fold(0, |bits, (edge, &n)| bits | (u8::from(n >= 2) << edge));
        if edge_bits != 0 && component.len() >= 12 {
            for &i in &component {
                mask[i] = [edge_bits, scores[i]];
            }
            for (entry, connected_edges) in water_contacts.iter_mut().enumerate() {
                if edge_bits & (1 << entry) != 0 {
                    for (exit, rows) in connected_edges.iter_mut().enumerate() {
                        if edge_bits & (1 << exit) != 0 {
                            *rows |= contact_rows[entry];
                        }
                    }
                }
            }
        }
    }
    (water_contacts != [[0; 4]; 4]).then_some(WaterMaterial {
        pixels: mask,
        contacts: water_contacts,
    })
}

fn confidence_score(palette: u8, possible: u32, certain: u32) -> u8 {
    if palette == 0 || possible < 3 || certain == 0 {
        return 0;
    }
    let palette_weight = if palette == 2 { 122 } else { 51 };
    let neighborhood_weight = 133 * (possible + 2 * certain) / 27;
    (palette_weight + neighborhood_weight) as u8
}

#[cfg(all(test, tests_render_s_z))]
mod tests {
    use super::confidence_score;

    #[test]
    fn water_confidence_rewards_wet_colors_and_continuous_neighboring_water() {
        assert_eq!(confidence_score(1, 1, 0), 0);
        assert_eq!(confidence_score(2, 1, 1), 0);
        let weak = confidence_score(1, 5, 2);
        assert!(weak > 0 && weak < confidence_score(2, 5, 2));
        assert!(weak < confidence_score(1, 9, 7));
        assert_eq!(confidence_score(2, 9, 9), 255);
    }
}
