//! Native battlefield effects inspired by ReShade for Yuri's Revenge.
//! wgpu validates the WGSL and creates the battlefield pipelines at startup.

pub(super) mod quality;
mod story;
mod weather;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use super::batch::{BatchRenderer, CameraUniform};
use super::filter_sources::{self, ShaderFiles, WGSL_FOLDER};
use super::gpu::{GpuContext, block_on};
use super::laser::LaserDraw;
use super::reshade_qgr::{Emission, Emitter, QgrEffects};
use super::reshade_snow::Snow;
use super::reshade_water::{WaterMask, WaterRipples};
use super::reshade_wgsl::{ColorAdjustment, ShaderClock, ShaderOptions};

mod sunlight;
mod laser_material;

const COMMON_SHADER: &str = concat!(
    include_str!("weather_visibility.wgsl"),
    "\n",
    include_str!("reshade_color.wgsl"),
    "\n",
    include_str!("reshade_common.wgsl"),
);

fn shader_source(body: &str) -> String {
    format!("{COMMON_SHADER}\n{body}")
}

fn custom_fragment(source: &str) -> String {
    format!("{}\n{}\n{}\n{source}",
        include_str!("reshade_filter.wgsl"),
        include_str!("climate_field.wgsl"),
        include_str!("reshade_environment.wgsl"))
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Quad {
    pub(super) bounds: [f32; 4],
    pub(super) args: [f32; 4],
    pub(super) params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Frame {
    target_time: [f32; 4],
    viewport: [f32; 4],
    camera: [f32; 4],
    extra_arg: f32,
    color: [f32; 3],
}

#[derive(Clone, Copy, Default)]
pub(crate) struct FilterUniforms {
    filter_frame: bool,
    speed: f32,
    extra_arg: f32,
    color: ColorAdjustment,
}

#[derive(Clone, Copy)]
pub(crate) struct Tuning {
    pub(crate) water: f32,
    pub(crate) water_speed: f32,
    pub(crate) water_threshold: f32,
    pub(crate) cloud: f32,
    pub(crate) cloud_speed: f32,
    pub(crate) snow_density: f32,
    pub(crate) snow_speed: f32,
    pub(crate) snow_direction: f32,
    pub(crate) snow_size: f32,
    pub(crate) snow_transparency: f32,
    pub(crate) snow_fade_seconds: f32,
    pub(crate) snow_color: ColorAdjustment,
    pub(crate) laser: f32,
    pub(crate) bloom: f32,
    pub(crate) vxl_surface: bool,
    pub(crate) vxl_mesh: bool,
    pub(crate) weather: super::climate::Controls,
}

const PRESET_NAME: &str = "oreo-render-preset.json";
pub(crate) const SNOW_SIZE_RANGE: [f32; 2] = [0.25, 2.0];
pub(crate) const MAX_SNOW_FADE_SECONDS: f32 = 2.0;

fn default_water_threshold() -> f32 {
    0.35
}

fn default_snow_multiplier() -> f32 {
    1.0
}

fn default_snow_fade_seconds() -> f32 {
    0.5
}

impl Tuning {
    pub(crate) fn cycle_vxl(&mut self) {
        // Keep the two existing modes intact. A mesh has its own geometry
        // LOD, distinct from the four-sample Surface 2x filter.
        (self.vxl_surface, self.vxl_mesh) = match (self.vxl_surface, self.vxl_mesh) {
            (false, false) => (true, false),
            (true, _) => (false, true),
            (false, true) => (false, false),
        };
    }

    pub(super) fn snow_visible(self) -> bool {
        self.snow_density > 0.0 && self.snow_transparency < 1.0
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
struct RenderPreset {
    #[serde(default)]
    vxl_surface: bool,
    #[serde(default)]
    vxl_mesh: bool,
    #[serde(default)]
    weather: super::climate::Controls,
    #[serde(default = "default_bloom")]
    bloom: f32,
    water: f32,
    water_speed: f32,
    #[serde(default = "default_water_threshold")]
    water_threshold: f32,
    cloud: f32,
    cloud_speed: f32,
    #[serde(default)]
    snow_density: f32,
    #[serde(default = "default_snow_multiplier")]
    snow_speed: f32,
    #[serde(default)]
    snow_direction: f32,
    #[serde(default = "default_snow_multiplier")]
    snow_size: f32,
    #[serde(default)]
    snow_transparency: f32,
    #[serde(default = "default_snow_fade_seconds")]
    snow_fade_seconds: f32,
    #[serde(default)]
    snow_color: ColorAdjustment,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wgsl_filter: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    wgsl_values: BTreeMap<String, f32>,
    // Keep the startup filter in the original fields for older clients.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    wgsl_history: FilterHistory,
}

type FilterHistory = BTreeMap<String, BTreeMap<String, f32>>;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn write_preset(directory: &Path, preset: &impl serde::Serialize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(preset)?;
    std::fs::create_dir_all(directory)?;
    let path = directory.join(PRESET_NAME);
    crate::util::file_system::write_staged(directory, &bytes, |stage| std::fs::rename(stage, &path))?;
    Ok(())
}

// A slider edit must not commit the preview selection or any other unsaved
// controls. Patch only this file's parameters, preserving unknown preset keys.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn write_filter_values(directory: &Path, name: &str, values: &BTreeMap<String, f32>) -> Result<()> {
    let mut preset = match std::fs::read(directory.join(PRESET_NAME)) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({
            "water": 0.0, "water_speed": 1.0, "cloud": 0.0, "cloud_speed": 1.0,
        }),
        Err(error) => return Err(error.into()),
    };
    let fields = preset.as_object_mut().context("Invalid render preset")?;
    let values = serde_json::to_value(values)?;
    if fields.get("wgsl_filter").and_then(|v| v.as_str()) == Some(name) {
        fields.insert("wgsl_values".into(), values);
    } else {
        fields.entry("wgsl_history").or_insert_with(|| serde_json::json!({}))
            .as_object_mut().context("Invalid WGSL history")?.insert(name.into(), values);
    }
    write_preset(directory, &preset)
}

fn default_bloom() -> f32 { 1.0 }

impl RenderPreset {
    fn read(directory: &Path) -> Option<Self> {
        let path = directory.join(PRESET_NAME);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => {
                log::warn!("Could not read render preset {}: {error}", path.display());
                return None;
            }
        };
        match serde_json::from_slice(&bytes) {
            Ok(preset) => {
                log::info!("Loaded render preset: {}", path.display());
                Some(preset)
            }
            Err(error) => {
                log::warn!("Invalid render preset {}: {error}", path.display());
                None
            }
        }
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    fn take_history(&mut self) -> FilterHistory {
        let mut history = std::mem::take(&mut self.wgsl_history);
        if let Some(name) = self.wgsl_filter.take() {
            history.insert(name, std::mem::take(&mut self.wgsl_values));
        }
        history
    }

    fn apply(self, tuning: &mut Tuning) {
        tuning.vxl_surface = self.vxl_surface;
        tuning.vxl_mesh = self.vxl_mesh && !self.vxl_surface;
        tuning.weather = self.weather.checked();
        tuning.bloom = self.bloom.clamp(0.0, 2.0);
        tuning.water = self.water.clamp(0.0, 2.0);
        tuning.water_speed = self.water_speed.clamp(0.0, 3.0);
        tuning.water_threshold = self.water_threshold.clamp(0.0, 1.0);
        tuning.cloud = self.cloud.clamp(0.0, 2.0);
        tuning.cloud_speed = self.cloud_speed.clamp(0.0, 3.0);
        tuning.snow_density = self.snow_density.clamp(0.0, 2.0);
        tuning.snow_speed = self.snow_speed.clamp(0.0, 3.0);
        tuning.snow_direction = self.snow_direction.clamp(-180.0, 180.0);
        tuning.snow_size = self.snow_size.clamp(SNOW_SIZE_RANGE[0], SNOW_SIZE_RANGE[1]);
        tuning.snow_transparency = self.snow_transparency.clamp(0.0, 1.0);
        tuning.snow_fade_seconds = self.snow_fade_seconds.clamp(0.0, MAX_SNOW_FADE_SECONDS);
        tuning.snow_color = self.snow_color.clamped();
    }
}

fn filter_path(directory: &Path, name: &str) -> Option<PathBuf> {
    let name_path = Path::new(name);
    if name.contains(['/', '\\', ':']) || name_path.file_name()?.to_str()? != name {
        return None;
    }
    name_path.extension()?.eq_ignore_ascii_case("wgsl").then(|| {
        let local = directory.join(WGSL_FOLDER).join(name);
        if local.exists() {
            return local;
        }
        filter_sources::packaged().map(|root| root.join(name)).filter(|p| p.is_file()).unwrap_or(local)
    })
}

#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
pub(crate) fn wgsl_files(directory: &Path) -> Result<Vec<String>> {
    let folder = directory.join(WGSL_FOLDER);
    std::fs::create_dir_all(&folder)?;
    let mut files = Vec::new();
    let packaged = filter_sources::packaged().filter(|path| path != &folder);
    for folder in std::iter::once(folder).chain(packaged) {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && let Ok(name) = entry.file_name().into_string()
                && filter_path(directory, &name).is_some()
            {
                files.push(name);
            }
        }
    }
    files.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
    files.dedup();
    Ok(files)
}

struct CustomFilter {
    path: PathBuf,
    library_name: Option<String>,
    pipeline: Option<wgpu::RenderPipeline>,
    options: ShaderOptions,
    saved: BTreeMap<String, f32>,
    clock: ShaderClock,
}

impl CustomFilter {
    fn new(path: PathBuf, library_name: Option<String>) -> Self {
        Self {
            path,
            library_name,
            pipeline: None,
            options: ShaderOptions::default(),
            saved: BTreeMap::new(),
            clock: ShaderClock::default(),
        }
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    fn library(path: PathBuf, name: &str, history: &FilterHistory) -> Self {
        let mut filter = Self::new(path, Some(name.to_owned()));
        if let Some(values) = history.get(name) {
            filter.saved.clone_from(values);
        }
        filter
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    fn values(&self) -> BTreeMap<String, f32> {
        if self.pipeline.is_some() { self.options.values() } else { self.saved.clone() }
    }

    fn reload(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        layout: &wgpu::PipelineLayout,
        vertex: &wgpu::ShaderModule,
    ) -> Result<()> {
        let path = &self.path;
        let source = std::fs::read_to_string(path)
            .with_context(|| format!("Read WGSL {}", path.display()))?;
        let source = source.trim_start_matches('\u{feff}');
        let mut values = self.saved.clone();
        values.extend(self.options.values());
        let options = ShaderOptions::read(source, &values)?;
        let fragment = custom_fragment(source);
        let pipeline = create_pipeline(device, format, layout, vertex, &fragment, "main")
            .with_context(|| format!("Validate WGSL {}", path.display()))?;
        self.pipeline = Some(pipeline);
        self.options = options;
        self.saved.clear();
        if let Some(name) = &self.library_name {
            log::debug!("ReShade filter library entry: {name}");
        }
        log::info!("ReShade WGSL: loaded {} (main)", path.display());
        Ok(())
    }
}

fn frame_layout(device: &wgpu::Device, custom: bool) -> wgpu::BindGroupLayout {
    // External filters and projected map sunlight share the filter layout.
    // Water, bloom and the dedicated weather passes use the base layout.
    let entries = [
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<Frame>() as u64),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<super::climate::Field>() as u64),
                },
                count: None,
            },
    ];
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("ReShade"),
        entries: &entries[..if custom { 4 } else { 3 }],
    })
}

