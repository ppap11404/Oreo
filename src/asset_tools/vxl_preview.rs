//! Eight compass facings using the same CPU part rasterizer as the game.
use std::{fs::File, io::Read, path::Path};

use crate::asset_tools::canvas::Rgba;
use crate::assets::{
    asset_manager::{AssetManager, MediaArchiveMode},
    hva_file::HvaFile,
    pal_file::Palette,
    vpl_file::VplFile,
    vxl_file::VxlFile,
};
use crate::map::lighting::{
    LightingConfig, build_cell_light_grid_from_heights_and_units_with_detail, normal_profile_units,
};
use crate::render::{
    unit_atlas::composite_vxl_layers,
    vxl_raster::{VxlLightOverride, VxlLighting, VxlRenderParams, render_vxl},
};
use crate::rules::{
    color_scheme::parse_color_schemes,
    house_colors::{HouseColorIndex, HouseColorRamps},
    ini_parser::IniFile,
    voxel_frame_catalog::{VxlLayer, voxel_gun_basename},
};
use crate::util::config::VoxelLightConfig;
use anyhow::{Context, Result, ensure};

pub const FACINGS: [(u8, &str); 8] = [
    (0, "N"),
    (32, "NE"),
    (64, "E"),
    (96, "SE"),
    (128, "S"),
    (160, "SW"),
    (192, "W"),
    (224, "NW"),
];
const MAX_FILE_BYTES: u64 = 64 << 20;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum MapTime {
    #[default]
    Day,
    Dusk,
    Night,
}

impl MapTime {
    fn tint(self) -> [f32; 3] {
        let (ambient, [red, green, blue]) = match self {
            Self::Day => return [1.0; 3],
            Self::Dusk => (0.80, [1.0, 0.86, 0.69]),
            Self::Night => (0.58, [0.60, 0.76, 1.0]),
        };
        let config = LightingConfig {
            ambient,
            red,
            green,
            blue,
            ..Default::default()
        };
        // The map lighting code reserves (0, 0) as a neutral cell.
        let cell = (1, 1);
        let grid = build_cell_light_grid_from_heights_and_units_with_detail(
            [(cell, 0)],
            normal_profile_units(&config).into(),
            2,
        );
        grid.body_tint_at(cell, 0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewLighting {
    pub map: MapTime,
    pub ts_diffuse: bool,
    pub intensity: u16,
    /// Rotation from the selected game's default direction, in voxel camera space.
    pub azimuth: i16,
    pub elevation: i16,
}

impl Default for PreviewLighting {
    fn default() -> Self {
        Self {
            map: MapTime::Day,
            ts_diffuse: false,
            intensity: 100,
            azimuth: 0,
            elevation: 0,
        }
    }
}

impl PreviewLighting {
    pub fn changes_source(self) -> bool {
        self.ts_diffuse || self.light_config() != VoxelLightConfig::default()
    }

    pub fn to_toml(self) -> String {
        format!(
            "[graphics]\nts_voxel_lighting = {}\n\n{}",
            self.ts_diffuse,
            self.light_config().to_toml()
        )
    }

    fn light_config(self) -> VoxelLightConfig {
        VoxelLightConfig {
            intensity_percent: self.intensity,
            azimuth_offset_deg: self.azimuth,
            elevation_offset_deg: self.elevation,
        }
    }
}

/// Make a lighting lookup for loose models that have no VPL. Entry zero is
/// reserved for transparency and is excluded from the nearest-colour search.
fn approximate_vpl(palette: &Palette) -> Result<VplFile> {
    const PAGES: u32 = 32;
    let rgb: Vec<[i32; 3]> = (0..=255)
        .map(|i| {
            let color = palette.color(i);
            [color.r, color.g, color.b].map(i32::from)
        })
        .collect();
    let mut data = vec![0; 16 + 768];
    data[8..12].copy_from_slice(&PAGES.to_le_bytes());
    for page in 0..PAGES as i32 {
        // Page 16 is neutral. The low pages provide ambient light and the
        // high pages brighten the base palette before quantization.
        let brightness = 40 + page * 60 / 16;
        data.push(0);
        for color in &rgb[1..] {
            let target = color.map(|c| (c * brightness / 100).min(255));
            let nearest = rgb.iter().enumerate().skip(1).min_by_key(|(_, sample)| {
                let [r, g, b] = **sample;
                (r - target[0]).pow(2) + (g - target[1]).pow(2) + (b - target[2]).pow(2)
            });
            data.push(nearest.map_or(1, |(index, _)| index as u8));
        }
    }
    VplFile::from_bytes(&data).context("生成预览调色板光照")
}

struct Part {
    vxl: VxlFile,
    hva: Option<HvaFile>,
}

struct TurretVariant {
    number: u8,
    parts: Result<Vec<Part>>,
}

pub struct VoxelPreview {
    pub name: String,
    pub has_body_hva: bool,
    pub has_lighting: bool,
    pub uses_embedded_palette: bool,
    body: Part,
    turrets: Vec<TurretVariant>,
    palette: Palette,
    vpl: Option<VplFile>,
    colors: Option<(HouseColorRamps, usize)>,
}

pub struct FacingImage {
    pub image: Rgba,
    pub origin: [i32; 2],
}

pub fn open_game_data() -> Result<AssetManager> {
    let (dir, _) = super::root::resolve_ra2_dir(None).map_err(anyhow::Error::msg)?;
    AssetManager::new(&dir, MediaArchiveMode::STOCK_DIGITAL)
        .with_context(|| format!("Open game archives at {}", dir.display()))
}

fn read_loose(path: &Path) -> Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("Open {}", path.display())),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_FILE_BYTES,
        "{} exceeds 64 MiB",
        path.display()
    );
    Ok(Some(bytes))
}

