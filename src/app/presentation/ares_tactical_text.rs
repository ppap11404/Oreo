//! VERA's render FPS and Ares 3.0's lines at the bottom left of the battlefield.
//!
//! Ares:
//! TacticalClass_Draw_TheDarkSideOfTheMoon (Ares.dll `1006BE80`, hook
//! `0x006D4B25`, `Misc/Surfaces.cpp`), which runs after
//! `TacticalClass::Draw`'s timer lines and before its outcome banner
//! (`0x006D4E20`). From the bottom up: the stability warning, which 3.0
//! never has (`Ares::GetStabilityWarning`, `10003650`, returns null), the
//! string table's `TXT_RELEASE_NOTE` in red, and, while the FPSCounter
//! command has it on, the frame counter in white.
//!
//! Each line (DrawText, `1006BAB0`) is measured by ComputeTextRect
//! (`0x004A59E0`) with no margins, filled black at x = 0 and printed there
//! (Simple_Text_Print_Wide, flags `0x16`). The first line ends 32 pixels
//! above the Composite surface's bottom: that surface is as tall as the
//! screen and the bottom strip below the battlefield is 32 pixels
//! (Change_Video_Mode `0x00560ED2`), so it ends on the battlefield's bottom
//! edge, and each further line stacks on the one below. The colours are the
//! surface's packed red and white.
//!
//! ## Dependency rules
//! - Part of the app layer — may depend on everything.

use crate::rules::capability::Capability as Policy;
use crate::app::frontend::state::FrontendState;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::options_profile::RetailOptionsProfile;
use crate::app::renderer_state::RendererState;
use crate::app::state::PlatformState;
use crate::app::strings::Strings;
use crate::render::batch::SpriteInstance;
use crate::rules::ruleset::RuleSet;
use crate::ui::game_screen::GameScreen;

/// The release note's label (the CSFText at Ares.dll `100C2160`, label
/// `100A8C48`). Ares' own `ares.csf` holds it empty; a mod's string table
/// fills it.
const RELEASE_NOTE_LABEL: &str = "TXT_RELEASE_NOTE";
const RED: [u8; 3] = [255, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];
const FPS_MARGIN: i32 = 8;
const FPS_PADDING_X: i32 = 5;
const FPS_PADDING_Y: i32 = 3;

/// One line's text, colour, and where it prints in the battlefield's pixels:
/// its top left and the black box behind it (`x, y, width, height`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlacedLine {
    pub(crate) text: String,
    pub(crate) rgb: [u8; 3],
    pub(crate) at: [i32; 2],
    pub(crate) fill: [i32; 4],
}

/// `FPSCounterCommandClass::Execute` (Ares.dll `100022F0`) flips the
/// counter. The command exists only in a game Ares plays.
pub(crate) fn execute_fps_counter(
    match_state: &mut MatchState,
    rules_source: crate::app::shell_rules::RulesSource,
    shell_rules: &crate::app::shell_rules::ShellRules,
) {
    if crate::app::shell_rules::active_rules(rules_source, shell_rules, &match_state.sim_runtime)
        .is_some_and(|rules| rules.allows(Policy::GameplayUiFpsCounter))
    {
        let presentation = &mut match_state.match_presentation;
        presentation.ares_fps_counter = !presentation.ares_fps_counter;
    }
}

/// The counter's line: `FPS: %-4u Avg: %.2lf` (`100A8C5C`) with gamemd's
/// published frame rate (ABCD44) and its average.
pub(crate) fn fps_text(frame_rate: u32, average: f64) -> String {
    format!("FPS: {frame_rate:<4} Avg: {average:.2}")
}

