//! Project only visible, authored subjects. Lay out against the tactical
//! HUD after camera motion, never in simulation or the mouse hit list.
use super::{FieldView, ground_point, object_anchor};
use crate::app::presentation::layout_parts::HudShape as Shape;
use crate::app::ui_modules::gameplay::Gameplay;
use crate::render::bit_font::BitFont;
use crate::sim::gameplay_sdk::callouts::{Callout, Icon, Kind};

type Rect = [i32; 4];
type Point = [i32; 2];
type Color = [u8; 4];

#[derive(Default)]
pub(in crate::app::ui_modules) struct Layer {
    pub shapes: Vec<Shape>,
    pub probe: Vec<serde_json::Value>,
}

fn contains([x, y, w, h]: Rect, [a, b]: Point) -> bool {
    a >= x && b >= y && a < x + w && b < y + h
}
fn overlaps([x, y, w, h]: Rect, [a, b, u, v]: Rect) -> bool {
    x < a + u + 6 && y < b + v + 6 && x + w + 6 > a && y + h + 6 > b
}
fn opacity(mut c: Color, fraction: f32) -> Color {
    c[3] = (c[3] as f32 * fraction.clamp(0., 1.)).round() as u8;
    c
}
fn point(view: &FieldView<'_>, c: &Callout, object: u64) -> Option<Point> {
    let ((x, y), cell) = if object != 0 {
        let e = view.frame.object(object)?;
        if !e.is_object_alive() || e.in_limbo() || e.seen.disguised_to_observer {
            return None;
        }
        let (mut top, cell) = object_anchor(view, object)?;
        // A building's health strip can already be off-screen while its
        // entrance is still centred. Aim halfway down the visible structure.
        if e.place.structure.is_some() {
            let p = e.hud.location;
            let (x, y) = crate::util::lepton::absolute_leptons_to_screen(p.x, p.y, p.z);
            top = ((top.0 + x) * 0.5, (top.1 + y) * 0.5);
        }
        (top, cell)
    } else {
        let (x, y) = view.sim.session().waypoint_cell(c.waypoint?)?;
        let cell = (u16::try_from(x).ok()?, u16::try_from(y).ok()?);
        view.sim.resolved_terrain()?.cell(cell.0, cell.1)?;
        (ground_point(view, cell, (0, 0)), cell)
    };
    let viewport = view.viewport;
    // A pointer on the border must not reveal a hidden target either.
    if !viewport.ignore_visibility {
        let owner = view.player?;
        if !view.sim.fog().shows_objects_to(
            owner,
            cell.0,
            cell.1,
            view.sim.effective_fog_of_war(Some(owner)),
            view.sim.resolved_terrain(),
        ) {
            return None;
        }
    }
    Some(project([x, y], viewport.camera, viewport.zoom))
}
fn project([x, y]: [f32; 2], camera: [f32; 2], zoom: f32) -> Point {
    [
        ((x - camera[0]) * zoom).round() as i32,
        ((y - camera[1]) * zoom).round() as i32,
    ]
}

#[derive(Debug, Clone, Copy)]
struct Position {
    rect: Rect,
    edge: bool,
    /// Direction from the screen centre, in eight clockwise steps from east.
    direction: usize,
}

