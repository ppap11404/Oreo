//! Match-local controls for the desktop renderer's battlefield effects.
//! Only GPU presentation settings change. The match clock keeps running.

mod numeric;

use numeric::NumberEdit;
use vera20k_gui::Rect;
use winit::event::{ElementState, KeyEvent, MouseButton};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::app::AppState;
use crate::app::presentation::text_hud::{TextHud, rgb};
use crate::render::batch::SpriteInstance;
use crate::render::reshade::{Effects, MAX_SNOW_FADE_SECONDS, SNOW_SIZE_RANGE, Stage, Tuning, wgsl_files};
use crate::render::reshade_wgsl::{COLOR_HUE_RANGE, COLOR_MULTIPLIER_RANGE, Parameter, Unit};
use crate::ui::game_screen::GameScreen;

type Control = (&'static str, &'static str, [f32; 2], fn(&mut Tuning) -> &mut f32);

const EFFECTS: [Control; 7] = [
    ("Water intensity", "水面强度", [0.0, 2.0], |t| &mut t.water),
    ("Water speed", "水面速度", [0.0, 3.0], |t| &mut t.water_speed),
    ("Water recognition", "混合地块识别阈值", [0.0, 1.0], |t| &mut t.water_threshold),
    ("Cloud shadow", "云影强度", [0.0, 2.0], |t| &mut t.cloud),
    ("Cloud drift", "云层速度", [0.0, 3.0], |t| &mut t.cloud_speed),
    ("Laser distortion", "激光折射", [0.0, 2.0], |t| &mut t.laser),
    ("Animation bloom", "动画泛光", [0.0, 2.0], |t| &mut t.bloom),
];
const SNOW: [Control; 9] = [
    ("Snow density", "下雪密度", [0.0, 2.0], |t| &mut t.snow_density),
    ("Snow speed", "下雪速度", [0.0, 3.0], |t| &mut t.snow_speed),
    ("Fall direction", "飘落方向", [-180.0, 180.0], |t| &mut t.snow_direction),
    ("Flake size", "雪花大小", SNOW_SIZE_RANGE, |t| &mut t.snow_size),
    ("Flake transparency", "雪花透明度", [0.0, 1.0], |t| &mut t.snow_transparency),
    ("Landing fade", "落地淡出时长", [0.0, MAX_SNOW_FADE_SECONDS], |t| &mut t.snow_fade_seconds),
    ("Saturation", "饱和度", COLOR_MULTIPLIER_RANGE, |t| &mut t.snow_color.saturation),
    ("Hue", "色相", COLOR_HUE_RANGE, |t| &mut t.snow_color.hue),
    ("Brightness", "亮度", COLOR_MULTIPLIER_RANGE, |t| &mut t.snow_color.brightness),
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Effects,
    Snow,
    Wgsl,
    WgslSettings,
}

impl Page {
    fn controls(self) -> &'static [Control] {
        match self {
            Self::Effects => &EFFECTS,
            Self::Snow => &SNOW,
            Self::Wgsl | Self::WgslSettings => &[],
        }
    }

    fn available(self, effects: &Effects, row: usize) -> bool {
        match self {
            Self::Effects => effects.available()[row],
            Self::Snow => effects.snow_available(),
            Self::Wgsl | Self::WgslSettings => false,
        }
    }

    fn uses_degrees(self, row: usize) -> bool {
        self == Self::Snow && matches!(row, 2 | 7)
    }

    fn is_fade_duration(self, row: usize) -> bool {
        self == Self::Snow && row == 5
    }

    fn unit(self, row: usize) -> Unit {
        if self.uses_degrees(row) {
            Unit::Degrees
        } else if self.is_fade_duration(row) {
            Unit::Seconds
        } else {
            Unit::Percent
        }
    }

    fn value_at(self, row: usize, fraction: f32) -> f32 {
        let [min, max] = self.controls()[row].2;
        if self.uses_degrees(row) && (fraction - 0.5).abs() <= 0.0125 {
            return 0.0;
        }
        self.round_value(row, min + fraction * (max - min))
    }

    fn round_value(self, row: usize, value: f32) -> f32 {
        if self.uses_degrees(row) {
            value.round()
        } else if self.is_fade_duration(row) {
            (value * 10.0).round() / 10.0
        } else {
            (value * 100.0).round() / 100.0
        }
    }

    #[cfg(test)]
    fn fraction(self, row: usize, value: f32) -> f32 {
        let [min, max] = self.controls()[row].2;
        (value - min) / (max - min)
    }

}

#[derive(Clone, Copy)]
enum Button {
    Close,
    Save,
    Vxl,
    Snow,
    Wgsl,
    Settings,
    Back,
    Refresh,
    Disable,
    Previous,
    Next,
    Filter(usize),
}

