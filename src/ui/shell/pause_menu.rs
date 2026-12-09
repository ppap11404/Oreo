//! In-game menu (scenario state 1), original4F10E0 and callback4F11B0.
//! 4F10E1..4F1130 picks the template by GameMode: B5 (BEF9D0) for modes0/5,
//! FF (BFAB00) for WOL while Session+0x300 (set by MPlayer_Defeated4FC205 for
//! the local House) is clear, and BBA (C019C8) for every other mode. Top
//! buttons enrol in60B000 (B5609253, BBA609291, FF60954B); Resume686/675
//! uses60B350 (FF609A25). FF's group box, trackbars and statics take the
//! ordinary60B7A0 placement. App owns action dispatch.
//!
//! VERA shows the Game Controls directly in the ESC menu. The main sidebar
//! holds the keyboard and native match actions.

use vera20k_gui::{NodeKind, NodeSpec, Prop, Value};

use super::descriptor::DialogResourceId;
use super::geom::RectPx;
use super::in_game_shell::{self, InGameShellLayout};
use super::layout_data;
use crate::ui::shell::geom::ShellAlign;
use vera20k_gui::shell::trackbar::TrackbarRange;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum PauseMenuButton {
    GameControls,
    Load,
    Save,
    Delete,
    Abort,
    Resume,
    /// VERA relay control, independent of the native local Options dialog.
    SharedPause,
    /// Opens gamemd's in-game Keyboard dialog (A3).
    Keyboard,
    /// Local terrain inspection in an offline match.
    RevealTerrain,
}

impl PauseMenuButton {
    pub const NATIVE: [Self; 6] = [
        Self::GameControls,
        Self::Load,
        Self::Save,
        Self::Delete,
        Self::Abort,
        Self::Resume,
    ];
    pub const ALL: [Self; 9] = [
        Self::GameControls,
        Self::Load,
        Self::Save,
        Self::Delete,
        Self::Abort,
        Self::Resume,
        Self::SharedPause,
        Self::Keyboard,
        Self::RevealTerrain,
    ];
}

/// The RT_DIALOG4F10E0 begins for the running mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PauseMenuTemplate {
    /// B5: campaign and skirmish.
    #[default]
    Offline,
    /// BBA: LAN, and WOL once the local player is defeated.
    Network,
    /// FF: WOL with the Internet Game Controls sliders.
    Internet,
}

impl PauseMenuTemplate {
    /// `0x004F10E1..0x004F1130`: GameMode0/5 take B5; mode4 takes FF unless
    /// Session+0x300 is set, then BBA; every other mode takes BBA.
    pub const fn select(offline: bool, wol: bool, local_defeated: bool) -> Self {
        if offline {
            Self::Offline
        } else if wol && !local_defeated {
            Self::Internet
        } else {
            Self::Network
        }
    }

    pub const fn dialog(self) -> DialogResourceId {
        match self {
            Self::Offline => DialogResourceId(0xB5),
            Self::Network => DialogResourceId(0xBBA),
            Self::Internet => DialogResourceId(0xFF),
        }
    }

    /// Button `button`'s control id; VERA's own buttons take ids no template
    /// uses.
    pub fn id(self, button: PauseMenuButton) -> u16 {
        match button {
            PauseMenuButton::SharedPause => 0x7E60,
            PauseMenuButton::Keyboard => 0x7E61,
            PauseMenuButton::RevealTerrain => 0x7E62,
            button => self.control(button).map_or(0, |control| control.id),
        }
    }

    /// The button control `id` is.
    pub fn button(self, id: u16) -> Option<PauseMenuButton> {
        PauseMenuButton::ALL
            .into_iter()
            .find(|button| self.id(*button) == id)
    }