impl VoxelPreview {
    pub fn from_file(path: &Path, assets: Option<&AssetManager>) -> Result<Self> {
        let stem = path
            .file_stem()
            .and_then(|name| name.to_str())
            .context("Invalid VXL filename")?;
        let parent = path.parent().context("VXL folder is missing")?;
        let body =
            read_loose(path)?.with_context(|| format!("File not found: {}", path.display()))?;
        Self::load(
            stem,
            body,
            |name| read_loose(&parent.join(name)),
            assets,
            |name| read_loose(&parent.join(name)),
        )
    }

    pub fn from_archive(name: &str, assets: &AssetManager) -> Result<Self> {
        let name = name.trim();
        let path = Path::new(name);
        ensure!(
            !name.is_empty() && path.file_name().and_then(|stem| stem.to_str()) == Some(name),
            "输入 GTNK 等游戏素材名，或用“打开 VXL”选择文件"
        );
        let stem = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("vxl"))
        {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .context("Invalid asset name")?
        } else {
            name
        };
        let find = |name: &str| -> Result<Option<Vec<u8>>> {
            let Some(asset) = super::locate::locate(assets, name) else {
                return Ok(None);
            };
            ensure!(
                asset.bytes.len() as u64 <= MAX_FILE_BYTES,
                "{name} exceeds 64 MiB"
            );
            Ok(Some(asset.bytes.to_vec()))
        };
        let vxl_name = format!("{stem}.vxl");
        let body =
            find(&vxl_name)?.with_context(|| format!("Game archives do not contain {vxl_name}"))?;
        Self::load(stem, body, find, Some(assets), |_| Ok(None))
    }

    fn load(
        stem: &str,
        body: Vec<u8>,
        part_file: impl Fn(&str) -> Result<Option<Vec<u8>>>,
        assets: Option<&AssetManager>,
        sidecar: impl Fn(&str) -> Result<Option<Vec<u8>>>,
    ) -> Result<Self> {
        let parse_part = |name: &str, bytes: &[u8]| -> Result<Part> {
            let vxl = VxlFile::from_bytes(bytes).with_context(|| format!("Read {name}.vxl"))?;
            let hva = part_file(&format!("{name}.hva"))?
                .map(|data| HvaFile::from_bytes(&data))
                .transpose()
                .with_context(|| format!("Read {name}.hva"))?
                .filter(|hva| hva.frame_count > 0);
            Ok(Part { vxl, hva })
        };
        let body_part = parse_part(stem, &body)?;
        let load_guns = |number| -> Result<Vec<Part>> {
            let mut parts = Vec::new();
            for layer in [VxlLayer::Turret, VxlLayer::Barrel] {
                let name = voxel_gun_basename(stem, layer, i32::from(number));
                if let Some(bytes) = part_file(&format!("{name}.vxl"))? {
                    parts.push(parse_part(&name, &bytes)?);
                }
            }
            Ok(parts)
        };
        let mut turrets = Vec::new();
        // Native slots are 0..17. In the viewer a missing slot can be
        // skipped, so loose files can preview an incomplete set.
        for number in 0..18 {
            let parts = load_guns(number);
            if let Ok(parts) = &parts
                && parts.is_empty()
            {
                continue;
            }
            turrets.push(TurretVariant { number, parts });
        }
        let data = |name: &str| -> Result<Option<Vec<u8>>> {
            Ok(sidecar(name)?.or_else(|| assets.and_then(|assets| assets.get(name))))
        };
        let palette = match sidecar(&format!("{stem}.pal"))? {
            Some(palette) => Some(palette),
            None => data("unittem.pal")?,
        };
        let uses_embedded_palette = palette.is_none();
        let palette = match palette {
            Some(bytes) => Palette::from_bytes(&bytes).context("Read unit palette")?,
            None => {
                let embedded = VxlFile::embedded_palette(&body)
                    .context("找不到调色板，请配置游戏数据或在 VXL 旁放置同名 .pal 文件")?;
                Palette::from_rgb(|index| embedded[usize::from(index)])
            }
        };
        let vpl = data("voxels.vpl")?
            .map(|bytes| VplFile::from_bytes(&bytes))
            .transpose()
            .context("Read voxels.vpl")?;
        let colors = assets
            .and_then(|assets| {
                assets
                    .get("rulesmd.ini")
                    .or_else(|| assets.get("rules.ini"))
            })
            .and_then(|bytes| IniFile::from_bytes(&bytes).ok())
            .map(|rules| parse_color_schemes(&rules))
            .filter(|schemes| !schemes.is_empty())
            .map(|schemes| (HouseColorRamps::from_schemes(&schemes), schemes.len()));
        Ok(Self {
            name: stem.to_owned(),
            has_body_hva: body_part.hva.is_some(),
            body: body_part,
            turrets,
            palette,
            has_lighting: vpl.is_some(),
            uses_embedded_palette,
            vpl,
            colors,
        })
    }

    pub fn color_count(&self) -> usize {
        self.colors.as_ref().map_or(0, |(_, count)| *count)
    }

    pub fn turret_numbers(&self) -> impl Iterator<Item = u8> + '_ {
        self.turrets.iter().map(|variant| variant.number)
    }

    pub fn default_turret(&self) -> Option<u8> {
        self.turrets
            .iter()
            .find(|variant| variant.parts.is_ok())
            .map(|variant| variant.number)
    }

    fn parts(&self, turret: Option<u8>) -> Result<impl Iterator<Item = &Part> + Clone> {
        let guns = match turret {
            Some(number) => self
                .turrets
                .iter()
                .find(|variant| variant.number == number)
                .with_context(|| format!("找不到炮塔 {number}"))?
                .parts
                .as_ref()
                .map_err(|error| anyhow::anyhow!("{error:#}"))?
                .as_slice(),
            None => &[],
        };
        Ok(std::iter::once(&self.body).chain(guns))
    }

    pub fn frame_count(&self, turret: Option<u8>) -> Result<u32> {
        Ok(self
            .parts(turret)?
            .filter_map(|part| part.hva.as_ref())
            .map(|hva| hva.frame_count)
            .max()
            .unwrap_or(1))
    }

    pub fn swatch(&self, index: u8) -> Option<[u8; 3]> {
        let (ramps, count) = self.colors.as_ref()?;
        if index as usize >= *count { return None; }
        let color = ramps.ramp(HouseColorIndex(index))[5];
        Some([color.r, color.g, color.b])
    }

    pub fn render(
        &self, frame: u32, house: Option<u8>, lighting: PreviewLighting, turret: Option<u8>,
    ) -> Result<Vec<FacingImage>> {
        Ok(self.render_views(frame, house, lighting, turret, false)?.0)
    }

    /// Both images share one raster and one set of offsets. This keeps the
    /// comparison registered across facings, HVA frames and gun changes.
    pub fn render_views(
        &self,
        frame: u32,
        house: Option<u8>,
        lighting: PreviewLighting,
        turret: Option<u8>,
        surface: bool,
    ) -> Result<(Vec<FacingImage>, Vec<FacingImage>)> {
        let parts = self.parts(turret)?;
        let palette = match (house, &self.colors) {
            (Some(index), Some((ramps, _))) => self
                .palette
                .with_house_colors(ramps.ramp(HouseColorIndex(index))),
            _ => self.palette.clone(),
        };
        let light_config = lighting.light_config();
        let (shading, preview_light) = if lighting.ts_diffuse {
            (
                VxlLighting::Diffuse,
                Some(VxlLightOverride::tiberian_sun(light_config)),
            )
        } else {
            (
                VxlLighting::BlinnPhong,
                VxlLightOverride::from_config(light_config),
            )
        };
        let fallback = if self.vpl.is_none() && preview_light.is_some() {
            Some(approximate_vpl(&palette)?)
        } else {
            None
        };
        let vpl = self.vpl.as_ref().or(fallback.as_ref());
        let tint = lighting.map.tint();
        let mut has_pixels = false;
        let mut detail = Vec::new();
        let mut faces = Vec::with_capacity(FACINGS.len());
        for (facing, _) in FACINGS {
            let sprites = parts
                .clone()
                .map(|part| {
                    let hva = part.hva.as_ref();
                    let params = VxlRenderParams {
                        frame: hva.map_or(0, |hva| frame % hva.frame_count),
                        facing,
                        lighting: shading,
                        preview_light,
                        ..Default::default()
                    };
                    render_vxl(&part.vxl, hva, &params, vpl, surface)
                })
                .collect::<Vec<_>>();
            let sprite = composite_vxl_layers(&sprites);
            let mut image = super::render_vxl::sprite_to_rgba(&sprite, &palette)
                .context("Voxel renderer returned an invalid sprite")?;
            if surface {
                let mut shaded = image.clone();
                surface_preview::resolve(&sprite, &palette, tint, &mut shaded);
                detail.push(FacingImage {
                    image: shaded,
                    origin: [sprite.offset_x as i32, sprite.offset_y as i32],
                });
            }
            if lighting.map != MapTime::Day {
                for pixel in image.data.chunks_exact_mut(4) {
                    for (channel, scale) in pixel[..3].iter_mut().zip(tint) {
                        *channel = (f32::from(*channel) * scale).round() as u8;
                    }
                }
            }
            has_pixels |= image.data.chunks_exact(4).any(|pixel| pixel[3] != 0);
            faces.push(FacingImage {
                image,
                origin: [sprite.offset_x as i32, sprite.offset_y as i32],
            });
        }
        ensure!(
            has_pixels,
            "This model has no visible voxels in the eight preview directions"
        );
        Ok((faces, detail))
    }
}

#[path = "surface_preview.rs"]
mod surface_preview;