// Prefer above, then below, then a nearby shoulder. On the border, slide
// along the ray's edge until clear of the ledger, radio, or another badge.
fn place(
    canvas: Rect,
    anchor: Point,
    size: Point,
    body_lift: i32,
    allow_edge: bool,
    occupied: &[Rect],
) -> Option<Position> {
    let [x, y, w, h] = canvas;
    let [width, height] = size;
    let (left, right, top, bottom) = (x + 10, x + w - width - 10, y + 10, y + h - height - 10);
    if right < left || bottom < top {
        return None;
    }
    let [px, py] = anchor;
    let edge = !contains(canvas, anchor);
    let center = [x + w / 2, y + h / 2];
    let (dx, dy) = ((px - center[0]) as f32, (py - center[1]) as f32);
    let direction =
        ((dy.atan2(dx) * 4. / std::f32::consts::PI).round() as i32).rem_euclid(8) as usize;
    let candidate = |a: i32, b: i32| {
        let rect = [a.clamp(left, right), b.clamp(top, bottom), width, height];
        (!occupied.iter().any(|&r| overlaps(rect, r))).then_some(Position {
            rect,
            edge,
            direction,
        })
    };
    if edge {
        if !allow_edge {
            return None;
        }
        let kx = (right - left) as f32 * 0.5 / dx.abs().max(0.01);
        let ky = (bottom - top) as f32 * 0.5 / dy.abs().max(0.01);
        let k = kx.min(ky);
        let a = (left + right) / 2 + (dx * k).round() as i32;
        let b = (top + bottom) / 2 + (dy * k).round() as i32;
        // Try the actual border first. If a full-width radio or the HUD
        // spans that edge, use the closest free band on the same side.
        let vertical = kx < ky;
        let depth = if vertical { right - left } else { bottom - top };
        for inset in (0..=(depth / 2).min(240)).step_by(12) {
            for n in 0..=20 {
                for d in [n * 12, -n * 12] {
                    let trial = if vertical {
                        candidate(a - inset * dx.signum() as i32, b + d)
                    } else {
                        candidate(a + d, b - inset * dy.signum() as i32)
                    };
                    if trial.is_some() {
                        return trial;
                    }
                    if n == 0 {
                        break;
                    }
                }
            }
        }
        return None;
    }
    let above = py - height - 16 - body_lift;
    let below = py + 17 + body_lift.min(24);
    let near = |a, b| {
        let result = candidate(a, b)?;
        let [l, t, u, v] = result.rect;
        let (tx, ty) = (px.clamp(l, l + u), py.clamp(t, t + v));
        let distance = (tx - px).pow(2) + (ty - py).pow(2);
        (distance >= 11 * 11 && distance <= 200 * 200).then_some(result)
    };
    for level in [0, height + 12, 2 * (height + 12), 3 * (height + 12)] {
        for (cx, cy) in [
            (px - width / 2, above - level),
            (px - width / 2, below + level),
            (px + 24, above - level),
            (px - width - 24, above - level),
            (px + 24, below + level),
            (px - width - 24, below + level),
            (px + 32 + level, py - height / 2),
            (px - width - 32 - level, py - height / 2),
        ] {
            if let Some(r) = near(cx, cy) {
                return Some(r);
            }
        }
    }
    None
}

fn lines(text: &str, limit: i32, font: &BitFont) -> Vec<String> {
    // Chinese runs are broken at nearby punctuation whenever possible.
    // Avoid pushing terminal punctuation onto the start of the next line.
    let mut rows = Vec::new();
    let mut line = String::new();
    let mut width = 0;
    for ch in text.chars() {
        let advance = font.text_width(ch.encode_utf8(&mut [0; 4])) as i32;
        if width + advance > limit && !line.is_empty() {
            let last_punct = line
                .char_indices()
                .rev()
                .find(|(_, c)| " 。！？，、；…：!?,".contains(*c))
                .map(|(i, c)| i + c.len_utf8());
            let mut split = last_punct
                .filter(|&i| i * 3 >= line.len() * 2)
                .unwrap_or(line.len());
            if "。，、！？”）】；：!?,.".contains(ch) && split == line.len() {
                split = line.char_indices().last().map_or(split, |(i, _)| i);
                if split == 0 {
                    split = line.len()
                }
            }
            let rest = line.split_off(split);
            rows.push(std::mem::replace(&mut line, rest));
            width = font.text_width(&line) as i32;
        }
        line.push(ch);
        width += advance;
    }
    if !line.is_empty() {
        rows.push(line)
    }
    rows
}