#[derive(Clone, Copy)]
enum WgslStatus {
    Loaded,
    Disabled,
    Failed,
}

#[derive(Default)]
pub(crate) struct RenderTuner {
    open: bool,
    page: Page,
    drag: Option<usize>,
    edit: Option<NumberEdit>,
    pressed: Option<Button>,
    save_status: Option<bool>,
    initial: Option<Tuning>,
    wgsl_files: Vec<String>,
    wgsl_offset: usize,
    wgsl_status: Option<WgslStatus>,
    hud: TextHud,
}

#[derive(Clone, Copy)]
struct Layout {
    x: i32,
    y: i32,
    width: i32,
    row: i32,
    rows: usize,
}

impl Layout {
    fn new((width, height): (u32, u32), page: Page, parameters: usize) -> Self {
        let (rows, row) = if page == Page::Wgsl {
            (((height as i32 - 190) / 30).clamp(1, 7) as usize, 30)
        } else {
            let rows = if page == Page::WgslSettings { parameters } else { page.controls().len() };
            (rows, ((height as i32 - 170) / rows.max(1) as i32).clamp(18, 38))
        };
        Self {
            x: 16,
            y: 52,
            width: (width as i32 - 32).clamp(184, 438),
            row,
            rows,
        }
    }

    fn row_top(self, row: usize) -> i32 {
        self.y + 40 + self.row * row as i32
    }

    fn track(self, row: usize) -> Rect {
        let inset = (self.width * 2 / 5).max(72);
        Rect::new(
            self.x + inset,
            self.row_top(row) + 2,
            self.width - inset - 96,
            self.row - 4,
        )
    }

    fn number(self, row: usize) -> Rect {
        let height = (self.row - 2).min(24);
        Rect::new(self.x + self.width - 88, self.row_top(row) + (self.row - height) / 2, 76, height)
    }

    fn reset(self) -> Rect {
        Rect::new(self.x + 12, self.row_top(self.rows) + 34, 120, 24)
    }

    fn button(self, button: Button) -> Rect {
        let navigation_y = self.row_top(self.rows) + 4;
        let third = (self.width - 36) / 3;
        match button {
            Button::Close => Rect::new(self.x + self.width - 40, self.y + 8, 28, 22),
            Button::Save => Rect::new(self.x + 140, self.reset().y, 96, 24),
            Button::Snow | Button::Back => Rect::new(self.x + 12, navigation_y, third, 24),
            Button::Wgsl | Button::Refresh => Rect::new(self.x + 18 + third, navigation_y, third, 24),
            Button::Vxl | Button::Disable => Rect::new(self.x + 24 + third * 2, navigation_y, third, 24),
            Button::Previous => Rect::new(self.x + 12, self.reset().y, 54, 24),
            Button::Next => Rect::new(self.x + 72, self.reset().y, 54, 24),
            Button::Settings => Rect::new(self.x + 244, self.reset().y, (self.width - 256).max(0), 24),
            Button::Filter(row) => Rect::new(self.x + 12, self.row_top(row), self.width - 24, self.row - 3),
        }
    }
}

impl RenderTuner {
    pub(crate) fn open(&self) -> bool {
        self.open
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.page = Page::Effects;
        self.drag = None;
        self.edit = None;
        self.pressed = None;
    }

    fn navigate(&mut self, page: Page) {
        self.page = page;
        self.drag = None;
        self.edit = None;
        self.pressed = None;
        self.save_status = None;
    }

    fn wgsl_buttons(&self, rows: usize, has_parameters: bool) -> impl Iterator<Item = Button> {
        [Button::Back, Button::Refresh, Button::Disable]
            .into_iter()
            .chain(has_parameters.then_some(Button::Settings))
            .chain((self.wgsl_offset > 0).then_some(Button::Previous))
            .chain((self.wgsl_offset + rows < self.wgsl_files.len()).then_some(Button::Next))
            .chain((0..self.wgsl_files.len().saturating_sub(self.wgsl_offset).min(rows)).map(Button::Filter))
    }
}

