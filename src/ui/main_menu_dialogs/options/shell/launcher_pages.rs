use super::*;
use crate::ui::main_menu_dialogs::options::{HAS_AUDIO_OUTPUT, HAS_HD_MAP_PREVIEWS};
use crate::ui::shell::geom::{SDBTNANM_CELL_H, SDBTNANM_CELL_W_NARROW};
use LauncherCheckboxId as Check;
use LauncherComboId as Combo;
use LauncherTrackbarId as Slider;

pub(super) fn controls(
    category: Category,
    panel: &menu_page::MenuPageLayout,
    wide: Option<&WideColumns>,
    px: impl Fn(RectPx) -> RectPx,
) -> Option<Vec<(Control, RectPx)>> {
    use LauncherButton::{Category as Link, Exit};
    use LauncherParentResult::{Back, Keyboard, Mods};

    let mut controls = Vec::new();
    let x = 134;
    let right = 344;
    let back = panel.button_rect(MAIN_MENU_BUTTON)?;
    let mut column = |id, button| {
        if let Some(rect) = panel.button_rect(id) {
            controls.push((Control::Button(button), rect));
        }
    };
    match category {
        Category::LauncherMain => {
            column(KEYBOARD_BUTTON, Exit(Keyboard));
            column(CATEGORY_BUTTONS[0], Link(Category::Enhancements));
            column(CATEGORY_BUTTONS[1], Link(Category::Experimental));
            column(CATEGORY_BUTTONS[2], Link(Category::Extensions));
            if HAS_MODS {
                let rail = panel.right_panel;
                let rect =
                    rail.row_cell(rail.tile_count - 2, SDBTNANM_CELL_W_NARROW, SDBTNANM_CELL_H);
                controls.push((Control::Button(Exit(Mods)), rect));
            }
            controls.push((Control::Button(Exit(Back)), back));
        }
        Category::Enhancements | Category::Experimental | Category::Extensions => {
            controls.push((Control::Button(Link(Category::LauncherMain)), back));
        }
        _ => return None,
    }
    let mut row = |control, rect| controls.push((control, px(rect)));
    if let (Category::LauncherMain, Some(columns)) = (category, wide) {
        columns.main(&mut row);
        return Some(controls);
    }
    match category {
        Category::LauncherMain => {
            let x = 137;
            let right = 352;
            section(&mut row, Category::Gameplay, 46);
            check(&mut row, Check::BuildingProductionQueue, x, 74);
            slider(&mut row, Slider::Difficulty, right, 70, 181);

            section(&mut row, Category::Interface, 156);
            check(&mut row, Check::Tooltips, x, 188);
            check(&mut row, Check::TargetLines, x, 212);
            check(&mut row, Check::ShowHidden, x, 236);
            check(&mut row, Check::LockCursor, x, 260);
            slider(&mut row, Slider::Scroll, right, 189, 181);

            section(&mut row, Category::Audio, 315);
            // Leave room for the output device above the volumes.
            let volumes_y = if HAS_AUDIO_OUTPUT {
                combo(&mut row, Combo::AudioOutput, x, 343);
                407
            } else {
                349
            };
            for (index, id) in [Slider::Score, Slider::Sound, Slider::Voice]
                .into_iter()
                .enumerate()
            {
                let setting = Setting::Slider(id);
                let x = 126 + index as i32 * 144;
                row(
                    Control::Label(PageLabel::Caption(setting)),
                    RectPx::new(x, volumes_y, 129, 17),
                );
                row(
                    Control::Setting(setting),
                    RectPx::new(x, volumes_y + 22, 129, 22),
                );
            }
        }
        Category::Enhancements => {
            heading(&mut row, "VERA:EnhancementsHeading", 46);
            for (id, xp, y) in [
                (Combo::Language, x, 70),
            ] {
                combo(&mut row, id, xp, y);
            }
            let width = 181;
            slider(&mut row, Slider::SidebarSize, x, 129, 181);
            slider(&mut row, Slider::HouseColorStrength, right, 129, width);
            for (index, id) in [Check::RightClickOrders, Check::MinimapBeacons, Check::MouseWheelZoom]
                .into_iter()
                .enumerate()
            {
                check(&mut row, id, x, 200 + index as i32 * 24);
            }
        }
        Category::Experimental => {
            // Enhancements' heading place, with its rows 28 pixels under it.
            heading(&mut row, "VERA:ExperimentalHeading", 46);
            let top = 74;
            #[cfg(target_os = "android")]
            check(&mut row, Check::Ra2Mode, x, top + 48);
            if HAS_HD_MAP_PREVIEWS {
                check(&mut row, Check::HdMapPreviews, right, top);
            }
        }
        Category::Extensions => {
            let upper = 50;
            let lower = 204;
            for (heading, id, column, y) in [
                ("VERA:KratosSetting", Combo::Kratos, right, upper),
                ("VERA:NPatchSetting", Combo::Npatch, x, upper),
                ("VERA:PhobosSetting", Combo::Phobos, x, lower),
            ] {
                row(
                    Control::Label(PageLabel::Localized(heading)),
                    RectPx::new(column, y, OPTIONS_COMBO_W, 17),
                );
                row(
                    Control::Setting(Setting::List(id)),
                    RectPx::new(column, y + 28, OPTIONS_COMBO_W, COMBO_FACE_H),
                );
            }
            row(
                Control::Label(PageLabel::Localized("VERA:ExtensionsVeraHeading")),
                RectPx::new(right, lower, OPTIONS_COMBO_W, 17),
            );
            let vera_checks = [
                Check::CustomEndGameBanner,
                Check::CustomEndGameScore,
                Check::CustomEndGameMovie,
                Check::OriginalAi,
                #[cfg(target_os = "android")]
                Check::TouchControls,
            ];
            for (i, id) in vera_checks.into_iter().enumerate() {
                check_with_width(
                    &mut row,
                    id,
                    right - 7,
                    lower + 28 + i as i32 * 24,
                    OPTIONS_COMBO_W,
                );
            }
            // VERA's HD art switch (`render::hd_switch`).
            combo(
                &mut row,
                Combo::HdLook,
                right,
                lower + 34 + vera_checks.len() as i32 * 24,
            );
        }
        _ => unreachable!(),
    }
    Some(controls)
}