fn pipeline_parts(device: &wgpu::Device) -> (
    wgpu::BindGroupLayout,
    wgpu::PipelineLayout,
    wgpu::ShaderModule,
) {
    let layout = frame_layout(device, false);
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("ReShade"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let vertex = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("ReShade quad"),
        source: wgpu::ShaderSource::Wgsl(shader_source(include_str!("reshade_quad.wgsl")).into()),
    });
    (layout, pipeline_layout, vertex)
}

pub(crate) struct Effects {
    quality: quality::Quality,
    story: story::StoryFx,
    atmosphere: weather::Atmosphere,
    filter_frame: wgpu::BindGroupLayout,
    clear_field: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    // Story grades only sample the source frame. Keep the same layout as
    // the ordinary quad passes so they have no dependency on weather fields.
    quad_layout: wgpu::PipelineLayout,
    sampler: wgpu::Sampler,
    scratch: RefCell<Option<wgpu::Texture>>,
    water: Option<WaterRipples>,
    water_mask: WaterMask,
    laser: Option<wgpu::RenderPipeline>,
    laser_atlas: Option<laser_material::Atlas>,
    cloud: Option<wgpu::RenderPipeline>,
    snow: Option<Snow>,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    preview_ready: bool,
    tuning: Tuning,
    custom: Option<CustomFilter>,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    wgsl_history: FilterHistory,
    live: super::live_light::LivePlane,
    model_surfaces: super::reshade_qgr::surfaces::Surfaces,
    sunlight: sunlight::Sunlight,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    custom_layout: wgpu::PipelineLayout,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    custom_vertex: wgpu::ShaderModule,
    qgr: Option<QgrEffects>,
}

#[derive(Clone, Copy)]
pub(crate) enum Stage {
    Grade,
    Laser,
    Sunlight,
    Custom,
    Cloud,
    Ground,
    Atmosphere,
}

impl Effects {
    pub(crate) fn tuning(&self) -> Tuning {
        self.tuning
    }
    pub(crate) fn edit_tuning(&mut self, edit: impl FnOnce(&mut Tuning)) {
        edit(&mut self.tuning);
    }
    pub(crate) fn preview_ready(&self) -> bool {
        self.preview_ready
    }
    pub(crate) fn live(&self) -> &super::live_light::LivePlane {
        &self.live
    }
    pub(crate) fn live_mut(&mut self) -> &mut super::live_light::LivePlane {
        &mut self.live
    }
    pub(crate) fn water_mask_mut(&mut self) -> &mut WaterMask {
        &mut self.water_mask
    }