pub(crate) fn key(state: &mut AppState, event: &KeyEvent) -> bool {
    let modifiers = state.platform.modifiers.live();
    let toggle = event.physical_key == PhysicalKey::Code(KeyCode::F7)
        && modifiers.control_key()
        && modifiers.shift_key()
        && !modifiers.alt_key()
        && !modifiers.super_key();
    if toggle {
        if event.state.is_pressed() && !event.repeat {
            commit_number(state);
            let tuner = &mut state.diag.render_tuner;
            if tuner.open {
                tuner.close();
            } else if !state.match_state.paused()
                && !state.platform.capture.running()
                && !crate::app::input::layout_edit::active(&state.match_state.match_presentation)
            {
                if !state.renderer.reshade.as_ref().is_some_and(|effects| effects.preview_ready) {
                    let directory = state.config.game_config().map(|config| config.paths.settings_dir());
                    if let Some(effects) = Effects::load_for_developer(
                        &state.renderer.gpu,
                        &state.renderer.batch_renderer,
                        directory,
                    ) {
                        state.renderer.reshade = Some(effects);
                    }
                }
                if tuner.initial.is_none() {
                    tuner.initial = state.renderer.reshade.as_ref().map(|effects| effects.tuning);
                }
                state.match_state.input.cancel_tactical_drag();
                state.match_state.input.keys_held.clear();
                crate::app::input::chrome_input::cancel(&mut state.match_state.match_presentation);
                tuner.open = true;
            }
            state.platform.window.request_redraw();
        }
        return true;
    }
    if !state.diag.render_tuner.open {
        return false;
    }
    if let Some(edit) = &mut state.diag.render_tuner.edit {
        if event.state.is_pressed() && let PhysicalKey::Code(code) = event.physical_key {
            match code {
                KeyCode::Escape => state.diag.render_tuner.edit = None,
                KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Tab => {
                    if !event.repeat && edit.value().is_some() {
                        let row = edit.row;
                        commit_number(state);
                        if code == KeyCode::Tab && let Some(effects) = &state.renderer.reshade {
                            let tuner = &mut state.diag.render_tuner;
                            let count = if tuner.page == Page::WgslSettings {
                                effects.wgsl_parameters().len()
                            } else {
                                tuner.page.controls().len()
                            };
                            tuner.edit = (1..=count).find_map(|offset| {
                                let offset = if modifiers.shift_key() { count - offset } else { offset };
                                NumberEdit::begin(tuner.page, effects, (row + offset) % count)
                            });
                        }
                    }
                }
                _ if !modifiers.alt_key() => {
                    edit.key(code, event.text.as_deref(), modifiers.control_key() || modifiers.super_key());
                }
                _ => {}
            }
            state.platform.window.request_redraw();
        }
        return true;
    }
    if event.physical_key == PhysicalKey::Code(KeyCode::Escape)
        && event.state.is_pressed() && !event.repeat
    {
        let tuner = &mut state.diag.render_tuner;
        if tuner.page == Page::WgslSettings {
            tuner.navigate(Page::Wgsl);
        } else if tuner.page != Page::Effects {
            tuner.navigate(Page::Effects);
        } else {
            tuner.close();
        }
        state.platform.window.request_redraw();
    }
    true
}

fn refresh_wgsl(state: &mut AppState, reload: bool) {
    let tuner = &mut state.diag.render_tuner;
    tuner.save_status = None;
    tuner.wgsl_status = match (|| -> anyhow::Result<bool> {
        let directory = state.config.game_config()
            .ok_or_else(|| anyhow::anyhow!("No game settings directory"))?.paths.settings_dir();
        tuner.wgsl_files = wgsl_files(directory)?;
        tuner.wgsl_offset = 0;
        if reload && let Some(effects) = &mut state.renderer.reshade {
            return effects.reload_wgsl(&state.renderer.gpu);
        }
        Ok(false)
    })() {
        Ok(true) => Some(WgslStatus::Loaded),
        Ok(false) => None,
        Err(error) => {
            log::warn!("Could not refresh WGSL filters: {error:#}");
            Some(WgslStatus::Failed)
        }
    };
}

fn activate_button(state: &mut AppState, button: Button, rows: usize) {
    let tuner = &mut state.diag.render_tuner;
    match button {
        Button::Close => tuner.close(),
        Button::Snow => tuner.navigate(Page::Snow),
        Button::Vxl => {
            if let Some(effects) = &mut state.renderer.reshade {
                effects.tuning.vxl_surface = !effects.tuning.vxl_surface;
                tuner.save_status = None;
            }
        }
        Button::Wgsl => {
            tuner.navigate(Page::Wgsl);
            refresh_wgsl(state, false);
        }
        Button::Back if tuner.page == Page::WgslSettings => tuner.navigate(Page::Wgsl),
        Button::Back => tuner.navigate(Page::Effects),
        Button::Settings => tuner.navigate(Page::WgslSettings),
        Button::Refresh => refresh_wgsl(state, true),
        Button::Save => {
            let saved = match (state.renderer.reshade.as_ref(), state.config.game_config()) {
                (Some(effects), Some(config)) => effects.save_preset(config.paths.settings_dir())
                    .inspect_err(|error| log::warn!("Could not save render preset: {error:#}"))
                    .is_ok(),
                _ => false,
            };
            tuner.save_status = Some(saved);
        }
        Button::Disable => {
            if let Some(effects) = &mut state.renderer.reshade {
                effects.disable_wgsl();
            }
            tuner.save_status = None;
            tuner.wgsl_status = Some(WgslStatus::Disabled);
        }
        Button::Previous => tuner.wgsl_offset = tuner.wgsl_offset.saturating_sub(rows),
        Button::Next => tuner.wgsl_offset += rows,
        Button::Filter(row) => {
            let selected = (
                state.renderer.reshade.as_mut(),
                state.config.game_config(),
                tuner.wgsl_files.get(tuner.wgsl_offset + row),
            );
            let loaded = match selected {
                (Some(effects), Some(config), Some(name)) => effects
                    .load_wgsl(&state.renderer.gpu, config.paths.settings_dir(), name)
                    .inspect_err(|error| log::warn!("Could not load WGSL filter: {error:#}"))
                    .is_ok(),
                _ => false,
            };
            tuner.save_status = None;
            tuner.wgsl_status = Some(if loaded { WgslStatus::Loaded } else { WgslStatus::Failed });
        }
    }
}

