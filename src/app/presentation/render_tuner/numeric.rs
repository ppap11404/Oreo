//! Keyboard editing uses the units shown in the right column. Only commit
//! updates the renderer, so Escape never has to undo a saved preset.
use super::{Effects, KeyCode, Page, Unit};

pub(super) fn number(value: f32, unit: Unit) -> String {
    if matches!(unit, Unit::Hours) {
        let minutes = (value * 60.0).round() as i32;
        return format!(
            "{:02}:{:02}",
            minutes.div_euclid(60),
            minutes.rem_euclid(60)
        );
    }
    let displayed = if matches!(unit, Unit::Percent) {
        value * 100.0
    } else {
        value
    };
    format!("{displayed:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

pub(super) fn suffix(unit: Unit, chinese: bool) -> &'static str {
    match unit {
        Unit::Hours => "",
        Unit::Degrees => "°",
        Unit::Seconds if chinese => "秒",
        Unit::Seconds => "s",
        Unit::Levels if chinese => "级",
        Unit::Levels => " lv",
        Unit::Pixels => "px",
        Unit::Percent => "%",
    }
}

pub(super) struct NumberEdit {
    pub row: usize,
    unit: Unit,
    // Only ASCII digits and separators reach this buffer.
    text: String,
    cursor: usize,
    pub selected: bool,
    pub dirty: bool,
}

impl NumberEdit {
    pub fn begin(page: Page, effects: &Effects, row: usize) -> Option<Self> {
        let (unit, value) = if page == Page::WgslSettings {
            let parameter = effects.wgsl_parameters().get(row)?;
            (parameter.unit, parameter.value)
        } else {
            let field = page.controls().get(row)?.3;
            if !page.available(effects, row) {
                return None;
            }
            let mut tuning = effects.tuning();
            (page.unit(row), *field(&mut tuning))
        };
        Some(Self::new(row, unit, value))
    }

    pub(super) fn new(row: usize, unit: Unit, value: f32) -> Self {
        let text = number(value, unit);
        Self {
            row,
            unit,
            cursor: text.len(),
            text,
            selected: true,
            dirty: false,
        }
    }

    pub fn label(&self) -> String {
        let mut label = self.text.clone();
        if !self.selected {
            label.insert(self.cursor, '|');
        }
        label
    }

    pub fn key(&mut self, key: KeyCode, text: Option<&str>, ctrl: bool) {
        if ctrl {
            if key == KeyCode::KeyA {
                self.selected = true;
            }
            return;
        }
        match key {
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.len(),
            KeyCode::ArrowLeft => {
                self.cursor = if self.selected {
                    0
                } else {
                    self.cursor.saturating_sub(1)
                }
            }
            KeyCode::ArrowRight => {
                self.cursor = if self.selected {
                    self.text.len()
                } else {
                    (self.cursor + 1).min(self.text.len())
                }
            }
            KeyCode::Backspace | KeyCode::Delete => {
                if self.selected {
                    self.text.clear();
                    self.cursor = 0;
                } else if key == KeyCode::Backspace && self.cursor > 0 {
                    self.cursor -= 1;
                    self.text.remove(self.cursor);
                } else if key == KeyCode::Delete && self.cursor < self.text.len() {
                    self.text.remove(self.cursor);
                } else {
                    return;
                }
                self.dirty = true;
            }
            _ => {
                let ch = match text {
                    Some("," | "." | "．" | "。") => '.',
                    Some("-" | "－") => '-',
                    Some(":" | "：") if matches!(self.unit, Unit::Hours) => ':',
                    Some(s) if s.len() == 1 && s.as_bytes()[0].is_ascii_digit() => {
                        s.as_bytes()[0] as char
                    }
                    _ if key == KeyCode::NumpadDecimal => '.',
                    _ if key == KeyCode::NumpadSubtract => '-',
                    _ => return,
                };
                if self.selected {
                    self.text.clear();
                    self.cursor = 0;
                }
                if self.text.len() >= 8 {
                    return;
                }
                self.text.insert(self.cursor, ch);
                self.cursor += 1;
                self.dirty = true;
            }
        }
        self.selected = false;
    }

    pub fn value(&self) -> Option<f32> {
        if let Some((hours, minutes)) = self.text.split_once(':') {
            let h = hours.parse::<u32>().ok()?;
            let m = minutes.parse::<u32>().ok()?;
            return (minutes.len() == 2 && m < 60).then_some(h as f32 + m as f32 / 60.0);
        }
        let value = self.text.parse::<f32>().ok()?;
        Some(if matches!(self.unit, Unit::Percent) {
            value / 100.0
        } else {
            value
        })
    }

    pub fn apply(&self, page: Page, effects: &mut Effects, value: f32) {
        if page == Page::WgslSettings {
            if let Some(parameter) = effects.wgsl_parameters().get(self.row) {
                let [min, max] = parameter.range;
                effects.set_wgsl_parameter(self.row, (value.clamp(min, max) - min) / (max - min));
            }
        } else {
            let (_, _, [min, max], field) = page.controls()[self.row];
            effects.edit_tuning(|t| *field(t) = page.round_value(self.row, value.clamp(min, max)));
        }
    }
}