    pub(crate) fn load(gpu: &GpuContext, batch: &BatchRenderer, directory: Option<&Path>) -> Option<Self> {
        Self::load_with_preview(gpu, batch, directory, false)
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn load_for_developer(gpu: &GpuContext, batch: &BatchRenderer, directory: Option<&Path>) -> Option<Self> {
        Self::load_with_preview(gpu, batch, directory, true)
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn save_preset(&self, directory: &Path) -> Result<()> {
        let tuning = self.tuning;
        let mut wgsl_history = self.wgsl_history.clone();
        let wgsl_filter = self.custom.as_ref().and_then(|filter| filter.library_name.clone());
        let wgsl_values = if let (Some(name), Some(filter)) = (&wgsl_filter, &self.custom) {
            wgsl_history.remove(name);
            filter.values()
        } else {
            BTreeMap::new()
        };
        let preset = RenderPreset {
            vxl_surface: tuning.vxl_surface,
            vxl_mesh: tuning.vxl_mesh,
            weather: tuning.weather.checked(),
            bloom: tuning.bloom,
            water: tuning.water,
            water_speed: tuning.water_speed,
            water_threshold: tuning.water_threshold,
            cloud: tuning.cloud,
            cloud_speed: tuning.cloud_speed,
            snow_density: tuning.snow_density,
            snow_speed: tuning.snow_speed,
            snow_direction: tuning.snow_direction,
            snow_size: tuning.snow_size,
            snow_transparency: tuning.snow_transparency,
            snow_fade_seconds: tuning.snow_fade_seconds,
            snow_color: tuning.snow_color,
            wgsl_filter,
            wgsl_values,
            wgsl_history,
        };
        write_preset(directory, &preset)?;
        log::info!("Saved render preset: {}", directory.join(PRESET_NAME).display());
        Ok(())
    }

    fn load_with_preview(
        gpu: &GpuContext,
        batch: &BatchRenderer,
        directory: Option<&Path>,
        preview: bool,
    ) -> Option<Self> {
        let saved = directory.and_then(RenderPreset::read);
        let quality = quality::Quality::read(directory);
        let preview = preview || saved.is_some() || quality.needs_pipeline();
        let local = directory.map(|dir| dir.join("RenderAssets"));
        let installed = std::env::current_exe().ok().and_then(|exe| {
            crate::util::platform_dir::packaged_resource_dir(exe.parent()?, "RenderAssets")
        });
        let assets = local.iter().chain(installed.iter()).filter(|_| preview);
        let water_assets = assets.clone().find(|dir| quality.detailed_water() && dir.join("DefaultPreset.ini").is_file())
            .map(PathBuf::as_path);
        let cloud_asset = assets.map(|dir| dir.join("reshade-shaders/Textures/cloud_map.jpg"))
            .find(|path| path.is_file());
        let preset = std::env::var_os("VERA20K_RESHADE").is_some_and(|value| value == "1");
        let custom = std::env::var_os("VERA20K_RESHADE_WGSL")
            .filter(|value| !value.is_empty())
            .map(|path| CustomFilter::new(path.into(), None))
            .or_else(|| {
                if !quality.sun() { return None; }
                let name = "LiveBuildingLight.wgsl";
                let path = filter_path(directory?, name)?;
                if !path.is_file() { return None; }
                let mut filter = CustomFilter::new(path, Some(name.into()));
                if let Some(preset) = &saved {
                    if preset.wgsl_filter.as_deref() == Some(name) {
                        filter.saved.clone_from(&preset.wgsl_values);
                    } else if let Some(values) = preset.wgsl_history.get(name) {
                        filter.saved.clone_from(values);
                    }
                }
                Some(filter)
            })
            .or_else(|| {
                let preset = saved.as_ref()?;
                let name = preset.wgsl_filter.as_deref()?;
                let path = filter_path(directory?, name)?;
                let mut filter = CustomFilter::new(path, Some(name.to_owned()));
                filter.saved.clone_from(&preset.wgsl_values);
                Some(filter)
            });
        match Self::new(
            gpu,
            batch,
            preset,
            custom,
            preview,
            water_assets,
            cloud_asset.as_deref(),
            directory,
            quality,
            false,
        ) {
            Ok(mut effects) => {
                if let Some(saved) = saved {
                    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                    let mut saved = saved;
                    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                    {
                        effects.wgsl_history = saved.take_history();
                    }
                    saved.apply(&mut effects.tuning);
                }
                quality.apply(&mut effects.tuning);
                Some(effects)
            }
            Err(error) => {
                log::warn!("ReShade effects disabled: {error:#}");
                None
            }
        }
    }

    /// The director also works on clean installs with no graphics preset.
    pub(crate) fn for_story(
        gpu: &GpuContext,
        batch: &BatchRenderer,
        directory: Option<&Path>,
    ) -> Option<Self> {
        Self::new(gpu, batch, false, None, false, None, None, directory, quality::Quality::read(directory), true)
            .inspect_err(|e| log::warn!("Story effects disabled: {e:#}"))
            .ok()
    }

    fn new(
        gpu: &GpuContext,
        batch: &BatchRenderer,
        preset: bool,
        mut custom: Option<CustomFilter>,
        preview: bool,
        water_assets: Option<&Path>,
        cloud_asset: Option<&Path>,
        directory: Option<&Path>,
        quality: quality::Quality,
        story_only: bool,
    ) -> Result<Self> {
        let device = gpu.device();
        let (layout, pipeline_layout, vertex) = pipeline_parts(device);
        let files = ShaderFiles::new(directory);
        let load = |name: &str, entry| {
            create_pipeline(
                device,
                gpu.surface_format(),
                &pipeline_layout,
                &vertex,
                &files.read(name)?,
                entry,
            )
        };
        let water_mask = WaterMask::new(gpu);
        let live = super::live_light::LivePlane::new(gpu, directory)?;
        let filter_frame = frame_layout(device, true);
        let custom_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Oreo WGSL filters"),
            bind_group_layouts: &[Some(&filter_frame), Some(water_mask.layout()), Some(batch.camera_bind_group_layout()), Some(&live.layout)],
            immediate_size: 0,
        });
        let water = (preset || preview)
            .then(|| {
                WaterRipples::load(gpu, &layout, water_mask.layout(), &vertex, &files, water_assets)
                    .inspect_err(|error| log::warn!("ReShade water ripples disabled: {error:#}"))
                    .ok()
            })
            .flatten();
        let atlas = (preset || preview).then(|| laser_material::Atlas::new(gpu, &files));
        let laser = atlas
            .as_ref()
            .and_then(|(_, textures)| {
                let laser_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Textured lasers"),
                    bind_group_layouts: &[Some(&layout), Some(textures)],
                    immediate_size: 0,
                });
                files
                    .read("reshade_preset.wgsl")
                    .and_then(|body| {
                        create_pipeline(
                            device,
                            gpu.surface_format(),
                            &laser_layout,
                            &vertex,
                            &body,
                            "BlitLaser",
                        )
                    })
                    .inspect(|_| log::info!("ReShade WGSL: loaded BlitLaser"))
                    .inspect_err(|error| log::warn!("ReShade WGSL BlitLaser: {error:#}"))
                    .ok()
            });
        if let Some(filter) = &mut custom
            && let Err(error) = filter.reload(device, gpu.surface_format(), &custom_layout, &vertex)
        {
            log::warn!("ReShade WGSL: {error:#}");
        }
        let qgr = QgrEffects::load(gpu, &layout, &vertex, &files, cloud_asset,
            batch, &live.layout);
        let cloud = (preview && !qgr.as_ref().is_some_and(QgrEffects::cloud_enabled))
            .then(|| {
                load("reshade_cloud.wgsl", "PreviewCloud")
                    .inspect_err(|error| log::warn!("Developer clouds unavailable: {error:#}"))
                    .ok()
            })
            .flatten();
        let snow = preview
            .then(|| {
                Snow::new(gpu, batch, water_mask.layout(), &files)
                    .inspect(|_| log::info!("ReShade WGSL: loaded ProceduralSnow"))
                    .inspect_err(|error| log::warn!("Procedural snow unavailable: {error:#}"))
                    .ok()
            })
            .flatten();
        ensure!(
            story_only || water.is_some() || laser.is_some() || qgr.is_some()
                || custom.as_ref().is_some_and(|filter| filter.pipeline.is_some())
                || cloud.is_some() || snow.is_some(),
            "no shader loaded"
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ReShade linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let tuning = Tuning {
            vxl_surface: false,
            vxl_mesh: false,
            weather: Default::default(),
            water: if preset && water.is_some() { 1.0 } else { 0.0 },
            water_speed: 1.0,
            water_threshold: default_water_threshold(),
            cloud: if QgrEffects::cloud_requested() && qgr.as_ref().is_some_and(QgrEffects::cloud_enabled) {
                1.0
            } else {
                0.0
            },
            cloud_speed: 1.0,
            snow_density: 0.0,
            snow_speed: default_snow_multiplier(),
            snow_direction: 0.0,
            snow_size: default_snow_multiplier(),
            snow_transparency: 0.0,
            snow_fade_seconds: default_snow_fade_seconds(),
            snow_color: ColorAdjustment::default(),
            laser: if preset && laser.is_some() { 1.0 } else { 0.0 },
            bloom: if qgr.as_ref().is_some_and(QgrEffects::bloom_enabled) { 1.0 } else { 0.0 },
        };
        Ok(Self {
            quality,
            layout,
            quad_layout: pipeline_layout,
            sampler,
            scratch: RefCell::new(None),
            story: Default::default(),
            atmosphere: Default::default(),
            filter_frame,
            clear_field: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("No local weather"),
                contents: bytemuck::bytes_of(&super::climate::Field::default()),
                usage: wgpu::BufferUsages::UNIFORM,
            }),
            water,
            water_mask,
            laser,
            laser_atlas: atlas.map(|(atlas, _)| atlas),
            cloud,
            snow,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            preview_ready: preview,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            wgsl_history: FilterHistory::new(),
            tuning,
            custom,
            live,
            model_surfaces: super::reshade_qgr::surfaces::Surfaces::new(device, batch),
            sunlight: sunlight::Sunlight::default(),
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            custom_layout,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            custom_vertex: vertex,
            qgr,
        })
    }

    pub(crate) fn prepare_water(
        &mut self,
        device: &wgpu::Device,
        target: &wgpu::Texture,
    ) -> Option<(&Self, &WaterRipples)> {
        self.water.as_mut()?.prepare(device, target);
        Some((self, self.water()?))
    }

    pub(crate) fn water(&self) -> Option<&WaterRipples> {
        self.water.as_ref().filter(|_| self.tuning.water > 0.0)
    }

    pub(crate) fn snow_visible(&self) -> bool {
        self.snow.is_some() && self.effective_snow().snow_visible()
    }

    pub(crate) fn custom_uses_water(&self) -> bool {
        self.selected()
            .is_some_and(|filter| filter.pipeline.is_some() && filter.options.water)
    }

    pub(crate) fn live_lighting(&self) -> bool {
        self.selected()
            .is_some_and(|filter| filter.pipeline.is_some() && filter.options.live_lighting)
    }

    pub(crate) fn custom_uses_elevation(&self) -> bool {
        self.weather_active()
            || self.sunlight.current.is_some()
            || self
                .selected()
                .is_some_and(|filter| filter.pipeline.is_some() && filter.options.elevation)
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn available(&self) -> [bool; 7] {
        let water = self.water.is_some();
        let cloud = self.cloud.is_some() || self.qgr.as_ref().is_some_and(QgrEffects::cloud_enabled);
        [
            water, water, water, cloud, cloud, self.laser.is_some(),
            self.qgr.as_ref().is_some_and(QgrEffects::bloom_enabled),
        ]
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn snow_available(&self) -> bool {
        self.snow.is_some()
    }

    pub(crate) fn bloom_emission(&self, name: &str, art: &crate::rules::art_data::ArtRegistry) -> Option<Emission> {
        self.qgr.as_ref().filter(|_| self.tuning.bloom > 0.0)?.emission(name, art)
    }

    pub(crate) fn needs_model_surfaces(&self, emitting: bool) -> bool {
        self.solar_lighting() || (emitting && self.indexed_bloom_enabled())
    }

    // Availability of a compiled pipeline alone does not mean that it
    // contributes a timing interval. Match the battlefield filter chain.
    pub(crate) fn has_battlefield_passes(&self, lasers: bool, emitting: bool) -> bool {
        (lasers && self.enabled(Stage::Laser))
            || self.needs_model_surfaces(emitting)
            || self.enabled(Stage::Custom)
            || self.snow_visible()
            || self.grade_light().is_some()
            || (self.tuning.cloud > 0. && self.enabled(Stage::Cloud))
            || self
                .qgr
                .as_ref()
                .is_some_and(|qgr| qgr.active(self.tuning, emitting))
    }

    pub(crate) fn visual_normals(&self) -> &wgpu::TextureView {
        &self.live.data.normals
    }

    pub(crate) fn visual_fields(&self, emitting: bool) -> Option<[wgpu::TextureView; 4]> {
        if !emitting || !self.indexed_bloom_enabled() {
            return None;
        }
        self.qgr.as_ref()?.visual_fields()
    }

    pub(crate) fn indexed_bloom_enabled(&self) -> bool {
        self.tuning.bloom > 0.0 && self.qgr.as_ref().is_some_and(QgrEffects::bloom_enabled)
    }

    pub(crate) fn snow_animating(&self) -> bool {
        self.snow_visible() && self.effective_snow().snow_speed > 0.0
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn active_wgsl(&self) -> Option<&str> {
        let filter = self.custom.as_ref()?;
        filter.pipeline.as_ref()?;
        filter.library_name.as_deref()
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn load_wgsl(
        &mut self, gpu: &GpuContext, directory: &Path, name: &str,
    ) -> Result<()> {
        let path = filter_path(directory, name).context("Invalid WGSL filename")?;
        if let Some(filter) = &mut self.custom && filter.path == path {
            return filter.reload(gpu.device(), gpu.surface_format(), &self.custom_layout, &self.custom_vertex);
        }
        let mut filter = CustomFilter::library(path, name, &self.wgsl_history);
        filter.reload(gpu.device(), gpu.surface_format(), &self.custom_layout, &self.custom_vertex)?;
        self.remember_wgsl();
        self.custom = Some(filter);
        Ok(())
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn reload_wgsl(&mut self, gpu: &GpuContext, batch: &BatchRenderer, dir: Option<&Path>) -> Result<bool> {
        let reloaded = self.reload_weather(gpu, batch, dir)?;
        let Some(filter) = &mut self.custom else { return Ok(reloaded) };
        filter.reload(gpu.device(), gpu.surface_format(), &self.custom_layout, &self.custom_vertex)?;
        Ok(true)
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    fn remember_wgsl(&mut self) {
        if let Some(filter) = &self.custom && let Some(name) = &filter.library_name {
            self.wgsl_history.insert(name.clone(), filter.values());
        }
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn save_wgsl_values(&self, directory: &Path) -> Result<()> {
        if let Some(name) = self.active_wgsl() && let Some(filter) = &self.custom {
            write_filter_values(directory, name, &filter.options.values())?;
        }
        Ok(())
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn disable_wgsl(&mut self) {
        self.remember_wgsl();
        self.custom = None;
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn wgsl_parameters(&self) -> &[super::reshade_wgsl::Parameter] {
        self.custom.as_ref().map_or(&[], |filter| &filter.options.parameters)
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn set_wgsl_parameter(&mut self, index: usize, fraction: f32) {
        if let Some(parameter) = self.custom.as_mut().and_then(|filter| filter.options.parameters.get_mut(index)) {
            parameter.set_fraction(fraction);
        }
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn reset_wgsl_parameters(&mut self) {
        if let Some(filter) = &mut self.custom {
            for parameter in &mut filter.options.parameters {
                parameter.value = parameter.default;
            }
        }
    }

    fn encode_custom(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        viewport: [u32; 4],
        batch: &BatchRenderer,
        water: Option<&wgpu::BindGroup>,
        seconds: f32,
        snapshot: Option<&wgpu::Texture>,
        clock: Option<([f32; 2], f32)>,
    ) {
        let Some(filter) = self.selected() else {
            return;
        };
        if filter.pipeline.is_none() {
            return;
        }
        let Some((times, speed)) = clock else { return };
        let mut quad = custom_quad(viewport);
        let parameters = filter.options.effect_parameters();
        for (slot, parameter) in quad.args.iter_mut().chain(quad.params[..2].iter_mut())
            .zip(parameters)
        {
            *slot = parameter.value;
        }
        quad.params[2..].copy_from_slice(&times);
        let uniforms = FilterUniforms {
            speed,
            extra_arg: parameters.get(6).map_or(0.0, |parameter| parameter.value),
            color: filter.options.color_adjustment(),
            ..Default::default()
        };
        let groups = (water.unwrap_or_else(|| self.water_mask.dry()), batch.camera_bind_group());
        self.encode(
            Stage::Custom, gpu, encoder, target, viewport, batch.camera_uniform(),
            seconds, &[quad], Some((groups.0, groups.1, uniforms, snapshot)),
        );
    }

    pub(crate) fn encode_battlefield(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        viewport: [u32; 4],
        water: Option<&wgpu::BindGroup>,
        seconds: f32,
        atlas: Option<&super::sprite_atlas::SpriteAtlas>,
        emitters: &[Emitter],
        batch: &BatchRenderer,
        depth: &wgpu::TextureView,
        surfaces: &[super::reshade_qgr::SurfaceDraw<'_>],
        terrain: Option<super::landscape::Receivers<'_>>,
    ) {
        let camera = batch.camera_uniform();
        if viewport[2] == 0 || viewport[3] == 0 {
            return;
        }
        // Advance once per submitted frame, before the glow pass borrows its inputs.
        let clock = self
            .selected_mut()
            .filter(|filter| filter.pipeline.is_some())
            .map(|filter| filter.clock.advance(seconds, filter.options.speed()));
        if self.needs_model_surfaces(!emitters.is_empty()) {
            self.live.resize_normals(gpu.device(), target.size());
        }
        let custom = |encoder: &mut wgpu::CommandEncoder, snapshot: Option<&wgpu::Texture>| {
            self.encode_custom(
                gpu, encoder, target, viewport, batch, water, seconds, snapshot, clock,
            );
            self.enabled(Stage::Custom)
        };
        let tuning = self.weather_tuning();
        if self.cloud.is_some() && tuning.cloud > 0.0 {
            let mut quad = custom_quad(viewport);
            quad.params = [tuning.cloud, tuning.cloud_speed, 0.0, 0.0];
            self.encode(Stage::Cloud, gpu, encoder, target, viewport, camera, seconds, &[quad], None);
        }
        if self.needs_model_surfaces(!emitters.is_empty()) {
            self.model_surfaces.encode(
                gpu.device(),
                encoder,
                batch,
                &self.live.data.normals,
                depth,
                viewport,
                surfaces,
                // A solar-only frame needs canopy coverage, not a second
                // material pass over all ground. Never change crown
                // occlusion when a flash appears or vanishes.
                terrain.and_then(|mut terrain| {
                    terrain.foliage_only = !(self.live_lighting()
                        || (!emitters.is_empty() && self.indexed_bloom_enabled()));
                    (!terrain.foliage_only || self.sunlight.current.is_some()).then_some(terrain)
                }),
            );
        }
        if let (Some(args), Some(mask)) = (self.sunlight.current, water) {
            let mut quad = custom_quad(viewport);
            quad.args = args;
            quad.params[0] = if self.sunlight.silhouettes { 1. } else { 0. };
            self.encode(
                Stage::Sunlight,
                gpu,
                encoder,
                target,
                viewport,
                camera,
                seconds,
                &[quad],
                Some((
                    mask,
                    batch.camera_bind_group(),
                    FilterUniforms::default(),
                    None,
                )),
            );
        }
        let Some(qgr) = self.qgr.as_ref().filter(|qgr| qgr.active(self.tuning, !emitters.is_empty())) else {
            custom(encoder, None);
            return;
        };
        let device = gpu.device();
        let scratch = self.scratch(device, target);
        let group = self.frame_group(device, &scratch, viewport, camera, seconds, false, FilterUniforms::default());
        let live = &self.live.data;
        qgr.encode(
            gpu, encoder, target, &scratch, &group, viewport, atlas, emitters, tuning,
            batch, &live.normals, &live.group, custom,
        );
    }

    fn pipeline(&self, stage: Stage) -> Option<&wgpu::RenderPipeline> {
        match stage {
            Stage::Sunlight => self.sunlight.pipeline.as_ref(),
            Stage::Laser => self.laser.as_ref().filter(|_| self.tuning.laser > 0.0),
            Stage::Grade => self.story.grade.as_ref(),
            Stage::Custom => self.selected()?.pipeline.as_ref(),
            Stage::Cloud => self.cloud.as_ref(),
            Stage::Ground | Stage::Atmosphere => self.atmosphere.pipeline(stage),
        }
    }

    pub(crate) fn encode_snow(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: [u32; 4],
        batch: &BatchRenderer,
        mask: Option<&wgpu::BindGroup>,
        seconds: f32,
    ) {
        if self.weather_active() {
            self.encode_weather(Stage::Atmosphere, gpu, encoder, target.texture(), viewport, batch, mask);
        } else {
            let tuning = self.effective_snow();
            if let Some(snow) = &mut self.snow {
                snow.encode(
                    gpu,
                    encoder,
                    target,
                    viewport,
                    batch,
                    mask.unwrap_or_else(|| self.water_mask.dry()),
                    seconds,
                    tuning,
                );
            }
        }
        self.encode_grade(gpu, encoder, target.texture(), viewport, batch, seconds);
    }

    pub(crate) fn enabled(&self, stage: Stage) -> bool {
        self.pipeline(stage).is_some()
    }

    pub(crate) fn encode(
        &self,
        stage: Stage,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        viewport: [u32; 4],
        camera: CameraUniform,
        seconds: f32,
        quads: &[Quad],
        custom_groups: Option<(&wgpu::BindGroup, &wgpu::BindGroup, FilterUniforms, Option<&wgpu::Texture>)>,
    ) {
        let [x, y, width, height] = viewport;
        if width == 0 || height == 0 || quads.is_empty() {
            return;
        }
        let Some(pipeline) = self.pipeline(stage) else {
            return;
        };
        let device = gpu.device();
        let snapshot = custom_groups.and_then(|groups| groups.3);
        let scratch = snapshot.cloned().unwrap_or_else(|| self.scratch(device, target));
        // The pipeline selects the frame layout even when no custom preset
        // is active. Map sunlight also needs binding 3 (a neutral field without weather).
        let uniforms = FilterUniforms {
            filter_frame: matches!(stage, Stage::Custom | Stage::Sunlight),
            ..custom_groups.map_or_else(FilterUniforms::default, |groups| groups.2)
        };
        let group = self.frame_group(device, &scratch, viewport, camera, seconds, false, uniforms);
        let laser_quads;
        let quads = if matches!(stage, Stage::Laser) {
            laser_quads = quads.iter().map(|quad| {
                let mut quad = *quad;
                quad.params[1] *= self.tuning.laser;
                quad
            }).collect::<Vec<_>>();
            &laser_quads
        } else {
            quads
        };
        let instances = quad_buffer(device, quads);
        if snapshot.is_none() && !matches!(stage, Stage::Sunlight) {
            encoder.copy_texture_to_texture(
                target.as_image_copy(),
                scratch.as_image_copy(),
                target.size(),
            );
        }
        let output = target.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ReShade battlefield"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let live = &self.live.data;
        pass.set_pipeline(pipeline);
        pass.set_scissor_rect(x, y, width, height);
        pass.set_bind_group(0, &group, &[]);
        if matches!(stage, Stage::Laser) && let Some(atlas) = &self.laser_atlas {
            pass.set_bind_group(1, &atlas.group, &[]);
        }
        if let Some((water, shroud, _, _)) = custom_groups {
            pass.set_bind_group(1, water, &[]);
            pass.set_bind_group(2, shroud, &[]);
            let aux = match stage {
                Stage::Ground | Stage::Atmosphere => self.atmosphere.group(),
                _ => &live.group,
            };
            pass.set_bind_group(3, aux, &[]);
        }
        pass.set_vertex_buffer(0, instances.slice(..));
        pass.draw(0..6, 0..quads.len() as u32);
    }

    fn scratch(&self, device: &wgpu::Device, target: &wgpu::Texture) -> wgpu::Texture {
        let extent = target.size();
        let mut scratch = self.scratch.borrow_mut();
        if scratch
            .as_ref()
            .is_none_or(|texture| texture.size() != extent || texture.format() != target.format())
        {
            *scratch = Some(device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ReShade color snapshot"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: target.format(),
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            }));
        }
        scratch.as_ref().expect("allocated for this extent").clone()
    }

    pub(super) fn frame_group(
        &self,
        device: &wgpu::Device,
        scratch: &wgpu::Texture,
        viewport: [u32; 4],
        camera: CameraUniform,
        seconds: f32,
        mixed_water: bool,
        uniforms: FilterUniforms,
    ) -> wgpu::BindGroup {
        let extent = scratch.size();
        let frame = Frame {
            target_time: [extent.width as f32, extent.height as f32, seconds, uniforms.speed],
            viewport: viewport.map(|value| value as f32),
            camera: [camera.camera_pos[0], camera.camera_pos[1], camera.zoom, if mixed_water { 1.0 } else { 0.0 }],
            extra_arg: uniforms.extra_arg,
            color: uniforms.color.lanes(),
        };
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ReShade frame"),
            contents: bytemuck::bytes_of(&frame),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let input = scratch.create_view(&Default::default());
        let entries = [
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&input),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.atmosphere.current_field().unwrap_or(&self.clear_field).as_entire_binding(),
                },
        ];
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ReShade"),
            layout: if uniforms.filter_frame { &self.filter_frame } else { &self.layout },
            entries: &entries[..if uniforms.filter_frame { 4 } else { 3 }],
        })
    }
}

pub(super) fn quad_buffer(device: &wgpu::Device, quads: &[Quad]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("ReShade quads"),
        contents: bytemuck::cast_slice(quads),
        usage: wgpu::BufferUsages::VERTEX,
    })
}

pub(super) fn create_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    layout: &wgpu::PipelineLayout,
    vertex: &wgpu::ShaderModule,
    source: &str,
    entry: &str,
) -> Result<wgpu::RenderPipeline> {
    make_pipeline(device, format, layout, vertex, source, entry, None)
}

fn make_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    layout: &wgpu::PipelineLayout,
    vertex: &wgpu::ShaderModule,
    source: &str,
    entry: &str,
    blend: Option<wgpu::BlendState>,
) -> Result<wgpu::RenderPipeline> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let fragment = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(entry),
        source: wgpu::ShaderSource::Wgsl(shader_source(source).into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some("main"),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Quad>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
            })],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &fragment,
            entry_point: Some(entry),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: if blend.is_some(){wgpu::ColorWrites::COLOR}else{wgpu::ColorWrites::ALL},
            })],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    if let Some(error) = block_on(scope.pop()) {
        return Err(error.into());
    }
    Ok(pipeline)
}