    /// The template's buttons in resource order of their sidebar rows, Resume
    /// last.
    pub const fn buttons(self) -> &'static [PauseMenuButton] {
        match self {
            Self::Offline => &PauseMenuButton::NATIVE,
            Self::Network | Self::Internet => &[
                PauseMenuButton::GameControls,
                PauseMenuButton::Abort,
                PauseMenuButton::Resume,
            ],
        }
    }

    /// The template's section in `shell_layout.ini`.
    const fn section(self) -> &'static str {
        match self {
            Self::Offline => "0xB5",
            Self::Network => "0xBBA",
            Self::Internet => "0xFF",
        }
    }

    pub fn control(self, button: PauseMenuButton) -> Option<&'static PauseMenuControl> {
        let table: &[PauseMenuControl] = match self {
            Self::Offline => &B5_BUTTONS,
            Self::Network => &BBA_BUTTONS,
            Self::Internet => &FF_BUTTONS,
        };
        let index = self.buttons().iter().position(|b| *b == button)?;
        Some(&table[index])
    }

    pub const fn title(self) -> PauseMenuControl {
        match self {
            Self::Offline | Self::Network => PauseMenuControl {
                id: TITLE,
                csf_key: "GUI:GameOptions",
                fallback: "Game Options",
                help: None,
            },
            Self::Internet => PauseMenuControl {
                id: TITLE,
                csf_key: "GUI:OptionsInternet",
                fallback: "Internet Options",
                help: None,
            },
        }
    }
}

/// One retained owner-draw state per button; eligibility is supplied by the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PauseMenuButtonState {
    pub pressed: bool,
    pub highlighted: bool,
    pub enabled: bool,
}

impl Default for PauseMenuButtonState {
    fn default() -> Self {
        Self {
            pressed: false,
            highlighted: false,
            enabled: true,
        }
    }
}

/// A template control: id, CSF caption (and its text while no string table
/// is loaded) and executed `0x006040B0` help key. The rects are
/// `shell_layout.ini`'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PauseMenuControl {
    pub id: u16,
    pub csf_key: &'static str,
    pub fallback: &'static str,
    pub help: Option<&'static str>,
}

impl PauseMenuControl {
    pub const fn caption(self) -> (&'static str, &'static str) {
        (self.csf_key, self.fallback)
    }
}

const fn button(
    id: u16,
    (csf_key, fallback): (&'static str, &'static str),
    help: &'static str,
) -> PauseMenuControl {
    PauseMenuControl {
        id,
        csf_key,
        fallback,
        help: Some(help),
    }
}

const GAME_CONTROLS: (&str, &str) = ("GUI:GameControls", "Game Controls");
const ABORT: (&str, &str) = ("GUI:AbortMission", "Abort Mission");
const RESUME: (&str, &str) = ("GUI:ResumeMission", "Resume Mission");

/// B5 in [`PauseMenuButton::NATIVE`] order.
const B5_BUTTONS: [PauseMenuControl; 6] = [
    button(0x521, GAME_CONTROLS, "STT:IGSingleOptButtonControls"),
    button(
        0x51e,
        ("GUI:LoadGame", "Load Game"),
        "STT:IGSingleOptButtonLoad",
    ),
    button(
        0x51f,
        ("GUI:SaveGame", "Save Game"),
        "STT:IGSingleOptButtonSave",
    ),
    button(
        0x520,
        ("GUI:DeleteGame", "Delete Game"),
        "STT:IGSingleOptButtonDelete",
    ),
    button(0x522, ABORT, "STT:IGSingleOptButtonAbort"),
    button(0x686, RESUME, "STT:IGSingleOptButtonBack"),
];

/// BBA (C019C8, five controls): Game Controls, Abort, Resume.
const BBA_BUTTONS: [PauseMenuControl; 3] = [
    button(0x521, GAME_CONTROLS, "STT:IGMultiOptButtonControls"),
    button(0x522, ABORT, "STT:IGMultiOptButtonAbort"),
    button(0x686, RESUME, "STT:IGMultiOptButtonResume"),
];