fn fill(out: &mut Vec<Shape>, rect: Rect, color: Color) {
    if rect[2] > 0 && rect[3] > 0 && color[3] > 0 {
        out.push(Shape::Fill(rect, color))
    }
}
fn panel(out: &mut Vec<Shape>, r: Rect, color: Color) {
    let [x, y, w, h] = r;
    fill(out, [x + 1, y + 1, w - 2, h - 2], color);
    for i in [x, x + w - 1] {
        fill(out, [i, y + 3, 1, h - 6], color)
    }
    for i in [y, y + h - 1] {
        fill(out, [x + 3, i, w - 6, 1], color)
    }
}
// Horizontal runs keep even diagonal symbols independent of fonts and art.
fn symbol(out: &mut Vec<Shape>, cx: i32, cy: i32, rows: &[u16], color: Color) {
    for (i, &bits) in rows.iter().enumerate() {
        let mut x = 0;
        while x < 13 {
            if bits & (1 << (12 - x)) == 0 {
                x += 1;
                continue;
            }
            let start = x;
            while x < 13 && bits & (1 << (12 - x)) != 0 {
                x += 1
            }
            fill(
                out,
                [cx - 6 + start, cy - 6 + i as i32, x - start, 1],
                color,
            );
        }
    }
}
fn icon(kind: Icon) -> &'static [u16] {
    match kind {
        Icon::Move => &[
            0x040, 0x0e0, 0x1f0, 0x3b8, 0x71c, 0xe0e, 0x1c07, 0xe0e, 0x71c, 0x3b8, 0x1f0, 0x0e0,
            0x040,
        ],
        Icon::Guard => &[
            0x040, 0x1f0, 0x7fc, 0xe0e, 0xc06, 0xc06, 0xc06, 0xc06, 0x60c, 0x71c, 0x3b8, 0x1f0,
            0x040,
        ],
        Icon::Rescue => &[
            0, 0x0e0, 0x0e0, 0x0e0, 0x0e0, 0x7fc, 0x7fc, 0x7fc, 0x0e0, 0x0e0, 0x0e0, 0x0e0, 0,
        ],
        Icon::Escort => &[
            0, 0, 0x1860, 0xc30, 0x618, 0x30c, 0x186, 0x30c, 0x618, 0xc30, 0x1860, 0, 0,
        ],
        Icon::Attack => &[
            0x040, 0x040, 0x1f0, 0x318, 0x60c, 0x4e4, 0x1ce7, 0x4e4, 0x60c, 0x318, 0x1f0, 0x040,
            0x040,
        ],
        Icon::Radio => &[
            0, 0, 0x404, 0x882, 0x1091, 0x1495, 0x14d5, 0x1495, 0x1091, 0x882, 0x404, 0x040, 0x040,
        ],
    }
}
fn arrow(out: &mut Vec<Shape>, cx: i32, cy: i32, dir: usize, color: Color) {
    let mut rows = [0u16; 13];
    for y in -6i32..=6 {
        for x in -6i32..=6 {
            let (a, b) = match dir / 2 {
                0 => (x, y),
                1 => (y, -x),
                2 => (-x, -y),
                _ => (-y, x),
            };
            let lit = if dir % 2 == 0 {
                (a >= -4 && a <= 5 && b.abs() <= 1)
                    || ((3..=6).contains(&(a + b.abs())) && b.abs() <= 5)
            } else {
                ((a - b).abs() <= 1 && a >= -4 && b >= -4 && a <= 4 && b <= 4)
                    || ((-3..=5).contains(&a) && (3..=5).contains(&b))
                    || ((-3..=5).contains(&b) && (3..=5).contains(&a))
            };
            if lit {
                rows[(y + 6) as usize] |= 1 << (6 - x);
            }
        }
    }
    symbol(out, cx, cy, &rows, color)
}