/// The lines from the bottom up in battlefield pixels. `measure` gives
/// the width and height of each line as in ComputeTextRect. The
/// release note shows when the string table gives it text: Ares
/// draws whatever its lookup returns, and `ares.csf`, which every Ares
/// install loads, holds the label, so a game that lacks it reads as Ares'
/// own empty note rather than as a missing label.
pub(crate) fn place_lines(
    release_note: Option<&str>,
    fps: Option<String>,
    rendered_fps: Option<f32>,
    view_size: (u32, u32),
    measure: impl Fn(&str) -> [i32; 2],
) -> Vec<PlacedLine> {
    let note = release_note
        .filter(|note| !note.is_empty())
        .map(|note| (note.to_owned(), RED));
    let fps = fps.map(|text| (text, WHITE));
    let mut bottom = view_size.1 as i32;
    let mut lines: Vec<_> = note.into_iter()
        .chain(fps)
        .map(|(text, rgb)| {
            let [width, height] = measure(&text);
            let y = bottom - height;
            bottom = y;
            PlacedLine {
                text,
                rgb,
                at: [0, y],
                fill: [0, y, width, height],
            }
        })
        .collect();
    if let Some(rendered_fps) = rendered_fps {
        let text = if rendered_fps > 0.0 {
            format!("{rendered_fps:.0} FPS")
        } else {
            "-- FPS".to_owned()
        };
        let [text_width, text_height] = measure(&text);
        let width = text_width + 2 * FPS_PADDING_X;
        let height = text_height + 2 * FPS_PADDING_Y;
        let y = bottom - FPS_MARGIN - height;
        if y >= 0 && FPS_MARGIN + width <= view_size.0 as i32 {
            lines.push(PlacedLine {
                text,
                rgb: WHITE,
                at: [FPS_MARGIN + FPS_PADDING_X, y + FPS_PADDING_Y],
                fill: [FPS_MARGIN, y, width, height],
            });
        }
    }
    lines
}

/// The bottom-left fill boxes and text instances in the in-game view.
pub(crate) fn build_instances(
    platform: &PlatformState,
    renderer: &RendererState,
    frontend: &FrontendState,
    match_state: &MatchState,
    rules: Option<&RuleSet>,
    strings: &Strings,
    settings: &RetailOptionsProfile,
) -> (Vec<SpriteInstance>, Vec<SpriteInstance>) {
    let capturing = platform.capture.running();
    if frontend.screen != GameScreen::InGame || (capturing && platform.capture.map_picture())
    {
        return (Vec::new(), Vec::new());
    }
    let presentation = &match_state.match_presentation;
    let ares = rules.is_some_and(|rules| rules.allows(Policy::GameplayUiFpsCounter));
    let fps = (ares && presentation.ares_fps_counter).then(|| {
        let detail = presentation.detail.borrow();
        fps_text(detail.frame_rate(), detail.average_frame_rate())
    });
    let release_note = strings
        .table()
        .filter(|_| ares)
        .and_then(|csf| csf.get(RELEASE_NOTE_LABEL));
    // Diagnostic captures use a controlled clock and keep their pixels reproducible.
    let rendered_fps = (!capturing && match_state.map_basic.show_fps == Some(true))
        .then(|| match_state.network_quality.battlefield_fps());
    let font = &renderer.bit_font;
    let view_size = crate::app::input::camera::tactical_viewport_size(
        platform,
        renderer,
        &frontend.screen,
        &match_state.match_presentation,
        settings,
    );
    let lines = place_lines(release_note, fps, rendered_fps, view_size, |text| {
        let [_, _, width, height] = font.compute_text_rect(text, [0, 0], 0, [0, 0]);
        [width, height]
    });
    // Screen-space lanes add back the world camera the UI shader subtracts,
    // and the battlefield's corner: the lines are in the view's own pixels.
    let camera = crate::app::input::camera::battlefield_lane_camera(
        platform,
        renderer,
        &frontend.screen,
        match_state,
        settings,
    );
    let mut fills = Vec::with_capacity(lines.len());
    let mut texts = Vec::new();
    for line in &lines {
        let [x, y, w, h] = line.fill;
        fills.push(SpriteInstance {
            position: [x as f32 + camera[0], y as f32 + camera[1]],
            size: [w as f32, h as f32],
            uv_origin: [0.0, 0.0],
            uv_size: [1.0, 1.0],
            tint: [0.0; 3],
            alpha: 1.0,
            ..Default::default()
        });
        texts.extend(font.build_text(
            &line.text,
            line.at[0] as f32,
            line.at[1] as f32,
            1.0,
            0.0,
            line.rgb.map(|channel| f32::from(channel) / 255.0),
            camera,
        ));
    }
    (fills, texts)
}

#[cfg(all(test, tests_app_presentation))]
#[path = "ares_tactical_text_tests.rs"]
mod tests;