/// FF (BFAB00, twelve controls): Resume is control675, not686.
const FF_BUTTONS: [PauseMenuControl; 3] = [
    button(0x521, GAME_CONTROLS, "STT:OptionInternetGameControls"),
    button(0x522, ABORT, "STT:OptionInternetAbortMission"),
    button(0x675, RESUME, "STT:IGMultiOptButtonResume"),
];

/// The right-panel title static and the status line: every template has
/// both, each a node of its own ([`spec`]).
pub use super::in_game_shell::{FOOTER, TITLE};

pub const PAUSE_MENU_FOOTER: PauseMenuControl = PauseMenuControl {
    id: FOOTER,
    csf_key: "GUI:Blank",
    fallback: "",
    help: None,
};

/// FF's two `msctls_trackbar32` children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum InternetSlider {
    /// 0x3EF, GUI:Connection: position `3 - LatencyFudge`.
    Connection,
    /// 0x529, GUI:GameSpeed: position `6 - GameSpeed`.
    Speed,
}

impl InternetSlider {
    pub const ALL: [Self; 2] = [Self::Connection, Self::Speed];

    /// The trackbars 0x3EF and 0x529.
    pub const fn id(self) -> u16 {
        match self {
            Self::Connection => 0x3EF,
            Self::Speed => 0x529,
        }
    }

    pub fn from_id(id: u16) -> Option<Self> {
        Self::ALL.into_iter().find(|slider| slider.id() == id)
    }

    /// Init4F1720 sends `TBM_SETRANGE (1, MAKELONG(0, n))`: 0..3 and 0..6. It
    /// never sends `0x4AC`, so both keep the default value plaque.
    pub const fn range(self) -> TrackbarRange {
        match self {
            Self::Connection => TrackbarRange::new(0, 3, 1),
            Self::Speed => TrackbarRange::new(0, super::game_speed::MAX_POSITION, 1),
        }
    }

    /// Game Speed's plaque numbers are one-based. The session keeps using
    /// the original zero-based slider positions.
    pub(crate) const fn display_value(self, position: i32) -> i32 {
        position + self.display_offset()
    }

    pub(crate) const fn position_from_display(self, value: i32) -> i32 {
        value - self.display_offset()
    }

    pub(crate) const fn display_range(self) -> TrackbarRange {
        let range = self.range();
        TrackbarRange {
            min: self.display_value(range.min),
            max: self.display_value(range.max),
            ..range
        }
    }

    const fn display_offset(self) -> i32 {
        match self {
            Self::Connection => 0,
            Self::Speed => 1,
        }
    }

    pub const fn help(self) -> &'static str {
        match self {
            Self::Connection => "STT:OptionInternetLatency",
            Self::Speed => "STT:OptionInternetSpeedSlider",
        }
    }

    /// The left caption static (template id -1).
    pub const fn caption(self) -> (&'static str, &'static str) {
        match self {
            Self::Connection => ("GUI:Connection", "Connection"),
            Self::Speed => ("GUI:GameSpeed", "Game Speed"),
        }
    }

    /// The right static (0x672 / 0x671): the position's label from the
    /// tables at 0x00823FD4 and 0x00822730 (callback4F11D9..4F1250). Init's
    /// `TBM_SETRANGE` already notifies (61E609..61E6AF), so the template
    /// caption `GUI:Better` / `GUI:Faster` never shows.
    pub const fn value_caption(self, position: i32) -> (&'static str, &'static str) {
        match (self, position) {
            (Self::Connection, 0) => ("TXT_WORST_CONNECTION", "Worst"),
            (Self::Connection, 1) => ("TXT_POOR_CONNECTION", "Poor"),
            (Self::Connection, 2) => ("TXT_GOOD_CONNECTION", "Good"),
            (Self::Connection, _) => ("TXT_BEST_CONNECTION", "Best"),
            (Self::Speed, position) => ("", super::game_speed::level_caption(position)),
        }
    }
}