/// The x of the wide main page's three columns, in the shell's 800x600
/// pixels: Gameplay, Interface and Audio.
pub(super) struct WideColumns([i32; 3]);

/// A column holds a box's caption; its sliders and lists keep their authored
/// sizes, which their frame art is made for.
pub(super) const WIDE_COLUMN_W: i32 = 240;
const WIDE_GAP_MIN: i32 = 20;
const WIDE_GAP_MAX: i32 = 52;
const WIDE_MARGIN: i32 = 12;
const WIDE_TOP: i32 = 48;
/// From a section's heading to its first row, and between its rows: one for
/// a slider or a list with its caption over it, one for a box.
const WIDE_HEADING_H: i32 = 34;
const WIDE_ROW_H: i32 = 56;
const WIDE_BOX_H: i32 = 27;
/// Room between a section's last slider or list and its first box, and
/// between two sections.
const WIDE_BOX_GAP: i32 = 6;

impl WideColumns {
    /// The columns centred in the space left of the docked right panel, which
    /// starts `spare` pixels left of the authored page. None where they do
    /// not fit, below about 16:10.
    pub(super) fn new(spare: i32) -> Option<Self> {
        let content = spare + 800 - crate::ui::shell::geom::RIGHT_PANEL_WIDTH;
        let room = content - 3 * WIDE_COLUMN_W - 2 * WIDE_MARGIN;
        if room < 2 * WIDE_GAP_MIN {
            return None;
        }
        let step = WIDE_COLUMN_W + (room / 2).min(WIDE_GAP_MAX);
        let left = (content - 2 * step - WIDE_COLUMN_W) / 2 - spare;
        Some(Self([0, 1, 2].map(|column| left + column * step)))
    }