pub(super) fn pixel_corner(position: f32, camera: f32, zoom: f32) -> f32 {
    (position - camera + 0.5).floor() * zoom + if zoom == 1.0 { 0.0 } else { 0.015625 }
}

pub(crate) fn visible_laser_quad(
    effects: &Effects,
    draw: LaserDraw,
    camera: CameraUniform,
    mask: Option<&super::impact::ImpactMask>,
) -> Option<Quad> {
    let mut quad = laser_quad(draw, camera)?;
    if let Some(atlas) = &effects.laser_atlas {
        atlas.resolve(&mut quad, draw.material, camera.zoom);
    }
    if let Some(mask) = mask {
        quad.params[1] *= mask.trim(&mut quad.args, camera.zoom);
    }
    (quad.params[1] > 0.).then_some(quad)
}

pub(crate) fn laser_quad(draw: LaserDraw, camera: CameraUniform) -> Option<Quad> {
    if draw.duration <= 0 || draw.age >= draw.duration {
        return None;
    }
    let project = |p: crate::sim::projectile::ProjectileCoord| {
        let (x, y) = crate::util::lepton::absolute_leptons_to_screen(p.x, p.y, p.z);
        [
            pixel_corner(x, camera.camera_pos[0], camera.zoom),
            pixel_corner(y, camera.camera_pos[1], camera.zoom),
        ]
    };
    let [x1, y1] = project(draw.from);
    let [x2, y2] = project(draw.to);
    if [x1, y1] == [x2, y2] {
        return None;
    }
    let radius = (draw.width as f32 + 5.0).clamp(6.0, 24.0) * camera.zoom;
    Some(Quad {
        bounds: [
            x1.min(x2) - radius,
            y1.min(y2) - radius,
            (x2 - x1).abs() + 2.0 * radius,
            (y2 - y1).abs() + 2.0 * radius,
        ],
        args: [x1, y1, x2, y2],
        params: [
            radius,
            // Bloom, 3D spill and distortion all use this envelope. Refreshing
            // a sustained beam resets its expiry timer, not its brightness.
            if draw.tracking {
                1.0
            } else {
                (1.0 - draw.age as f32 / draw.duration as f32).clamp(0.0, 1.0)
            },
            0.0,
            0.0,
        ],
    })
}