/// FF's ordinary children, each placed by60B7A0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InternetControlsLayout {
    /// The `BS_GROUPBOX` captioned GUI:InternetGameControls.
    pub group: RectPx,
    pub sliders: [RectPx; 2],
    pub captions: [RectPx; 2],
    pub values: [RectPx; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PauseMenuLayout {
    pub template: PauseMenuTemplate,
    buttons: [Option<RectPx>; 9],
    pub title: RectPx,
    pub footer: RectPx,
    pub internet: Option<InternetControlsLayout>,
}

impl PauseMenuLayout {
    pub fn button(&self, button: PauseMenuButton) -> Option<RectPx> {
        self.buttons[button as usize]
    }

    /// The template's buttons with their rectangles.
    pub fn buttons(&self) -> impl Iterator<Item = (PauseMenuButton, RectPx)> + '_ {
        self.template
            .buttons()
            .iter()
            .chain([
                &PauseMenuButton::SharedPause,
                &PauseMenuButton::Keyboard,
                &PauseMenuButton::RevealTerrain,
            ])
            .filter_map(|button| Some((*button, self.button(*button)?)))
    }

    /// Control `id`'s rect: a shown button, the title or the status line,
    /// or one of FF's trackbars, its group box and statics.
    pub fn rect(&self, id: u16) -> Option<RectPx> {
        if let Some(button) = self.template.button(id) {
            return self.button(button);
        }
        match id {
            TITLE => return Some(self.title),
            FOOTER => return Some(self.footer),
            _ => {}
        }
        let internet = self.internet?;
        let slot = |ids: [u16; 2]| ids.iter().position(|of| *of == id);
        if id == INTERNET_GROUP {
            Some(internet.group)
        } else if let Some(slider) = InternetSlider::from_id(id) {
            Some(internet.sliders[slider as usize])
        } else if let Some(index) = slot(INTERNET_CAPTIONS) {
            Some(internet.captions[index])
        } else {
            slot(INTERNET_VALUES).map(|index| internet.values[index])
        }
    }

    /// Insert the Keyboard row under Game Controls, followed by the
    /// optional offline terrain-view shortcut if the panel has room.
    pub fn add_shortcuts(&mut self, terrain_view: bool) {
        let (Some(controls), Some(resume)) = (
            self.button(PauseMenuButton::GameControls),
            self.button(PauseMenuButton::Resume),
        ) else {
            return;
        };
        let moved = |button: &PauseMenuButton| {
            !matches!(button, PauseMenuButton::GameControls | PauseMenuButton::Resume)
        };
        let below = self.template.buttons().iter().filter(|button| moved(button)).count()
            + usize::from(self.template != PauseMenuTemplate::Offline);
        let rows = usize::try_from((resume.y - controls.y) / controls.h.max(1)).unwrap_or(0);
        let free = rows.saturating_sub(1 + below);
        if free == 0 {
            return;
        }
        let reveal = terrain_view && self.template == PauseMenuTemplate::Offline && free > 1;
        let inserted = if reveal { 2 } else { 1 };
        for button in PauseMenuButton::ALL.iter().filter(|button| moved(button)) {
            if let Some(rect) = self.buttons[*button as usize].as_mut() {
                *rect = rect.translate(0, inserted * controls.h);
            }
        }
        self.buttons[PauseMenuButton::Keyboard as usize] = Some(controls.translate(0, controls.h));
        if reveal {
            self.buttons[PauseMenuButton::RevealTerrain as usize] =
                Some(controls.translate(0, 2 * controls.h));
        }
    }

    /// FF's group heads the Game Controls page, which VERA shows on the left of
    /// the screen that gamemd leaves to the group: up from its native 118 DLUs.
    pub fn raise_internet_group(&mut self) {
        if let Some(internet) = self.internet.as_mut() {
            let raise = |rect: RectPx| rect.translate(0, -INTERNET_GROUP_RAISE);
            internet.group = raise(internet.group);
            internet.sliders = internet.sliders.map(raise);
            internet.captions = internet.captions.map(raise);
            internet.values = internet.values.map(raise);
        }
    }

    /// Add one relay control in the row under Abort Mission, the last button
    /// of BBA and FF above Resume. No other button moves for it.
    pub fn enable_shared_pause(&mut self) {
        if self.template == PauseMenuTemplate::Offline {
            return;
        }
        let Some(abort) = self.button(PauseMenuButton::Abort) else {
            return;
        };
        // 60B000's rows are one button high.
        self.buttons[PauseMenuButton::SharedPause as usize] = Some(abort.translate(0, abort.h));
    }
}