    /// The main page's controls, each once, as the 4:3 page has them.
    fn main(&self, row: &mut impl FnMut(Control, RectPx)) {
        let [game, interface, audio] = self.0;
        let y = wide_heading(row, Category::Gameplay, game, WIDE_TOP);
        slider(row, Slider::Difficulty, game, y, 181);
        wide_boxes(
            row,
            [Check::BuildingProductionQueue],
            game,
            y + WIDE_ROW_H,
        );

        let y = wide_heading(row, Category::Interface, interface, WIDE_TOP);
        slider(row, Slider::Scroll, interface, y, 181);
        wide_boxes(
            row,
            [Check::Tooltips, Check::TargetLines, Check::ShowHidden, Check::LockCursor],
            interface,
            y + WIDE_ROW_H,
        );

        let mut y = wide_heading(row, Category::Audio, audio, WIDE_TOP);
        if HAS_AUDIO_OUTPUT {
            combo(row, Combo::AudioOutput, audio, y);
            y += WIDE_ROW_H;
        }
        for id in [Slider::Score, Slider::Sound, Slider::Voice] {
            slider(row, id, audio, y, 181);
            y += WIDE_ROW_H;
        }
    }
}

/// `category`'s heading over a column at `x`; where its first row starts.
fn wide_heading(row: &mut impl FnMut(Control, RectPx), category: Category, x: i32, y: i32) -> i32 {
    row(
        Control::Label(PageLabel::Section(category)),
        RectPx::new(x, y, WIDE_COLUMN_W, 17),
    );
    y + WIDE_HEADING_H
}

/// `boxes` down a column at `x`, clear of the row above; where they end.
fn wide_boxes(
    row: &mut impl FnMut(Control, RectPx),
    boxes: impl IntoIterator<Item = Check>,
    x: i32,
    y: i32,
) -> i32 {
    let mut y = y + WIDE_BOX_GAP;
    for id in boxes {
        row(
            Control::Setting(Setting::Checkbox(id)),
            RectPx::new(x, y, WIDE_COLUMN_W, 17),
        );
        y += WIDE_BOX_H;
    }
    y
}

fn section(row: &mut impl FnMut(Control, RectPx), category: Category, y: i32) {
    row(
        Control::Label(PageLabel::Section(category)),
        RectPx::new(36, y, 240, 17),
    );
}

fn heading(row: &mut impl FnMut(Control, RectPx), key: &'static str, y: i32) {
    row(
        Control::Label(PageLabel::Localized(key)),
        RectPx::new(46, y, 240, 17),
    );
}

fn check(row: &mut impl FnMut(Control, RectPx), id: Check, x: i32, y: i32) {
    check_with_width(row, id, x, y, 208);
}

fn check_with_width(row: &mut impl FnMut(Control, RectPx), id: Check, x: i32, y: i32, width: i32) {
    row(
        Control::Setting(Setting::Checkbox(id)),
        RectPx::new(x + 7, y, width, 17),
    );
}

fn combo(row: &mut impl FnMut(Control, RectPx), id: Combo, x: i32, y: i32) {
    let setting = Setting::List(id);
    row(
        Control::Label(PageLabel::Caption(setting)),
        RectPx::new(x, y, 180, 17),
    );
    row(
        Control::Setting(setting),
        RectPx::new(x, y + 21, OPTIONS_COMBO_W, COMBO_FACE_H),
    );
}

pub(super) fn shows_value(id: Slider) -> bool {
    id == Slider::HouseColorStrength || id.plaque_reserve() != 0
}

fn slider(row: &mut impl FnMut(Control, RectPx), id: Slider, x: i32, y: i32, width: i32) {
    let setting = Setting::Slider(id);
    let label_w = if shows_value(id) { width } else { width - 62 };
    row(
        Control::Label(PageLabel::Caption(setting)),
        RectPx::new(x, y, label_w, 17),
    );
    if !shows_value(id) {
        row(
            Control::Label(PageLabel::Step(id)),
            RectPx::new(x + label_w, y, 62, 17),
        );
    }
    row(Control::Setting(setting), RectPx::new(x, y + 21, width, 22));
}