fn leader(
    out: &mut Vec<Shape>,
    r: Rect,
    [px, py]: Point,
    bubble: bool,
    accent: Color,
    ink: Color,
    phase: f32,
) {
    let [x, y, w, h] = r;
    let vertical = py <= y || py >= y + h;
    let (tx, ty) = if vertical {
        (
            px.clamp(x + 10, x + w - 10),
            if py <= y { y } else { y + h },
        )
    } else {
        (if px < x { x } else { x + w }, py.clamp(y + 7, y + h - 7))
    };
    let (dx, dy) = (px - tx, py - ty);
    let n = dx.abs().max(dy.abs()).max(1);
    let tip = if bubble { 2 } else { 6 };
    if n > 24 || !vertical || dx.abs() > 8 {
        for i in (1..n - tip).step_by(3) {
            let (a, b) = (tx + i * dx / n, ty + i * dy / n);
            fill(out, [a - 1, b - 1, 3, 3], opacity(ink, 0.7));
            fill(out, [a, b, 2, 2], opacity(accent, 0.85));
        }
    }
    if bubble && vertical {
        let sign = dy.signum();
        for i in 0..8 {
            let a = tx + dx.clamp(-10, 10) * i / 8;
            fill(out, [a - 7 + i, ty + (i - 1) * sign, 15 - i * 2, 1], accent);
            if i < 7 {
                fill(out, [a - 6 + i, ty + (i - 1) * sign, 13 - i * 2, 1], ink)
            }
        }
    } else if !bubble {
        let dir = ((dy as f32).atan2(dx as f32) * 4. / std::f32::consts::PI).round() as i32;
        let (a, b) = (px - 4 * dx / n, py - 4 * dy / n);
        arrow(out, a + 1, b + 1, dir.rem_euclid(8) as usize, ink);
        arrow(
            out,
            a,
            b,
            dir.rem_euclid(8) as usize,
            opacity(accent, 0.75 + 0.25 * phase),
        );
    }
    if n > 24 && bubble {
        fill(out, [px - 3, py - 3, 7, 7], ink);
        fill(out, [px - 2, py - 2, 5, 5], accent);
    }
}

struct Item<'a> {
    c: &'a Callout,
    owner: &'a str,
    object: u64,
    anchor: Point,
    age: u32,
}

// Keep the centre and roof of a labelled vehicle clear even when another
// speaker or waypoint crosses it. This is only a preference on a crowded HUD.
fn footprint(item: &Item<'_>) -> Rect {
    let [x, y] = item.anchor;
    if item.object == 0 {
        return [x - 4, y - 4, 8, 8];
    }
    let height = item.c.lift.min(56) + 9;
    let half = (height * 3 / 4).clamp(12, 38);
    [x - half, y - height, half * 2, height + 8]
}

// The HUD renders above the sidebar. Crop the few edge pixels of a tether
// or pointer when the subject is just crossing the tactical boundary.
fn clip_marks(shapes: &mut [Shape], [l, t, w, h]: Rect) {
    for shape in shapes {
        if let Shape::Fill(r, _) = shape {
            let [x, y, u, v] = *r;
            let (a, b) = (x.max(l), y.max(t));
            *r = [
                a,
                b,
                ((x + u).min(l + w) - a).max(0),
                ((y + v).min(t + h) - b).max(0),
            ];
        }
    }
}