/// The menu's buttons (every template's, with VERA's) and FF's trackbars
/// at `positions`, each with its status help (`0x006040B0`); `keyboard_help`
/// is VERA's Keyboard button's. Then the statics, which have no help so the
/// pointer passes them by: the title (`PANEL_TITLE`) and status line, and
/// FF's group box, the sliders' right-aligned captions and their value
/// statics, in [`InternetSlider`] order.
pub fn spec(template: PauseMenuTemplate, positions: [i32; 2], keyboard_help: &str) -> NodeSpec {
    let buttons = template
        .buttons()
        .iter()
        .chain([
            &PauseMenuButton::SharedPause,
            &PauseMenuButton::Keyboard,
            &PauseMenuButton::RevealTerrain,
        ])
        .map(|button| {
            let help = match button {
                PauseMenuButton::Keyboard => Some(keyboard_help),
                PauseMenuButton::RevealTerrain => Some("VERA:RevealTerrainHelp"),
                button => template.control(*button).and_then(|control| control.help),
            };
            NodeSpec::new(NodeKind::Button)
                .id(template.id(*button).into())
                .tooltip(help.unwrap_or_default())
        });
    let sliders = InternetSlider::ALL
        .into_iter()
        .filter(|_| template == PauseMenuTemplate::Internet)
        .map(|slider| {
            let range = slider.display_range();
            NodeSpec::new(NodeKind::Trackbar)
                .id(slider.id().into())
                .tooltip(slider.help())
                .with(Prop::Min, Value::Int(range.min))
                .with(Prop::Max, Value::Int(range.max))
                .with(Prop::Pos, Value::Int(slider.display_value(positions[slider as usize])))
        });
    let text = |id: u16, align: Option<ShellAlign>| {
        let node = NodeSpec::new(NodeKind::Text).id(id.into());
        match align {
            Some(align) => node.with(Prop::Align, Value::Int(i32::from(align.0))),
            None => node,
        }
    };
    let statics = in_game_shell::panel_statics();
    // The group's caption takes no alignment.
    let internet = (template == PauseMenuTemplate::Internet)
        .then(|| {
            [
                text(INTERNET_GROUP, None),
                text(INTERNET_CAPTIONS[0], Some(ShellAlign::H_RIGHT)),
                text(INTERNET_CAPTIONS[1], Some(ShellAlign::H_RIGHT)),
                text(INTERNET_VALUES[0], Some(ShellAlign::NONE)),
                text(INTERNET_VALUES[1], Some(ShellAlign::NONE)),
            ]
        })
        .into_iter()
        .flatten();
    NodeSpec::new(NodeKind::Dialog)
        .children(buttons)
        .children(sliders)
        .children(statics)
        .children(internet)
}

/// FF's group box and the sliders' left captions (template statics `0xFFFF`).
pub const INTERNET_GROUP: u16 = 0xFF02;
/// The group box's caption.
pub const INTERNET_GROUP_LABEL: (&str, &str) =
    ("GUI:InternetGameControls", "Internet Game Controls");
/// BBB's 0x52C caption, VERA's Keyboard button's.
pub const KEYBOARD_LABEL: (&str, &str) = ("GUI:Keyboard", "");
pub const INTERNET_CAPTIONS: [u16; 2] = [0xFF00, 0xFF01];
/// The sliders' value statics 0x672 and 0x671.
pub const INTERNET_VALUES: [u16; 2] = [0x672, 0x671];