fn save_filter_edit(state: &mut AppState) {
    if let (Some(effects), Some(config)) = (&state.renderer.reshade, state.config.game_config())
        && let Err(error) = effects.save_wgsl_values(config.paths.settings_dir())
    {
        state.diag.render_tuner.save_status = Some(false);
        log::warn!("Could not remember WGSL parameters: {error:#}");
    }
}

fn commit_number(state: &mut AppState) {
    let tuner = &mut state.diag.render_tuner;
    if let Some(edit) = tuner.edit.take()
        && edit.dirty
        && let Some(value) = edit.value()
        && let Some(effects) = &mut state.renderer.reshade
    {
        edit.apply(tuner.page, effects, value);
        tuner.save_status = None;
        if tuner.page == Page::WgslSettings {
            save_filter_edit(state);
        }
    }
}

pub(crate) fn pointer(state: &mut AppState, button: Option<(MouseButton, ElementState)>) {
    let page = state.diag.render_tuner.page;
    let parameter_count = state.renderer.reshade.as_ref().map_or(0, |effects| effects.wgsl_parameters().len());
    let layout = Layout::new(state.renderer.composition_size(&GameScreen::InGame), page, parameter_count);
    let (frame_x, frame_y) = state.match_state.input.cursor_px();
    let scale = state.renderer.frame_scale(&GameScreen::InGame);
    let x = (frame_x as f32 * scale).round() as i32;
    let y = (frame_y as f32 * scale).round() as i32;
    if let Some((button, edge)) = button {
        state.match_state.input.tactical_mouse.record_physical_button(button, edge.is_pressed());
    }
    if button == Some((MouseButton::Left, ElementState::Pressed)) && page != Page::Wgsl {
        commit_number(state);
        if let Some(row) = (0..layout.rows).find(|&row| layout.number(row).contains(x, y))
            && let Some(effects) = &state.renderer.reshade
            && let Some(edit) = NumberEdit::begin(page, effects, row)
        {
            let tuner = &mut state.diag.render_tuner;
            tuner.pressed = None;
            tuner.drag = None;
            tuner.edit = Some(edit);
            state.platform.window.request_redraw();
            return;
        }
    }
    let tuner = &mut state.diag.render_tuner;
    match button {
        Some((MouseButton::Left, ElementState::Pressed)) => {
            let contains = |&button: &Button| layout.button(button).contains(x, y);
            tuner.pressed = [Button::Close, Button::Save].into_iter().find(contains).or_else(|| {
                match page {
                    Page::Effects => [Button::Snow, Button::Wgsl, Button::Vxl].into_iter().find(contains),
                    Page::Snow | Page::WgslSettings => Some(Button::Back).filter(contains),
                    Page::Wgsl => tuner.wgsl_buttons(layout.rows, parameter_count > 0).find(contains),
                }
            });
            if tuner.pressed.is_some() {
                return;
            }
            if page != Page::Wgsl && let Some(effects) = &mut state.renderer.reshade {
                if layout.reset().contains(x, y) {
                    if page == Page::WgslSettings {
                        effects.reset_wgsl_parameters();
                        tuner.save_status = None;
                        save_filter_edit(state);
                    } else if let Some(mut initial) = tuner.initial {
                        if page == Page::Effects {
                            effects.tuning.vxl_surface = initial.vxl_surface;
                        }
                        for &(_, _, _, field) in page.controls() {
                            *field(&mut effects.tuning) = *field(&mut initial);
                        }
                        tuner.save_status = None;
                    }
                } else if page == Page::WgslSettings {
                    tuner.drag = (0..parameter_count).find(|&row| layout.track(row).contains(x, y));
                } else {
                    tuner.drag = (0..page.controls().len()).find(|&row| {
                        page.available(effects, row) && layout.track(row).contains(x, y)
                    });
                }
            }
        }
        Some((MouseButton::Left, ElementState::Released)) => {
            let edited = tuner.drag.take().is_some() && page == Page::WgslSettings;
            if let Some(button) = tuner.pressed.take().filter(|&button| layout.button(button).contains(x, y)) {
                activate_button(state, button, layout.rows);
            } else if edited {
                save_filter_edit(state);
            }
        }
        _ => {}
    }
    if let Some(row) = state.diag.render_tuner.drag
        && let Some(effects) = &mut state.renderer.reshade
    {
        let track = layout.track(row);
        let fraction = ((x - track.x) as f32 / (track.w - 1) as f32).clamp(0.0, 1.0);
        state.diag.render_tuner.save_status = None;
        if page == Page::WgslSettings {
            effects.set_wgsl_parameter(row, fraction);
        } else {
            let field = page.controls()[row].3;
            *field(&mut effects.tuning) = page.value_at(row, fraction);
        }
    }
    state.platform.window.request_redraw();
}

