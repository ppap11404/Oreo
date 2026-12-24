//! Native comparisons for the timer lines, from `tools/superweapon_oracle.py`'s
//! sections `tactical_timers` and `timer_lines`.

use super::*;
/// The row's house `index`.
fn house(index: usize) -> InternedId {
    InternedId::from_index(100 + index as u32)
}

/// Phobos `[AudioVisual] TimerBlinkColorScheme=`: the named `[Colors]` entry
/// prints the blinking time; the key absent, or `none` (scheme -1), prints the
/// native third entry.
#[cfg(feature = "phobos")]
#[test]
fn timer_blink_color_scheme_selects_the_named_colors_entry() {
    let colors = "[Colors]\nGold=43,239,255\nGrey=0,0,131\nLightGrey=0,0,240\n";
    let blink_rgb_of = |audio_visual: &str| {
        let ini = crate::rules::ini_parser::IniFile::from_str(&format!("{colors}{audio_visual}"));
        let rules = crate::rules::ruleset::RuleSet::from_ini(&ini).expect("rules read");
        blink_rgb(&rules)
    };
    let white = crate::rules::color_scheme::hsv_to_rgb([0, 0, 240]);
    // `[Colors]` entry 2 is the native ColorScheme::Array[5].
    assert_eq!(blink_rgb_of(""), white);
    assert_eq!(
        blink_rgb_of("[AudioVisual]\nTimerBlinkColorScheme=none\n"),
        white
    );
    assert_eq!(
        blink_rgb_of("[AudioVisual]\nTimerBlinkColorScheme=Gold\n"),
        crate::rules::color_scheme::hsv_to_rgb([43, 239, 255])
    );
}

/// A new grant clears the blink (`+0x40`, Grant `0x006CB580`) but leaves its
/// deadline (`+0x48`).
#[test]
fn a_new_grant_clears_the_blink_but_not_its_deadline() {
    let mut blinks = TimerBlinks::default();
    let grant =
        |place| SuperTimerView::for_test(house(0), InternedId::from_index(1), 0, false, 900, place);
    let view = grant(4);
    assert!(TimerBlink::of(&mut blinks, &view).step(0, 5000));
    assert!(TimerBlink::of(&mut blinks, &view).step(0, 5999));
    let regranted = grant(7);
    let blink = TimerBlink::of(&mut blinks, &regranted);
    assert_eq!((blink.on, blink.deadline_ms), (false, 6000));
    assert!(!blink.step(0, 5999));
    assert!(blink.step(0, 6000));
}

fn dock_lines(count: usize) -> Vec<TimerLine> {
    (0..count)
        .map(|i| TimerLine {
            source: TimerSource::Super(SuperTimerView::for_test(
                house(i / 2),
                InternedId::from_index(i as u32),
                (i as i32 + 1) * 15,
                false,
                900,
                i as u32,
            )),
            seconds: i as i32 + 1,
        })
        .collect()
}

#[test]
fn small_timer_lists_keep_native_rows_and_no_control() {
    let mut lines = dock_lines(6);
    lines.insert(
        0,
        TimerLine {
            source: TimerSource::Scenario,
            seconds: 60,
        },
    );
    lines.push(TimerLine {
        source: TimerSource::Blackout(house(2)),
        seconds: 20,
    });
    let mut dock = TimerDock::default();
    let rows = dock.rows(&lines, Some(house(0)), [800, 600], 0, 12, true);
    assert_eq!(rows, (0..8).map(DockRow::Line).collect::<Vec<_>>());
    assert!(dock.toggle_rect().is_none());
    assert!(!dock.wheel(790, 590, -1.0));
}

/// With the option off, as by default, every line stacks as gamemd draws
/// it (`0x006D4941..0x006D4B25`), with no arrow.
#[test]
fn sixty_supers_with_the_option_off_stack_every_line() {
    let lines = dock_lines(60);
    let mut dock = TimerDock::default();
    let rows = dock.rows(&lines, Some(house(29)), [800, 600], 0, 12, false);
    assert_eq!(rows, (0..60).map(DockRow::Line).collect::<Vec<_>>());
    assert!(dock.toggle_rect().is_none());
}