/// 72 DLUs in pixels, a multiple of 8 so each rect keeps its authored size
/// ([`super::geom::dlu_rect`] is `y * 13 / 8`).
const INTERNET_GROUP_RAISE: i32 = 117;

/// Layout uses the same loaded-art geometry as the parent compositor. Control
/// rectangles are physical pixels; no battlefield camera applies.
pub fn pause_menu_layout(
    width: i32,
    height: i32,
    shell: InGameShellLayout,
    button_size: [i32; 2],
    template: PauseMenuTemplate,
) -> PauseMenuLayout {
    let rects = layout_data::in_game(template.section(), &shell, width, height, button_size);
    let mut buttons = [None; 9];
    for button in template.buttons() {
        buttons[*button as usize] = rects.get(template.id(*button));
    }
    let rect = |id| rects.get(id).unwrap_or_default();
    let internet = (template == PauseMenuTemplate::Internet).then(|| InternetControlsLayout {
        group: rect(INTERNET_GROUP),
        sliders: InternetSlider::ALL.map(|slider| rect(slider.id())),
        captions: INTERNET_CAPTIONS.map(rect),
        values: INTERNET_VALUES.map(rect),
    });
    PauseMenuLayout {
        template,
        buttons,
        title: in_game_shell::right_panel_title_rect(width),
        footer: in_game_shell::status_line_rect(height),
        internet,
    }
}

#[cfg(all(test, tests_ui))]
mod tests {
    use super::*;
    use crate::ui::shell::in_game_shell::InGameShellSizes;

    fn geometry() -> serde_json::Value {
        serde_json::from_str(crate::test_fixture::text(
            "tools/storage_oracle/in_game_shell_geometry.json",
        ))
        .unwrap()
    }

    fn shell_for(fixture: &serde_json::Value, case: &serde_json::Value) -> InGameShellLayout {
        let width = case["width"].as_i64().unwrap() as i32;
        let height = case["height"].as_i64().unwrap() as i32;
        let assets = &fixture["assets"][case["theme"].as_str().unwrap()];
        let size = |address: &str| {
            [
                assets[address]["width"].as_i64().unwrap() as i32,
                assets[address]["height"].as_i64().unwrap() as i32,
            ]
        };
        InGameShellLayout::new(
            width,
            height,
            InGameShellSizes {
                background_small: size("00b0fad4"),
                background_medium: size("00b0fac8"),
                background_large: size("00b0fa50"),
                credits: size("00b0fb08"),
                top: size("00b0f9e0"),
                radar: size("00b0fa68"),
                side1: size("00b0fa70"),
                side2: size("00b0fafc"),
                side3: size("00b0fa8c"),
                addon: size("00b0fa48"),
                bottom_spacer: size("00b0fa3c"),
                left_cap: size("00b0fa90"),
                button_background: size("00b0faa8"),
                right_cap: size("00b0fabc"),
            },
        )
        .unwrap()
    }