fn layout(
    layer: &mut Layer,
    canvas: Rect,
    font: &BitFont,
    mut items: Vec<Item<'_>>,
    mut occupied: Vec<Rect>,
    observe: bool,
) {
    let glyph = (font.cell_height().ceil() as i32).clamp(12, 32);
    let line = glyph + 3;
    let measure = |s: &str| font.text_width(s) as i32;
    let mut cards = Vec::new();
    let mut preferred = occupied.clone();
    preferred.extend(
        items
            .iter()
            .filter(|i| contains(canvas, i.anchor))
            .map(footprint),
    );
    // Stable tie break is plugin and declaration order, independent of hash order.
    items.sort_by_key(|i| (i.c.kind != Kind::Bubble, !contains(canvas, i.anchor), i.age));
    for item in items {
        let Item {
            c,
            owner,
            object,
            anchor,
            age,
        } = item;
        let bubble = c.kind == Kind::Bubble;
        let limit = (canvas[2] / 2).clamp(160, 304);
        let rows = if bubble {
            lines(&c.text, limit, font)
        } else {
            vec![c.text.clone()]
        };
        let text = rows.iter().map(|s| measure(s)).max().unwrap_or(1);
        let speaker = bubble && !c.speaker.is_empty();
        let side = !contains(canvas, anchor);
        let [w, h] = if bubble {
            [
                text.max(measure(&c.speaker) + 34).max(88) + 26,
                line * (rows.len() as i32) + if speaker { line + 14 } else { 14 },
            ]
        } else {
            [text + if side { 58 } else { 36 }, glyph + 12]
        };
        let find = |taken: &[Rect]| place(canvas, anchor, [w, h], c.lift, c.edge, taken);
        let Some(pos) = find(&preferred).or_else(|| find(&occupied)) else {
            continue;
        };
        let [x, y, _, _] = pos.rect;
        let enter = ((age + 1) as f32 / 5.).min(1.);
        let exit = c.frames.map_or(1., |f| ((f - age) as f32 / 11.).min(1.));
        let alpha = if bubble { enter.min(exit) } else { 1. };
        let ink = opacity([7, 21, 30, 244], alpha);
        let accent = opacity(
            super::super::gameplay::color(&c.color, [108, 234, 220, 255]),
            alpha,
        );
        let white = opacity([242, 249, 251, 255], alpha);
        if !pos.edge {
            let phase = 0.5 + 0.5 * (age as f32 * 0.15).sin();
            leader(
                &mut layer.shapes,
                pos.rect,
                anchor,
                bubble,
                accent,
                ink,
                phase,
            );
        }
        preferred.push(pos.rect);
        occupied.push(pos.rect);
        if observe {
            layer.probe.push(serde_json::json!({
                "plugin":owner,"id":c.id,"kind":if bubble{"bubble"}else{"marker"},
                "object":object,"waypoint":c.waypoint,"point":anchor,"rect":pos.rect,
                "text":c.text,"speaker":c.speaker,
                "edge":pos.edge,"direction":pos.direction,"age":age,"lines":rows.len(),
            }));
        }
        panel(
            &mut cards,
            [x + 1, y + 2, w + 1, h + 1],
            opacity([0, 0, 0, 108], alpha),
        );
        panel(
            &mut cards,
            pos.rect,
            opacity(accent, if bubble { 0.85 } else { 0.77 }),
        );
        panel(&mut cards, [x + 1, y + 1, w - 2, h - 2], ink);
        if bubble {
            let mut at = y + 7;
            if speaker {
                for (i, n) in [5, 10, 14, 8, 4].into_iter().enumerate() {
                    fill(
                        &mut cards,
                        [x + 12 + i as i32 * 3, at + (line - n) / 2, 2, n],
                        accent,
                    );
                }
                cards.push(Shape::Text(
                    [x + 33, at, w - 43, line],
                    c.speaker.clone(),
                    accent,
                    false,
                ));
                at += line;
            }
            for s in rows {
                cards.push(Shape::Text([x + 13, at, w - 24, line], s, white, false));
                at += line;
            }
        } else {
            let left = pos.edge && matches!(pos.direction, 3..=5);
            let start = x + if left { 22 } else { 0 };
            if pos.edge {
                let cx = if left { x + 12 } else { x + w - 13 };
                arrow(&mut cards, cx, y + h / 2, pos.direction, accent);
                fill(
                    &mut cards,
                    [if left { x + 22 } else { x + w - 23 }, y + 6, 1, h - 12],
                    opacity(accent, 0.45),
                );
            }
            symbol(&mut cards, start + 14, y + h / 2, icon(c.icon), accent);
            cards.push(Shape::Text(
                [start + 26, y, text + 2, h],
                c.text.clone(),
                white,
                false,
            ));
        }
    }
    clip_marks(&mut layer.shapes, canvas);
    layer.shapes.extend(cards);
}

pub(in crate::app::ui_modules) fn build(
    hud: &Gameplay,
    view: &FieldView<'_>,
    font: &BitFont,
    observe: bool,
) -> Layer {
    let mut layer = Layer::default();
    let canvas = hud.canvas();
    let items: Vec<_> = hud
        .notes()
        .filter_map(|(owner, c, object, handle)| {
            let age = c.age(view.sim.session().binary_frame())?;
            let anchor = point(view, c, object)?;
            if !c.edge && !contains(canvas, anchor) {
                return None;
            }
            Some(Item {
                owner,
                c,
                object: handle,
                anchor,
                age,
            })
        })
        .take(24)
        .collect();
    if items.is_empty() {
        return layer;
    }
    let mut blocked: Vec<Rect> = Vec::new();
    for s in &hud.shapes {
        let r = match s {
            Shape::Text(r, ..) | Shape::Image(r, _) => r,
            Shape::Fill(r, c) if c[3] >= 100 && r[2] > 6 && r[3] > 6 => r,
            _ => continue,
        };
        let [x, y, w, h] = *r;
        if !blocked
            .iter()
            .any(|&[a, b, u, v]| x >= a && y >= b && x + w <= a + u && y + h <= b + v)
        {
            blocked.push(*r);
        }
    }
    layout(&mut layer, canvas, font, items, blocked, observe);
    layer
}