#[test]
fn sixty_supers_fold_page_and_shrink_without_losing_local_or_mission_rows() {
    let mut lines = dock_lines(60);
    lines.insert(
        0,
        TimerLine {
            source: TimerSource::Scenario,
            seconds: 60,
        },
    );
    let mut dock = TimerDock::default();
    let rows = dock.rows(&lines, Some(house(29)), [800, 600], 0, 12, true);
    assert_eq!(
        rows,
        vec![
            DockRow::Line(0),
            DockRow::Line(4),
            DockRow::Line(3),
            DockRow::Line(2),
            DockRow::Line(1),
            DockRow::Line(60),
            DockRow::Line(59),
            DockRow::Toggle
        ]
    );
    let rect = dock.toggle_rect().unwrap();
    assert!(rect.y >= 0 && rect.y + rect.h <= 600);
    dock.toggle();
    let expanded = dock.rows(&lines, Some(house(29)), [800, 600], 0, 12, true);
    assert_eq!(expanded.len(), 12); // mission + arrow + two local + eight others
    assert_eq!(expanded[1], DockRow::Toggle);
    dock.scroll_rows
        .push(crate::ui::shell::geom::RectPx::new(700, 500, 97, 14));
    assert!(!dock.wheel(699, 505, -1.0));
    assert!(dock.wheel(750, 505, -1.0));
    let scrolled = dock.rows(&lines, Some(house(29)), [800, 600], 0, 12, true);
    assert!(!scrolled.contains(&DockRow::Line(1)));
    assert!(scrolled.contains(&DockRow::Line(9)));
    assert!(scrolled.contains(&DockRow::Line(59)) && scrolled.contains(&DockRow::Line(60)));
    dock.offset = usize::MAX;
    let end = dock.rows(&lines, Some(house(29)), [800, 600], 0, 12, true);
    assert!(end.contains(&DockRow::Line(58)));
    dock.rows(&lines[..7], Some(house(0)), [800, 600], 0, 12, true);
    assert!(!dock.expanded && dock.offset == 0 && dock.toggle_rect().is_none());
}

#[test]
fn compact_timers_stop_below_top_inset() {
    let lines = dock_lines(12);
    let mut dock = TimerDock::default();
    dock.toggle();
    // 600 px tall with a 502 px top inset leaves 98 px = 7 rows (14 px each),
    // minus 1 row for the toggle -> at most 6 timer rows + 1 toggle = 7 rows
    // instead of the usual 10 expanded rows.
    let rows = dock.rows(&lines, Some(house(0)), [800, 600], 502, 12, true);
    assert_eq!(rows.len(), 7);
    assert!(rows.contains(&DockRow::Toggle));
}

#[test]
fn touch_hud_rects_ignore_malformed_inputs_and_guide_timer_box() {
    use crate::app::presentation::state::TouchHudRects;

    let mut rects = TouchHudRects::default();
    // Missing/zero/non-finite external JSON values must not collapse the timer box.
    rects.set_safe(0.0, 0.0, 0.0, 0.0);
    rects.set_safe(f32::INFINITY, 0.0, 0.5, 0.5);
    rects.set_dock(true, -5.0, 0.0, 0.2, 0.1);
    rects.set_drawer(true, 0.5, 0.2, f32::NAN, 0.5);
    assert!(rects.is_empty());

    // Fallback bottom inset applies when no touch HUD rects are reported.
    assert_eq!(
        timer_view_box([0, 0, 1000, 600], [1000.0, 600.0], Some(rects), 52),
        ([1000, 548], 0)
    );

    // Safe area + bottom dock: align right edge to dock + RIGHT_MARGIN, bottom above dock.
    rects.set_safe(0.02, 0.03, 0.96, 0.94);
    rects.set_dock(true, 0.5, 0.9, 0.45, 0.07);
    assert_eq!(
        timer_view_box([0, 0, 1000, 600], [1000.0, 600.0], Some(rects), 0),
        ([950 + RIGHT_MARGIN, 534], 18)
    );

    // Top-docked row: timers sit in safe area's bottom right and stop below dock's bottom.
    rects.set_dock(true, 0.5, 0.1, 0.45, 0.07);
    assert_eq!(
        timer_view_box([0, 0, 1000, 600], [1000.0, 600.0], Some(rects), 0),
        ([980, 582], 108)
    );

    // Open drawer overrides dock/safe right and bottom, and drops top_inset.
    rects.set_drawer(true, 0.65, 0.2, 0.33, 0.7);
    assert_eq!(
        timer_view_box([0, 0, 1000, 600], [1000.0, 600.0], Some(rects), 0),
        ([644, 540], 0)
    );
    rects.set_drawer(false, 0.0, 0.0, 0.0, 0.0);
    assert!(rects.drawer().is_none());
    rects.clear();
    assert!(rects.is_empty());
}