    #[test]
    fn pause_rows_and_resume_follow_native_shell_geometry_at_each_stock_resolution() {
        let fixture = geometry();
        for case in fixture["cases"].as_array().unwrap() {
            let width = case["width"].as_i64().unwrap() as i32;
            let height = case["height"].as_i64().unwrap() as i32;
            let shell = shell_for(&fixture, case);
            let native_side3_y = case["rects"]["00b0fc4c"][1].as_i64().unwrap() as i32;
            let resume = RectPx::new(width - 147, native_side3_y - 25, 125, 25);
            let row = |row: i32| RectPx::new(width - 147, 227 + row * 25, 125, 25);

            let b5 = pause_menu_layout(width, height, shell, [125, 25], PauseMenuTemplate::Offline);
            for (index, button) in PauseMenuButton::ALL[..5].iter().enumerate() {
                assert_eq!(b5.button(*button), Some(row(index as i32)));
            }
            assert_eq!(b5.button(PauseMenuButton::Resume), Some(resume));
            assert_eq!(b5.title, RectPx::new(width - 165, 2, 162, 16));
            assert_eq!(b5.footer, RectPx::new(10, height - 21, 455, 20));
            assert!(b5.internet.is_none());
            let mut offline = b5;
            offline.enable_shared_pause();
            assert_eq!(offline, b5);

            // BBA (425,122)/(425,149) and FF (424,128)/(424,154) both land on
            // the first two60B000 rows; Load/Save/Delete are absent.
            for template in [PauseMenuTemplate::Network, PauseMenuTemplate::Internet] {
                let layout = pause_menu_layout(width, height, shell, [125, 25], template);
                assert_eq!(layout.button(PauseMenuButton::GameControls), Some(row(0)));
                assert_eq!(layout.button(PauseMenuButton::Abort), Some(row(1)));
                assert_eq!(layout.button(PauseMenuButton::Resume), Some(resume));
                let mut shared = layout;
                shared.enable_shared_pause();
                assert_eq!(shared.button(PauseMenuButton::SharedPause), Some(row(2)));
                assert_eq!(shared.button(PauseMenuButton::Resume), Some(resume));
                for absent in [
                    PauseMenuButton::Load,
                    PauseMenuButton::Save,
                    PauseMenuButton::Delete,
                ] {
                    assert_eq!(layout.button(absent), None);
                }
                assert_eq!(layout.title, b5.title);
                assert_eq!(layout.footer, b5.footer);
                assert_eq!(
                    layout.internet.is_some(),
                    template == PauseMenuTemplate::Internet
                );
            }
        }
    }

    #[test]
    fn keyboard_follows_game_controls_and_native_buttons_stay_in_order() {
        use PauseMenuButton::*;
        let fixture = geometry();
        for case in fixture["cases"].as_array().unwrap() {
            let width = case["width"].as_i64().unwrap() as i32;
            let height = case["height"].as_i64().unwrap() as i32;
            let shell = shell_for(&fixture, case);
            let row = |at| RectPx::new(width - 147, 227 + at * 25, 125, 25);
            let menu = |template| pause_menu_layout(width, height, shell, [125, 25], template);

            let native = menu(PauseMenuTemplate::Offline);
            let mut offline = native;
            offline.add_shortcuts(false);
            assert_eq!(offline.button(GameControls), Some(row(0)));
            assert_eq!(offline.button(Keyboard), Some(row(1)));
            for (button, at) in [(Load, 2), (Save, 3), (Delete, 4), (Abort, 5)] {
                assert_eq!(offline.button(button), Some(row(at)), "{button:?}");
            }
            assert_eq!(offline.button(Resume), native.button(Resume));
            let mut reveal = native;
            reveal.add_shortcuts(true);
            assert_eq!(reveal.button(Keyboard), Some(row(1)));
            assert_eq!(reveal.button(RevealTerrain), Some(row(2)));
            assert_eq!(reveal.button(Load), Some(row(3)));

            for template in [PauseMenuTemplate::Network, PauseMenuTemplate::Internet] {
                let mut keyboard_first = menu(template);
                keyboard_first.add_shortcuts(false);
                keyboard_first.enable_shared_pause();
                let mut relay_first = menu(template);
                relay_first.enable_shared_pause();
                relay_first.add_shortcuts(false);
                assert_eq!(keyboard_first, relay_first);
                assert_eq!(keyboard_first.button(Keyboard), Some(row(1)));
                assert_eq!(keyboard_first.button(Abort), Some(row(2)));
                assert_eq!(keyboard_first.button(SharedPause), Some(row(3)));
                assert!(row(4).y <= keyboard_first.button(Resume).unwrap().y);
            }
        }
    }