pub(crate) fn custom_quad(viewport: [u32; 4]) -> Quad {
    Quad {
        bounds: viewport.map(|value| value as f32),
        args: [0.0; 4],
        params: [0.0; 4],
    }
}

#[cfg(all(test, tests_render_a_r))]
mod tests {
    use super::{CustomFilter, RenderPreset, block_on, filter_path, pipeline_parts, shader_source, wgsl_files};

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    #[ignore = "requires a wgpu adapter and the packaged building depth textures"]
    fn story_grade_follows_weather_and_releases_the_viewport_between_shots() {
        use super::{BatchRenderer, Effects, GpuContext};
        use crate::render::climate::{Climate, Mode};
        use crate::render::frame_readback::PendingTextureReadback;
        use crate::sim::gameplay_sdk::scene::{Lighting, Scene};

        let gpu = GpuContext::new_offscreen((96, 64), wgpu::Backends::PRIMARY).unwrap();
        let device = gpu.device();
        let batch = BatchRenderer::new(&gpu);
        let root = Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
        let mut fx = Effects::for_story(&gpu, &batch, root).unwrap();
        let mut climate = Climate::new(None);
        let scene = Scene::default();
        let light = Lighting {
            ambient: 0.88,
            tint: -0.35,
            ..Default::default()
        };
        let format = gpu.surface_format();
        // Issue and read back the draw, including its bind groups. Replacing
        // the target at equal and different sizes also exercises scratch reuse.
        let mut draw = |tick, width: u32, weather, shot: Option<Lighting>| {
            fx.edit_tuning(|t| {
                t.weather
                    .choose(if weather { Mode::Blizzard } else { Mode::Off })
            });
            fx.environment(&gpu, &batch, root, &mut climate, tick, 0.5, None, None);
            assert_eq!(fx.weather_active(), weather);
            fx.set_scene(&gpu, &batch, root, shot.map(|v| (&scene, 0., v)));
            let target = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Story viewport"),
                size: wgpu::Extent3d {
                    width,
                    height: 64,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let view = target.create_view(&Default::default());
            let mut encoder = device.create_command_encoder(&Default::default());
            drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.5,
                            g: 0.5,
                            b: 0.5,
                            a: 1.,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
            fx.encode_snow(
                &gpu,
                &mut encoder,
                &view,
                [8, 8, width - 16, 48],
                &batch,
                None,
                1.,
            );
            let read =
                PendingTextureReadback::encode(device, &mut encoder, &target, format, width, 64)
                    .unwrap();
            let submission = gpu.queue().submit([encoder.finish()]);
            let pixels = read
                .finish(device, submission, std::time::Duration::from_secs(30))
                .unwrap();
            assert!((64..=220).contains(&pixels[0]));
            let center = 4 * (width as usize * 32 + 32);
            let rgb = &pixels[center..center + 3];
            if let Some(v) = shot {
                if v.fade == 1. {
                    assert_eq!(rgb, [255; 3]);
                } else {
                    assert!(rgb[0] > rgb[1] && rgb[1] > rgb[2], "BGRA readback {rgb:?}");
                }
            } else {
                assert_eq!(rgb, &pixels[..3]);
            }
        };
        let flash = Lighting { fade: 1., ..light };
        draw(150, 80, false, Some(light));
        draw(151, 80, true, Some(flash));
        draw(152, 96, false, Some(light));
        draw(153, 80, true, Some(flash));
        draw(154, 80, false, None);
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    #[ignore = "requires a wgpu adapter and the packaged building depth textures"]
    fn map_sunlight_submits_its_first_frame_without_a_filter_preset() {
        use super::{BatchRenderer, Effects, GpuContext};
        let gpu = GpuContext::new_offscreen((80, 64), wgpu::Backends::PRIMARY).unwrap();
        let device = gpu.device();
        let batch = BatchRenderer::new(&gpu);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut fx = Effects::for_story(&gpu, &batch, Some(root)).unwrap();
        let sun = [0.6, -0.4, 0.8, 1.0];
        fx.prepare_sun(&gpu, Some(sun));
        assert_eq!(fx.map_sun(), Some(sun));
        let make = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Map sunlight regression"),
                size: wgpu::Extent3d {
                    width: 80,
                    height: 64,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
                view_formats: &[],
            })
        };
        let scene = make(gpu.surface_format(), wgpu::TextureUsages::COPY_SRC);
        let depth = make(
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::empty(),
        );
        let water = fx.water_mask.dry().clone();
        let mut encoder = device.create_command_encoder(&Default::default());
        // Creating the shader alone cannot catch an incompatible group on draw.
        fx.encode_battlefield(
            &gpu,
            &mut encoder,
            &scene,
            [0, 0, 80, 64],
            Some(&water),
            0.,
            None,
            &[],
            &batch,
            &depth.create_view(&Default::default()),
            &[],
            None,
        );
        gpu.queue().submit([encoder.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    #[ignore = "requires a wgpu adapter; run explicitly"]
    fn solar_filter_requests_model_normals_without_bloom_or_emitters() {
        use super::{BatchRenderer, Effects, GpuContext};
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(super::WGSL_FOLDER);
        std::fs::create_dir(&folder).unwrap();
        let name = "LiveBuildingLight.wgsl";
        std::fs::write(folder.join(name), include_str!("../../RenderFilters/LiveBuildingLight.wgsl")).unwrap();
        let gpu = GpuContext::new_offscreen((80, 64), wgpu::Backends::PRIMARY).unwrap();
        let batch = BatchRenderer::new(&gpu);
        let mut fx = Effects::load_for_developer(&gpu, &batch, Some(dir.path())).unwrap();
        fx.tuning.bloom = 0.;
        fx.tuning.cloud = 0.;
        fx.tuning.snow_density = 0.;
        fx.load_wgsl(&gpu, dir.path(), name).unwrap();
        assert!(fx.has_battlefield_passes(false, false));
        assert!(fx.needs_model_surfaces(false));
        fx.disable_wgsl();
        assert!(!fx.needs_model_surfaces(false));
        assert!(!fx.needs_model_surfaces(true));
        assert!(!fx.has_battlefield_passes(false, false));
        assert!(!fx.has_battlefield_passes(false, true));
        fx.tuning.bloom = 1.;
        assert!(!fx.has_battlefield_passes(false, false));
        assert!(fx.has_battlefield_passes(false, true));
    }

    #[test]
    #[ignore = "requires a wgpu adapter; run explicitly"]
    fn invalid_optional_shaders_leave_bloom_and_model_lighting_available() {
        use super::{BatchRenderer, Effects, GpuContext};
        let dir = tempfile::tempdir().unwrap();
        let core = dir.path().join(super::WGSL_FOLDER).join("Core");
        std::fs::create_dir_all(&core).unwrap();
        for name in ["reshade_preset.wgsl", "reshade_snow.wgsl", "reshade_water_mask.wgsl",
                     "reshade_qgr_cloud.wgsl", "reshade_cloud.wgsl"] {
            std::fs::write(core.join(name), "invalid WGSL").unwrap();
        }
        let gpu = GpuContext::new_offscreen((80, 64), wgpu::Backends::PRIMARY).unwrap();
        let batch = BatchRenderer::new(&gpu);
        let mut fx = Effects::load_for_developer(&gpu, &batch, Some(dir.path())).unwrap();
        fx.tuning.bloom = 1.;
        assert!(fx.snow.is_none() && fx.water.is_none() && fx.laser.is_none());
        assert!(fx.indexed_bloom_enabled() && fx.needs_model_surfaces(true));
    }

    #[test]
    fn old_snow_presets_keep_their_density_and_speed() {
        let preset: RenderPreset = serde_json::from_value(serde_json::json!({
            "water": 0.5, "water_speed": 1.0, "water_edge": 1.0,
            "cloud": 0.5, "cloud_speed": 1.0, "snow_density": 1.2, "snow_speed": 0.8,
        })).unwrap();
        assert_eq!(preset.bloom, 1.0);
        assert_eq!(preset.snow_density, 1.2);
        assert_eq!(preset.snow_speed, 0.8);
        assert_eq!(preset.snow_direction, 0.0);
        assert_eq!(preset.snow_size, 1.0);
        assert_eq!(preset.snow_transparency, 0.0);
        assert_eq!(preset.snow_fade_seconds, 0.5);
        assert_eq!(preset.snow_color.lanes(), [1.0, 0.0, 1.0]);
        assert_eq!(preset.water_threshold, 0.35);
        assert!(!preset.vxl_surface && !preset.vxl_mesh);
        assert_eq!(preset.wgsl_filter, None);
        assert!(preset.wgsl_values.is_empty());
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn filter_edits_preserve_startup_choice_and_other_controls() {
        use super::{ShaderOptions, write_filter_values, write_preset};
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        let rain = "rain.wgsl";
        let moon = "dappled-moonlight.wgsl";
        let rain_source = include_str!("../../RenderFilters/rain.wgsl");
        let adjusted = [("speed".to_owned(), 2.25), ("color_hue".to_owned(), -70.)].into();
        write_filter_values(dir, rain, &adjusted).unwrap();
        let mut preset = RenderPreset::read(dir).unwrap();
        assert!(preset.wgsl_filter.is_none());
        assert_eq!(preset.wgsl_history[rain], adjusted);

        // A legacy startup selection keeps its own speed when a different
        // filter edits the same ID during preview.
        preset.wgsl_filter = Some(moon.into());
        preset.wgsl_values.insert("speed".into(), 0.31);
        preset.bloom = 0.73;
        preset.vxl_surface = true;
        write_preset(dir, &preset).unwrap();
        write_filter_values(dir, rain, &adjusted).unwrap();
        let mut preset = RenderPreset::read(dir).unwrap();
        assert_eq!(preset.wgsl_filter.as_deref(), Some(moon));
        assert_eq!(preset.bloom, 0.73);
        assert!(preset.vxl_surface);
        let history = preset.take_history();
        let restored = CustomFilter::library(dir.join(rain), rain, &history);
        let options = ShaderOptions::read(rain_source, &restored.saved).unwrap();
        assert_eq!(options.speed(), 2.25);
        assert_eq!(options.color_adjustment().hue, -70.);
        assert_eq!(history[moon]["speed"], 0.31);

        let defaults = ShaderOptions::read(rain_source, &Default::default()).unwrap().values();
        write_filter_values(dir, rain, &defaults).unwrap();
        write_filter_values(dir, moon, &[("speed".to_owned(), 0.56)].into()).unwrap();
        let mut preset = RenderPreset::read(dir).unwrap();
        assert_eq!(preset.wgsl_values["speed"], 0.56);
        assert_eq!(preset.take_history()[rain], defaults);
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    #[ignore = "requires a wgpu adapter; run explicitly"]
    fn wgsl_history_survives_disable_switch_reset_and_restart() {
        use super::{BatchRenderer, Effects, GpuContext};
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        let rain = "rain.wgsl";
        let fog = "volumetric-fog.wgsl";
        let folder = dir.join(super::WGSL_FOLDER);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join(rain), include_str!("../../RenderFilters/rain.wgsl")).unwrap();
        std::fs::write(folder.join(fog), include_str!("../../RenderFilters/volumetric-fog.wgsl")).unwrap();
        let gpu = GpuContext::new_offscreen((80, 64), wgpu::Backends::PRIMARY).unwrap();
        let batch = BatchRenderer::new(&gpu);
        let start = || Effects::load_for_developer(&gpu, &batch, Some(dir)).unwrap();
        let values = |fx: &Effects| fx.custom.as_ref().unwrap().options.values();

        let mut fx = start();
        fx.load_wgsl(&gpu, dir, rain).unwrap();
        fx.set_wgsl_parameter(1, 0.75);
        fx.set_wgsl_parameter(7, 0.25);
        let adjusted = values(&fx);
        assert_eq!(adjusted["speed"], 2.25);
        assert_eq!(adjusted["color_hue"], -90.);
        fx.save_wgsl_values(dir).unwrap();
        fx.disable_wgsl();
        assert!(fx.active_wgsl().is_none());
        fx.load_wgsl(&gpu, dir, rain).unwrap();
        assert_eq!(values(&fx), adjusted);
        fx.load_wgsl(&gpu, dir, fog).unwrap();
        fx.set_wgsl_parameter(5, 0.5);
        fx.save_wgsl_values(dir).unwrap();
        assert_eq!(values(&fx)["speed"], 1.5);
        assert!(fx.load_wgsl(&gpu, dir, "missing.wgsl").is_err());
        assert_eq!(fx.active_wgsl(), Some(fog));
        fx.load_wgsl(&gpu, dir, rain).unwrap();
        assert_eq!(values(&fx), adjusted);
        fx.disable_wgsl();
        fx.save_preset(dir).unwrap();
        drop(fx);

        let mut fx = start();
        assert!(fx.active_wgsl().is_none());
        fx.load_wgsl(&gpu, dir, rain).unwrap();
        assert_eq!(values(&fx), adjusted);
        fx.reset_wgsl_parameters();
        fx.save_wgsl_values(dir).unwrap();
        drop(fx);
        let mut fx = start();
        fx.load_wgsl(&gpu, dir, rain).unwrap();
        assert_eq!(values(&fx)["speed"], 1.);
        assert_eq!(values(&fx)["color_hue"], 0.);
        fx.load_wgsl(&gpu, dir, fog).unwrap();
        assert_eq!(values(&fx)["speed"], 1.5);
    }

    #[test]
    fn rain_shader_sliders_restore_by_id_and_use_independent_impact_time() {
        use super::super::reshade_wgsl::{ShaderClock, ShaderOptions};
        let source = include_str!("../../RenderFilters/rain.wgsl");
        let values = [
            ("speed".to_owned(), 2.0),
            ("fade".to_owned(), 6.0),
            ("color_hue".to_owned(), 210.0),
            ("color_brightness".to_owned(), 0.6),
        ].into();
        let options = ShaderOptions::read(source, &values).unwrap();
        assert!(options.water);
        assert_eq!(options.effect_parameters().len(), 6);
        assert_eq!(options.parameters.len(), 9);
        assert_eq!(options.speed(), 2.0);
        assert_eq!(options.values()["fade"], 2.0);
        assert_eq!(options.color_adjustment().lanes(), [1.0, 180.0, 0.6]);
        assert_eq!(options.values()["color_hue"], 180.0);
        let mut clock = ShaderClock::default();
        clock.advance(3.0, options.speed());
        assert_eq!(clock.advance(4.0, options.speed()), ([2.0, 1.0], 2.0));
        assert_eq!(clock.advance(5.0, 0.0), ([2.0, 1.0], 2.0));
    }

    #[test]
    fn wgsl_library_lists_only_shader_files_in_name_order() {
        let directory = tempfile::tempdir().unwrap();
        assert!(wgsl_files(directory.path()).unwrap().is_empty());
        for name in ["zebra.wgsl", "Amber.WGSL", "水色.wgsl"] {
            std::fs::write(filter_path(directory.path(), name).unwrap(), "").unwrap();
        }
        let folder = directory.path().join(super::WGSL_FOLDER);
        std::fs::write(folder.join("notes.txt"), "").unwrap();
        std::fs::create_dir(folder.join("nested.wgsl")).unwrap();
        assert_eq!(wgsl_files(directory.path()).unwrap(), ["Amber.WGSL", "zebra.wgsl", "水色.wgsl"]);
        for name in ["", "../outside.wgsl", "nested/file.wgsl", "nested\\file.wgsl", "C:outside.wgsl"] {
            assert!(filter_path(directory.path(), name).is_none());
        }
    }

    #[test]
    #[ignore = "requires a wgpu adapter; run explicitly"]
    fn wgsl_reload_replaces_pipeline_only_after_validation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("test.wgsl");
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, _) = block_on(adapter.request_device(&Default::default())).unwrap();
        let (_, layout, vertex) = pipeline_parts(&device);
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;
        let mut filter = CustomFilter::new(path, Some("test.wgsl".into()));
        let sample = include_str!("../../RenderFilters/grayscale.wgsl");
        std::fs::write(&filter.path, sample).unwrap();
        filter.reload(&device, format, &layout, &vertex).unwrap();
        let initial = filter.pipeline.clone();
        std::fs::write(&filter.path, "invalid WGSL").unwrap();
        assert!(filter.reload(&device, format, &layout, &vertex).is_err());
        assert_eq!(filter.pipeline, initial);
        std::fs::write(&filter.path, sample.replace("0.2126", "0.3")).unwrap();
        filter.reload(&device, format, &layout, &vertex).unwrap();
        assert_ne!(filter.pipeline, initial);
    }

    #[test]
    fn wgsl_battlefield_entries_validate() {
        let embers = super::custom_fragment(include_str!("../../RenderFilters/battlefield-embers.wgsl"));
        let petals = super::custom_fragment(include_str!("../../RenderFilters/cherry-blossoms.wgsl"));
        let moon = super::custom_fragment(include_str!("../../RenderFilters/dappled-moonlight.wgsl"));
        let guide = include_str!("../../docs/zh-CN/reshade-wgsl.md");
        let (_, sample) = guide.split_once("~~~wgsl").expect("WGSL example");
        let (sample, _) = sample.split_once("~~~").expect("end of WGSL example");
        for (body, entries) in [
            (include_str!("../../RenderFilters/Core/reshade_qgr_cloud.wgsl"), &["CloudMapMag"][..]),
            (include_str!("../../RenderFilters/Core/reshade_cloud.wgsl"), &["PreviewCloud"][..]),
            (include_str!("reshade_quad.wgsl"), &["main"][..]),
            (include_str!("../../RenderFilters/Core/reshade_preset.wgsl"), &["BlitLaser"][..]),
            (
                concat!(
                    include_str!("../../RenderFilters/Core/reshade_water_mask.wgsl"),
                    include_str!("../../RenderFilters/Core/reshade_water.wgsl")
                ),
                &["WaterRippleHorizontal", "WaterRippleVertical"][..],
            ),
            (
                include_str!("reshade_qgr.wgsl"),
                &[
                    "IndexedEmit",
                    "BeamEmit",
                    "BloomHorizontal",
                    "BloomVertical",
                    "SpillHorizontal",
                    "SpillVertical",
                ][..],
            ),
            (
                concat!(
                    include_str!("reshade_filter.wgsl"),
                    "\n",
                    include_str!("building_receiver.wgsl"),
                    "\n",
                    include_str!("column_trace.wgsl"),
                    "\n",
                    include_str!("beam_illumination.wgsl"),
                    "\n",
                    include_str!("animation_spill.wgsl"),
                ),
                &[
                    "IndexedNeoBloom",
                ][..],
            ),
            (
                concat!(
                    include_str!("../../RenderFilters/Core/reshade_water_mask.wgsl"),
                    include_str!("../../RenderFilters/Core/reshade_qgr_water.wgsl")
                ),
                &["QgrWaterHorizontal", "QgrWaterVertical"][..],
            ),
            (sample, &["main"][..]),
            (concat!(include_str!("reshade_filter.wgsl"), "\n", include_str!("../../RenderFilters/rain.wgsl")), &["main"][..]),
            (concat!(include_str!("reshade_filter.wgsl"), "\n", include_str!("../../RenderFilters/LiveBuildingLight.wgsl")), &["main"][..]),
            (embers.as_str(), &["main"][..]),
            (petals.as_str(), &["main"][..]),
            (moon.as_str(), &["main"][..]),
            (concat!(include_str!("reshade_filter.wgsl"), "\n", include_str!("../../RenderFilters/sandstorm.wgsl")), &["main"][..]),
            (
                concat!(
                    include_str!("reshade_filter.wgsl"),
                    "\n",
                    include_str!("../../RenderFilters/volumetric-fog.wgsl")
                ),
                &["main"][..],
            ),
        ] {
            let source = shader_source(body);
            let module = naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|error| panic!("{}: {error:#}", entries[0]));
            let actual: Vec<_> = module
                .entry_points
                .iter()
                .map(|entry| entry.name.as_str())
                .collect();
            assert_eq!(actual, entries);
        }
    }
}