pub(crate) fn instances(state: &mut AppState) -> (Vec<SpriteInstance>, Vec<SpriteInstance>) {
    let page = state.diag.render_tuner.page;
    let options = state.renderer.reshade.as_ref();
    let parameters = options.map(Effects::wgsl_parameters).unwrap_or_default();
    let layout = Layout::new(state.renderer.composition_size(&GameScreen::InGame), page, parameters.len());
    let (x, y) = (layout.x, layout.y);
    let text_scale = state.renderer.frame_scale(&GameScreen::InGame).recip();
    let to_frame = |pixel: i32| (pixel as f32 * text_scale).round() as i32;
    let frame_rect = |rect: Rect| {
        let x = to_frame(rect.x);
        let y = to_frame(rect.y);
        Rect::new(x, y, to_frame(rect.x + rect.w) - x, to_frame(rect.y + rect.h) - y)
    };
    let camera = [state.match_state.input.camera_x, state.match_state.input.camera_y];
    let font = &state.renderer.bit_font;
    let chinese = crate::i18n::selected_language().starts_with("zh");
    let sliders: Vec<_> = if page == Page::WgslSettings {
        parameters.iter().map(|Parameter { en, zh, range, unit, value, .. }| {
            (en.as_str(), zh.as_str(), *range, *unit, Some(*value))
        }).collect()
    } else {
        page.controls().iter().enumerate().map(|(row, &(en, zh, range, field))| {
            let value = options.filter(|effects| page.available(effects, row)).map(|effects| {
                let mut tuning = effects.tuning;
                *field(&mut tuning)
            });
            (en, zh, range, page.unit(row), value)
        }).collect()
    };
    let close = layout.button(Button::Close);
    let save = layout.button(Button::Save);
    let tuner = &mut state.diag.render_tuner;
    let save_status = tuner.save_status;
    let wgsl_status = tuner.wgsl_status;
    let active_wgsl = options.and_then(Effects::active_wgsl);
    let wgsl_on = options.is_some_and(|effects| effects.enabled(Stage::Custom));
    let buttons = match page {
        Page::Effects => vec![Button::Snow, Button::Wgsl, Button::Vxl],
        Page::Snow | Page::WgslSettings => vec![Button::Back],
        Page::Wgsl => tuner.wgsl_buttons(layout.rows, !parameters.is_empty()).collect(),
    };
    let files = &tuner.wgsl_files[tuner.wgsl_offset.min(tuner.wgsl_files.len())..];
    let edit = tuner.edit.as_ref();
    let hud = &mut tuner.hud;
    hud.begin();
    let mut fill = |rect: Rect, color, depth| {
        let rect = frame_rect(rect);
        let at = [rect.x as f32 + camera[0], rect.y as f32 + camera[1]];
        let size = [rect.w as f32, rect.h as f32];
        hud.fill(rect, at, size, rgb(color), depth);
    };
    let footer_height = if page == Page::Wgsl { 26 } else { 8 };
    fill(Rect::new(x, y, layout.width, save.y + save.h + footer_height - y), [16, 24, 34], 0.00019);
    fill(Rect::new(x, y, layout.width, 34), [35, 55, 74], 0.00018);
    fill(close, [75, 49, 54], 0.00017);
    if page != Page::Wgsl {
        fill(layout.reset(), [39, 64, 82], 0.00017);
    }
    for &button in &buttons {
        let selected = matches!(button, Button::Filter(row) if active_wgsl == Some(files[row].as_str()))
            || (matches!(button, Button::Vxl) && options.is_some_and(|e| e.tuning.vxl_surface));
        fill(
            layout.button(button),
            if selected { [33, 104, 112] } else { [39, 64, 82] },
            0.00017,
        );
    }
    fill(save, [33, 104, 112], 0.00017);
    for (row, &(_, _, [min, max], _, value)) in sliders.iter().enumerate() {
        let track = layout.track(row);
        let y = track.y + (track.h - 6) / 2;
        fill(Rect::new(track.x, y, track.w, 6), [52, 69, 83], 0.00017);
        if let Some(value) = value {
            let background = match edit.filter(|e| e.row == row) {
                Some(e) if e.value().is_none() => [121, 50, 53],
                Some(e) if e.selected => [33, 104, 132],
                Some(_) => [28, 78, 91],
                None => [36, 51, 66],
            };
            fill(layout.number(row), background, 0.00017);
            let progress = (track.w as f32 * (value - min) / (max - min)).round() as i32;
            if progress > 0 {
                fill(Rect::new(track.x, y, progress, 6), [79, 179, 204], 0.00016);
            }
            let thumb = track.x + progress.clamp(0, track.w - 1) - 2;
            fill(Rect::new(thumb, y - 3, 5, 12), [218, 240, 248], 0.00015);
        }
    }
    let mut text = |at: [i32; 2], label: &str, color| {
        let rect = frame_rect(Rect::new(at[0], at[1], font.text_width(label) as i32, font.cell_height() as i32));
        let position = [rect.x as f32 + camera[0], rect.y as f32 + camera[1]];
        hud.text_tinted(rect, label, position, rgb(color), 0.00014, None, None);
    };
    let title = match (page, chinese) {
        (Page::Effects, true) => "渲染调节",
        (Page::Effects, false) => "Render controls",
        (Page::Snow, true) => "下雪滤镜",
        (Page::Snow, false) => "Snow filter",
        (Page::Wgsl, true) => "WGSL 滤镜",
        (Page::Wgsl, false) => "WGSL filters",
        (Page::WgslSettings, true) => "滤镜参数",
        (Page::WgslSettings, false) => "Filter settings",
    };
    text([x + 12, y + 11], title, [231, 245, 254]);
    if edit.is_some() {
        let hint = if chinese { "Enter 确认   Esc 取消" } else { "Enter apply   Esc cancel" };
        let left = close.x - 12 - font.text_width(hint) as i32;
        if left > x + 20 + font.text_width(title) as i32 {
            text([left, y + 11], hint, [166, 222, 234]);
        }
    }
    text([close.x + 10, y + 11], "X", [255, 217, 216]);
    for &button in &buttons {
        let rect = layout.button(button);
        let label = match (button, chinese) {
            (Button::Vxl, true) => if options.is_some_and(|e| e.tuning.vxl_surface) { "VXL 精细 2x" } else { "VXL 原版" },
            (Button::Vxl, false) => if options.is_some_and(|e| e.tuning.vxl_surface) { "VXL Surface 2x" } else { "VXL Native" },
            (Button::Snow, true) => "下雪滤镜 >",
            (Button::Snow, false) => "Snow filter >",
            (Button::Wgsl, true) => "WGSL 滤镜 >",
            (Button::Wgsl, false) => "WGSL filters >",
            (Button::Settings, true) => "滤镜参数 >",
            (Button::Settings, false) => "Settings >",
            (Button::Back, true) => "< 返回",
            (Button::Back, false) => "< Back",
            (Button::Refresh, true) => "刷新 / 重载",
            (Button::Refresh, false) => "Scan / reload",
            (Button::Disable, true) => "关闭滤镜",
            (Button::Disable, false) => "Disable",
            (Button::Previous, true) => "上页",
            (Button::Previous, false) => "Prev",
            (Button::Next, true) => "下页",
            (Button::Next, false) => "Next",
            (Button::Filter(row), _) => &files[row],
            (Button::Close | Button::Save, _) => continue,
        };
        let mut fitted = label.to_owned();
        if font.text_width(label) as i32 > rect.w - 14 {
            while !fitted.is_empty() && font.text_width(&fitted) as i32 > rect.w - 14 - font.text_width("...") as i32 {
                fitted.pop();
            }
            fitted.push_str("...");
        }
        text([rect.x + 7, rect.y + 5], &fitted, [223, 241, 252]);
    }
    if page == Page::Wgsl && files.is_empty() {
        text([x + 12, layout.row_top(0) + 5], "RenderFilters/*.wgsl", [149, 174, 191]);
    }
    if page != Page::Wgsl {
        text([layout.reset().x + 7, layout.reset().y + 5], if chinese { "恢复初始值" } else { "Reset defaults" }, [223, 241, 252]);
    }
    text([save.x + 8, save.y + 5], if chinese { "保存预设" } else { "Save preset" }, [223, 241, 252]);
    let feedback = if page == Page::Wgsl { [x + 12, save.y + save.h + 5] } else { [x + 248, save.y + 5] };
    match save_status {
        Some(true) => text(feedback, if chinese { "已保存" } else { "Saved" }, [146, 222, 190]),
        Some(false) => text(feedback, if chinese { "保存失败" } else { "Save failed" }, [255, 168, 164]),
        None if page == Page::Wgsl => {
            let (label, color) = match (wgsl_status, chinese) {
                (Some(WgslStatus::Loaded), true) => ("滤镜已加载", [146, 222, 190]),
                (Some(WgslStatus::Loaded), false) => ("Filter loaded", [146, 222, 190]),
                (Some(WgslStatus::Disabled), true) => ("WGSL 滤镜已关闭", [149, 174, 191]),
                (Some(WgslStatus::Disabled), false) => ("WGSL filter off", [149, 174, 191]),
                (Some(WgslStatus::Failed), true) => ("加载失败，详情见 logs/ra2.log", [255, 168, 164]),
                (Some(WgslStatus::Failed), false) => ("Load failed. See logs/ra2.log", [255, 168, 164]),
                (None, true) if wgsl_on => ("WGSL 滤镜已开启", [146, 222, 190]),
                (None, false) if wgsl_on => ("WGSL filter active", [146, 222, 190]),
                (None, true) => ("选择一个 WGSL 滤镜", [149, 174, 191]),
                (None, false) => ("Select a WGSL filter", [149, 174, 191]),
            };
            text(feedback, label, color);
        }
        None => text(feedback, "Ctrl+Shift+F7 / Esc", [149, 174, 191]),
    }
    for (row, (en, zh, _, unit, value)) in sliders.into_iter().enumerate() {
        let top = layout.row_top(row) + (layout.row - font.cell_height() as i32) / 2;
        let color = if value.is_some() { [218, 232, 240] } else { [126, 145, 159] };
        text([x + 12, top], if chinese { zh } else { en }, color);
        let rect = layout.number(row);
        let label = if let Some(value) = value {
            let mut label = match edit.filter(|e| e.row == row) {
                Some(e) => e.label(),
                None => numeric::number(value, unit),
            };
            let suffix = numeric::suffix(unit, chinese);
            if (font.text_width(&label) + font.text_width(suffix)) as i32 <= rect.w - 8 {
                label.push_str(suffix);
            }
            label
        } else if chinese {
            "未加载".into()
        } else {
            "N/A".into()
        };
        text([rect.x + rect.w - 4 - font.text_width(&label) as i32, top], &label, color);
    }
    hud.finish_scaled(font, text_scale);
    (hud.boxes().copied().collect(), hud.glyphs().copied().collect())
}