#[cfg(all(test, tests_app))]
mod tests {
    use super::*;

    #[test]
    fn callout_projection_tracks_scroll_and_zoom_without_scaling_the_card() {
        assert_eq!(project([225., 205.], [125., 105.], 1.), [100, 100]);
        assert_eq!(project([225., 205.], [75., 105.], 2.), [300, 200]);
        let canvas = [0, 0, 590, 560];
        let before = place(canvas, [100, 100], [130, 46], 12, false, &[]).unwrap();
        let after = place(canvas, [300, 200], [130, 46], 12, false, &[]).unwrap();
        assert_eq!(before.rect[2..], after.rect[2..]);
        assert_eq!(after.rect[0] - before.rect[0], 200);
    }
    #[test]
    fn callout_placement_respects_sidebar_hud_and_other_bubbles() {
        let canvas = [0, 0, 590, 560];
        let mut covered = vec![[10, 10, 248, 170], [380, 10, 195, 130], [0, 392, 590, 152]];
        for size in [[175, 54], [118, 28], [85, 28]] {
            let p = place(canvas, [295, 306], size, 8, true, &covered).unwrap();
            assert!(!p.edge && covered.iter().all(|&r| !overlaps(r, p.rect)));
            assert!(p.rect[0] >= 0 && p.rect[0] + size[0] <= 590);
            covered.push(p.rect);
        }
        assert!(place(canvas, [200, 700], [100, 38], 0, false, &[]).is_none());
        assert!(place(canvas, [32, 5], [600, 50], 0, true, &[]).is_none());
        assert!(place(canvas, [52, 69], [96, 20], 0, true, &[canvas]).is_none());
    }
    #[test]
    fn callout_edges_are_directional_and_can_share_one_border() {
        let canvas = [0, 0, 1028, 672];
        for (i, p) in [
            [1700, 336],
            [1150, 1040],
            [514, 800],
            [-400, 1300],
            [-50, 336],
            [-200, -350],
            [514, -25],
            [1300, -420],
        ]
        .into_iter()
        .enumerate()
        {
            let a = place(canvas, p, [130, 26], 0, true, &[]).unwrap();
            assert_eq!(a.direction, i);
            let b = place(canvas, p, [130, 26], 0, true, &[a.rect]).unwrap();
            assert!(a.edge && b.edge && !overlaps(a.rect, b.rect));
            for r in [a.rect, b.rect] {
                assert!(r[0] >= 10 && r[1] >= 10 && r[0] + r[2] <= 1018 && r[1] + r[3] <= 662);
            }
        }
    }
    #[test]
    fn callout_bottom_cue_stays_above_full_width_radio_and_inside_tactical_bounds() {
        let canvas = [0, 0, 590, 560];
        let radio = [0, 378, 590, 170];
        let below = place(canvas, [300, 810], [110, 29], 0, true, &[radio]).unwrap();
        assert!(below.edge && below.direction == 2 && !overlaps(below.rect, radio));
        assert!(below.rect[1] > canvas[3] / 2);
        let mut marks = vec![
            Shape::Fill([586, 557, 9, 10], [255; 4]),
            Shape::Fill([-2, -3, 5, 5], [255; 4]),
        ];
        clip_marks(&mut marks, canvas);
        assert!(matches!(marks[0], Shape::Fill([586, 557, 4, 3], _)));
        assert!(matches!(marks[1], Shape::Fill([0, 0, 3, 2], _)));
    }
    #[test]
    fn callouts_do_not_wrap_on_terminal_punctuation() {
        let font = crate::render::bit_font::tests::make_test_font(
            &[(b'x' as u16, 6), (b'!' as u16, 6)],
            4,
        );
        let width = font.text_width("xxxx") as i32;
        let data = lines("xxxx!xxx", width, &font);
        assert_eq!(data.concat(), "xxxx!xxx");
        assert!(data.len() > 1 && data.iter().all(|s| !s.starts_with('!')));
    }
}
