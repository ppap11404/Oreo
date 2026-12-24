//! Optional slider definitions and animation clock for standalone WGSL filters.

use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

pub(crate) const COLOR_MULTIPLIER_RANGE: [f32; 2] = [0.0, 2.0];
pub(crate) const COLOR_HUE_RANGE: [f32; 2] = [-180.0, 180.0];

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct ColorAdjustment {
    pub saturation: f32,
    pub hue: f32,
    pub brightness: f32,
}

impl Default for ColorAdjustment {
    fn default() -> Self {
        Self { saturation: 1.0, hue: 0.0, brightness: 1.0 }
    }
}

impl ColorAdjustment {
    pub(super) fn clamped(self) -> Self {
        Self {
            saturation: self.saturation.clamp(COLOR_MULTIPLIER_RANGE[0], COLOR_MULTIPLIER_RANGE[1]),
            hue: self.hue.clamp(COLOR_HUE_RANGE[0], COLOR_HUE_RANGE[1]),
            brightness: self.brightness.clamp(COLOR_MULTIPLIER_RANGE[0], COLOR_MULTIPLIER_RANGE[1]),
        }
    }

    pub(super) fn lanes(self) -> [f32; 3] {
        [self.saturation, self.hue, self.brightness]
    }
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Unit {
    #[default]
    Percent,
    Degrees,
    Hours,
    Seconds,
    Levels,
    Pixels,
}

#[derive(Deserialize)]
pub(crate) struct Parameter {
    pub id: String,
    pub en: String,
    pub zh: String,
    pub range: [f32; 2],
    pub default: f32,
    pub step: f32,
    #[serde(default)]
    pub unit: Unit,
    #[serde(skip)]
    pub value: f32,
}

impl Parameter {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn set_fraction(&mut self, fraction: f32) {
        let [min, max] = self.range;
        let units = ((max - min) * fraction / self.step).round();
        self.value = (min + units * self.step).clamp(min, max);
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct ShaderOptions {
    pub water: bool,
    pub elevation: bool,
    pub live_lighting: bool,
    color: bool,
    speed: Option<String>,
    pub parameters: Vec<Parameter>,
}

impl ShaderOptions {
    pub fn read(source: &str, saved: &BTreeMap<String, f32>) -> Result<Self> {
        let Some(metadata) = source.lines().find_map(|line| line.trim().strip_prefix("// @oreo ")) else {
            return Ok(Self::default());
        };
        let mut options: Self = serde_json::from_str(metadata).context("Invalid // @oreo metadata")?;
        ensure!(options.parameters.len() <= 7, "A WGSL filter can have at most seven sliders");
        if let Some(id) = &options.speed {
            ensure!(
                options.parameters.iter().any(|parameter| &parameter.id == id && parameter.range[0] >= 0.0),
                "WGSL speed must refer to a nonnegative slider",
            );
        }
        if options.color {
            for (id, en, zh, range, default, step, unit) in [
                ("color_saturation", "Saturation", "饱和度", COLOR_MULTIPLIER_RANGE, 1.0, 0.01, Unit::Percent),
                ("color_hue", "Hue", "色相", COLOR_HUE_RANGE, 0.0, 1.0, Unit::Degrees),
                ("color_brightness", "Brightness", "亮度", COLOR_MULTIPLIER_RANGE, 1.0, 0.01, Unit::Percent),
            ] {
                options.parameters.push(Parameter {
                    id: id.into(), en: en.into(), zh: zh.into(), range, default, step, unit, value: default,
                });
            }
        }
        let mut ids = std::collections::BTreeSet::new();
        for parameter in &mut options.parameters {
            let [min, max] = parameter.range;
            ensure!(
                !parameter.id.is_empty() && ids.insert(parameter.id.clone())
                    && !parameter.en.is_empty() && !parameter.zh.is_empty()
                    && min.is_finite() && max.is_finite() && min < max
                    && (max - min).is_finite()
                    && (min..=max).contains(&parameter.default)
                    && parameter.step.is_finite() && parameter.step > 0.0
                    && parameter.step <= max - min,
                "Invalid WGSL slider {}", parameter.id,
            );
            parameter.value = saved.get(&parameter.id).copied()
                .unwrap_or(parameter.default).clamp(min, max);
        }
        Ok(options)
    }

    pub fn effect_parameters(&self) -> &[Parameter] {
        let count = self.parameters.len() - if self.color { 3 } else { 0 };
        &self.parameters[..count]
    }

    pub fn color_adjustment(&self) -> ColorAdjustment {
        match &self.parameters[self.effect_parameters().len()..] {
            [saturation, hue, brightness] => ColorAdjustment {
                saturation: saturation.value, hue: hue.value, brightness: brightness.value,
            },
            _ => ColorAdjustment::default(),
        }
    }

    pub fn speed(&self) -> f32 {
        self.parameters.iter().find(|parameter| Some(&parameter.id) == self.speed.as_ref())
            .map_or(1.0, |parameter| parameter.value)
    }

    pub fn values(&self) -> BTreeMap<String, f32> {
        self.parameters.iter().map(|parameter| (parameter.id.clone(), parameter.value)).collect()
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct ShaderClock {
    previous: Option<f32>,
    animation: f32,
    impacts: f32,
    last_moving_speed: Option<f32>,
}

impl ShaderClock {
    pub fn advance(&mut self, seconds: f32, speed: f32) -> ([f32; 2], f32) {
        let previous = self.previous.replace(seconds).unwrap_or(seconds);
        let elapsed = (seconds - previous).max(0.0);
        self.animation += elapsed * speed;
        if speed > 0.0 {
            self.impacts += elapsed;
            self.last_moving_speed = Some(speed);
        }
        ([self.animation, self.impacts], self.last_moving_speed.unwrap_or(1.0))
    }
}