#[cfg(all(test, tests_app))]
mod tests {
    use super::{Button, Effects, KeyCode, Layout, NumberEdit, Page, RenderTuner, Unit, numeric};

    fn type_number(edit: &mut NumberEdit, text: &str) {
        for ch in text.chars() {
            edit.key(KeyCode::Digit0, Some(&ch.to_string()), false);
        }
    }

    #[test]
    fn right_column_edits_display_units_and_preserves_slider_space() {
        for width in [216, 640, 1920] {
            let layout = Layout::new((width, 360), Page::WgslSettings, 10);
            let field = layout.number(8);
            let track = layout.track(8);
            assert!(track.w > 1 && track.x + track.w < field.x);
            assert!(field.y + field.h < layout.number(9).y);
        }
        let mut edit = NumberEdit::new(0, Unit::Percent, 1.25);
        assert_eq!(edit.label(), "125");
        assert!(!edit.dirty);
        type_number(&mut edit, "85");
        assert_eq!(edit.value(), Some(0.85));
        edit.key(KeyCode::ArrowLeft, None, false);
        edit.key(KeyCode::Backspace, None, false);
        type_number(&mut edit, "7");
        assert_eq!(edit.value(), Some(0.75));
        edit.key(KeyCode::KeyA, None, true);
        edit.key(KeyCode::Delete, None, false);
        assert_eq!(edit.value(), None);
        assert_eq!(numeric::number(0.35, Unit::Seconds), "0.35");
        let mut time = NumberEdit::new(0, Unit::Hours, 8.5);
        assert_eq!(time.label(), "08:30");
        type_number(&mut time, "11:60");
        assert_eq!(time.value(), None);
        time.key(KeyCode::KeyA, None, true);
        type_number(&mut time, "12:15");
        assert_eq!(time.value(), Some(12.25));
        assert_eq!(Page::Snow.round_value(2, -1.0), -1.0);
    }