    #[test]
    fn template_follows_game_mode_and_local_defeat() {
        use PauseMenuTemplate::*;
        assert_eq!(PauseMenuTemplate::select(true, false, false), Offline);
        assert_eq!(PauseMenuTemplate::select(true, false, true), Offline);
        assert_eq!(PauseMenuTemplate::select(false, false, false), Network);
        assert_eq!(PauseMenuTemplate::select(false, true, false), Internet);
        assert_eq!(PauseMenuTemplate::select(false, true, true), Network);
        assert_eq!(Internet.control(PauseMenuButton::Resume).unwrap().id, 0x675);
        assert_eq!(Network.control(PauseMenuButton::Resume).unwrap().id, 0x686);
        assert_eq!(Internet.title().csf_key, "GUI:OptionsInternet");
        assert!(Network.control(PauseMenuButton::Save).is_none());
    }

    /// Resource controls, help keys and ordinary-child placements of BBA and
    /// FF, from tools/storage_oracle/pause_menu_layout.json.
    #[test]
    fn network_templates_match_the_retail_resources_and_native_placements() {
        let fixture: serde_json::Value = serde_json::from_str(crate::test_fixture::text(
            "tools/storage_oracle/pause_menu_layout.json",
        ))
        .unwrap();
        for (template, dialog) in [
            (PauseMenuTemplate::Network, 0xBBA),
            (PauseMenuTemplate::Internet, 0xFF),
        ] {
            let controls = fixture["dialogs"][format!("{dialog:#x}")]["controls"]
                .as_array()
                .unwrap();
            let find = |id: u16| {
                controls
                    .iter()
                    .find(|c| c["control_id"] == u64::from(id))
                    .unwrap_or_else(|| panic!("{dialog:#x} has {id:#x}"))
            };
            for button in template.buttons() {
                let control = template.control(*button).unwrap();
                let native = find(control.id);
                assert_eq!(native["caption"], control.csf_key, "{dialog:#x}");
                assert_eq!(native["help"].as_str(), control.help, "{dialog:#x}");
                let r = layout_data::entry_of(template.section(), control.id)
                    .unwrap()
                    .rect;
                assert_eq!(native["dlu_rect"], serde_json::json!([r.x, r.y, r.w, r.h]));
            }
            assert_eq!(find(0x694)["caption"], template.title().csf_key);
            // Every control is a button, a title/footer static or FF's
            // Internet Game Controls group.
            let expected = if template == PauseMenuTemplate::Internet {
                12
            } else {
                5
            };
            assert_eq!(controls.len(), expected);
        }
        let ff = &fixture["dialogs"]["0xff"];
        for slider in InternetSlider::ALL {
            let id = match slider {
                InternetSlider::Connection => 0x3EF,
                InternetSlider::Speed => 0x529,
            };
            let native = ff["controls"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["control_id"] == id)
                .unwrap();
            assert_eq!(native["help"].as_str(), Some(slider.help()));
        }
        for case in ff["cases"].as_array().unwrap() {
            let width = case["width"].as_i64().unwrap() as i32;
            let height = case["height"].as_i64().unwrap() as i32;
            let native: Vec<i32> = case["rect"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap() as i32)
                .collect();
            let native = RectPx::new(native[0], native[1], native[2], native[3]);
            let shell = shell_for(&geometry(), &geometry()["cases"][0]);
            let layout =
                pause_menu_layout(width, height, shell, [125, 25], PauseMenuTemplate::Internet)
                    .internet
                    .unwrap();
            let dlu: Vec<i32> = case["dlu_rect"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap() as i32)
                .collect();
            let ours = match (case["control_id"].as_u64().unwrap(), dlu[0], dlu[1]) {
                (0x3EF, ..) => layout.sliders[0],
                (0x529, ..) => layout.sliders[1],
                (0x672, ..) => layout.values[0],
                (0x671, ..) => layout.values[1],
                (0xFFFF, 58, _) => layout.group,
                (0xFFFF, 61, 136) => layout.captions[0],
                (0xFFFF, 61, 158) => layout.captions[1],
                _ => continue,
            };
            assert_eq!(ours, native, "{case}");
        }
    }
}