    #[test]
    #[ignore = "requires a wgpu adapter; run explicitly"]
    fn typed_wgsl_values_follow_steps_and_survive_restart() {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        let folder = dir.join("RenderFilters");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("rain.wgsl"), include_str!("../../../RenderFilters/rain.wgsl")).unwrap();
        let gpu = crate::render::gpu::GpuContext::new_offscreen((80, 64), wgpu::Backends::PRIMARY).unwrap();
        let batch = crate::render::batch::BatchRenderer::new(&gpu);
        let start = || {
            let mut fx = Effects::load_for_developer(&gpu, &batch, Some(dir)).unwrap();
            fx.load_wgsl(&gpu, dir, "rain.wgsl").unwrap();
            fx
        };
        let page = Page::WgslSettings;
        let mut fx = start();
        for (row, input) in [(0, "85"), (1, "350"), (2, "-1"), (5, "0,74")] {
            let mut edit = NumberEdit::begin(page, &fx, row).unwrap();
            type_number(&mut edit, input);
            edit.apply(page, &mut fx, edit.value().unwrap());
        }
        fx.save_wgsl_values(dir).unwrap();
        fx.disable_wgsl();
        drop(fx);
        let restored = start();
        for (row, expected) in [(0, 0.85), (1, 3.0), (2, -1.0), (5, 0.7)] {
            assert!((restored.wgsl_parameters()[row].value - expected).abs() < 0.00001);
        }
    }

    #[test]
    fn vxl_switch_has_its_own_slot_above_the_feedback_row() {
        for screen in [(640, 360), (1024, 720)] {
            let layout = Layout::new(screen, Page::Effects, 0);
            let switch = layout.button(Button::Vxl);
            let filters = layout.button(Button::Wgsl);
            assert!(switch.x >= filters.x + filters.w);
            assert!(switch.y + switch.h <= layout.button(Button::Save).y);
            assert!(switch.w >= 120);
        }
    }

    #[test]
    fn snow_page_exposes_direction_and_keeps_navigation_separate_from_save() {
        let mut tuner = RenderTuner::default();
        assert_eq!(tuner.page.controls().len(), 7);
        tuner.navigate(Page::Snow);
        let page = tuner.page;
        assert!(page == Page::Snow);
        assert_eq!(page.controls().len(), 9);
        for (position, degrees) in [(0.0, -180.0), (0.25, -90.0), (0.5, 0.0), (0.75, 90.0), (1.0, 180.0)] {
            assert_eq!(page.value_at(2, position), degrees);
            assert_eq!(page.fraction(2, degrees), position);
        }
        assert_eq!(page.value_at(3, 0.0), 0.25);
        assert_eq!(page.value_at(3, 1.0), 2.0);
        assert_eq!(page.value_at(4, 0.5), 0.5);
        assert_eq!(page.fraction(4, 1.0), 1.0);
        assert_eq!(page.value_at(5, 0.0), 0.0);
        assert_eq!(page.value_at(5, 0.25), 0.5);
        assert_eq!(page.value_at(5, 1.0), 2.0);
        assert_eq!(page.value_at(6, 0.5), 1.0);
        assert_eq!(page.value_at(7, 0.75), 90.0);
        assert_eq!(page.value_at(8, 0.5), 1.0);
        let layout = Layout::new((640, 480), page, 0);
        let navigate = layout.button(Button::Back);
        assert!(!layout.button(Button::Save).contains(navigate.x, navigate.y));
        tuner.navigate(Page::Effects);
        assert!(tuner.page == Page::Effects);
    }

    #[test]
    fn wgsl_menu_shows_each_file_and_pages_through_the_directory() {
        let mut tuner = RenderTuner::default();
        tuner.navigate(Page::Wgsl);
        tuner.wgsl_files = (1..=8).map(|number| format!("filter{number}.wgsl")).collect();
        let layout = Layout::new((640, 480), tuner.page, 6);
        assert_eq!(layout.rows, 7);
        assert_eq!(tuner.wgsl_buttons(layout.rows, true).filter(|b| matches!(b, Button::Filter(_))).count(), 7);
        assert!(tuner.wgsl_buttons(layout.rows, true).any(|b| matches!(b, Button::Next)));
        tuner.wgsl_offset += layout.rows;
        assert_eq!(tuner.wgsl_buttons(layout.rows, false).filter(|b| matches!(b, Button::Filter(_))).count(), 1);
        assert!(tuner.wgsl_buttons(layout.rows, false).any(|b| matches!(b, Button::Previous)));
        assert!(!tuner.wgsl_buttons(layout.rows, false).any(|b| matches!(b, Button::Next)));
        assert!(tuner.wgsl_buttons(layout.rows, true).any(|b| matches!(b, Button::Settings)));
        let display = Layout::new((640, 360), Page::WgslSettings, 10);
        assert_eq!(display.rows, 10);
        assert!(display.track(9).y < display.button(Button::Back).y);
        assert!(display.button(Button::Save).y + 24 <= 360);
    }
}
