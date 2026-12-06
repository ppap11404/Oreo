use std::{
    cell::{Cell, OnceCell, RefCell},
    ffi::{OsStr, OsString},
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};

use anyhow::{Context, Result, ensure};
use vera20k::asset_tools::{
    canvas::{self, SheetCell},
    vxl_preview::{FACINGS, FacingImage, MapTime, PreviewLighting, VoxelPreview, open_game_data},
};
use vera20k::assets::asset_manager::AssetManager;
use vera20k::rules::house_colors::DEFAULT_SCHEME_ENTRY;
use vera20k::util::config::VoxelLightConfig;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{
            Dialogs::{
                CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST,
                OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            },
            ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TBM_SETPOS,
            TBM_SETRANGEMAX, TBM_SETRANGEMIN, TBS_NOTICKS,
        },
        HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, GetDpiForWindow,
            SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext, SystemParametersInfoForDpi,
        },
        Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP},
        WindowsAndMessaging::*,
    },
};

const OPEN_FILE: u16 = 101;
const OPEN_ARCHIVE: u16 = 102;
const PREVIOUS_FRAME: u16 = 103;
const NEXT_FRAME: u16 = 104;
const HOUSE_COLOR: u16 = 105;
const NAME_BOX: u16 = 106;
const MAP_TIME: u16 = 107;
const RESET_LIGHT: u16 = 108;
const TURRET: u16 = 109;
const EXPORT_LIGHT: u16 = 113;
const TBM_GETPOS: u32 = WM_USER;
const BASE_DPI: u32 = 96;
const INITIAL_SIZE: [i32; 2] = [1000, 690];
const MINIMUM_SIZE: [i32; 2] = [750, 465];
const PREVIEW_TOP: i32 = 112;
const BACKGROUND: [u8; 3] = [30, 34, 41];
const MAP_TIMES: [(MapTime, &str, &str); 3] = [
    (MapTime::Day, "白天", "day"),
    (MapTime::Dusk, "黄昏", "dusk"),
    (MapTime::Night, "夜晚", "night"),
];

struct LightSlider {
    id: u16,
    caption: &'static str,
    unit: &'static str,
    min: i16,
    max: i16,
    x: i32,
}

const LIGHT_SLIDERS: [LightSlider; 3] = [
    LightSlider {
        id: 110,
        caption: "光源强度",
        unit: "%",
        min: *VoxelLightConfig::INTENSITY.start(),
        max: *VoxelLightConfig::INTENSITY.end(),
        x: 137,
    },
    LightSlider {
        id: 111,
        caption: "方位偏移",
        unit: "°",
        min: *VoxelLightConfig::AZIMUTH.start(),
        max: *VoxelLightConfig::AZIMUTH.end(),
        x: 289,
    },
    LightSlider {
        id: 112,
        caption: "仰角偏移",
        unit: "°",
        min: *VoxelLightConfig::ELEVATION.start(),
        max: *VoxelLightConfig::ELEVATION.end(),
        x: 441,
    },
];

fn dpi_pixels(value: i32, dpi: u32) -> i32 {
    let base = BASE_DPI as i32;
    (value * dpi as i32 + value.signum() * (base / 2)) / base
}

struct ViewerControl {
    window: HWND,
    bounds: [i32; 4],
}

struct ViewerWindow {
    viewer: RefCell<Viewer>,
    dpi: Cell<u32>,
    font: Cell<HFONT>,
    controls: OnceCell<Vec<ViewerControl>>,
}

impl ViewerWindow {
    fn font(&self) -> HFONT {
        let font = self.font.get();
        if font.is_null() {
            // SAFETY: a stock font is owned by GDI for the life of the process.
            unsafe { GetStockObject(DEFAULT_GUI_FONT) }
        } else {
            font
        }
    }

    fn update_dpi(&self, dpi: u32) {
        self.dpi.set(dpi);
        // SAFETY: the window and its children belong to this GUI thread. The
        // replaced font remains live until every control has switched fonts.
        unsafe {
            let mut metrics = NONCLIENTMETRICSW {
                cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
                ..Default::default()
            };
            let font = if SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&mut metrics as *mut NONCLIENTMETRICSW).cast(),
                0,
                dpi,
            ) != 0
            {
                CreateFontIndirectW(&metrics.lfMessageFont)
            } else {
                null_mut()
            };
            let old_font = self.font.replace(font);
            if let Some(controls) = self.controls.get() {
                for control in controls {
                    let [x, y, width, height] = control.bounds.map(|value| dpi_pixels(value, dpi));
                    SetWindowPos(
                        control.window,
                        null_mut(),
                        x,
                        y,
                        width,
                        height,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW,
                    );
                    SendMessageW(control.window, WM_SETFONT, self.font() as WPARAM, 0);
                }
            }
            if !old_font.is_null() {
                DeleteObject(old_font);
            }
        }
    }
}

impl Drop for ViewerWindow {
    fn drop(&mut self) {
        let font = self.font.get();
        if !font.is_null() {
            // SAFETY: the GUI loop has ended and the viewer controls are gone.
            unsafe { DeleteObject(font) };
        }
    }
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

fn color([r, g, b]: [u8; 3]) -> u32 {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

pub(super) fn show_error(message: &str) {
    // SAFETY: both strings stay alive for the duration of the modal call.
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide("VXL Viewer").as_ptr(),
            MB_ICONERROR,
        );
    }
}

struct Face {
    width: i32,
    height: i32,
    origin: [i32; 2],
    bgrx: Vec<u8>,
}

impl From<FacingImage> for Face {
    fn from(facing: FacingImage) -> Self {
        let background = BACKGROUND;
        let mut bgrx = facing.image.data;
        for pixel in bgrx.chunks_exact_mut(4) {
            if pixel[3] == 0 {
                pixel[..3].copy_from_slice(&background);
            }
            pixel.swap(0, 2);
            pixel[3] = 0;
        }
        Self {
            width: facing.image.w as i32,
            height: facing.image.h as i32,
            origin: facing.origin,
            bgrx,
        }
    }
}

#[derive(Default)]
struct Viewer {
    assets: Option<AssetManager>,
    name_box: HWND,
    model: Option<VoxelPreview>,
    faces: Vec<Face>,
    frame: u32,
    frame_count: u32,
    turret: Option<u8>,
    house: Option<u8>,
    lighting: PreviewLighting,
    status: String,
}

impl Viewer {
    fn load(&mut self, path: Option<&Path>, name: &str) -> Result<()> {
        // Load the game archives once; loose paths still work with their own
        // palette when no game installation is configured.
        if self.assets.is_none() {
            self.assets = match open_game_data() {
                Ok(assets) => Some(assets),
                Err(_) if path.is_some() => None,
                Err(error) => return Err(error),
            };
        }
        let model = match path {
            Some(path) => VoxelPreview::from_file(path, self.assets.as_ref())?,
            None => VoxelPreview::from_archive(
                name,
                self.assets
                    .as_ref()
                    .context("Game data is not configured")?,
            )?,
        };
        let house =
            (model.color_count() > DEFAULT_SCHEME_ENTRY).then_some(DEFAULT_SCHEME_ENTRY as u8);
        let turret = model.default_turret();
        let frame_count = model.frame_count(turret)?;
        let faces = model.render(0, house, self.lighting, turret)?;
        self.model = Some(model);
        self.frame = 0;
        self.frame_count = frame_count;
        self.turret = turret;
        self.house = house;
        self.faces = faces.into_iter().map(Face::from).collect();
        self.refresh_status();
        Ok(())
    }

    fn refresh_status(&mut self) {
        let Some(model) = &self.model else {
            return;
        };
        let house = self.house.map_or_else(
            || "原始调色板".into(),
            |index| format!("阵营色 {}", index + 1),
        );
        let lighting = if model.has_lighting {
            "VPL 光照"
        } else if self.lighting.changes_source() {
            "调色板近似光照"
        } else {
            "无 VPL"
        };
        let anim = if model.has_body_hva {
            ""
        } else {
            " | 无车体 HVA"
        };
        let palette = if model.uses_embedded_palette {
            " | VXL 内置调色板"
        } else {
            ""
        };
        self.status = format!(
            "{}   |   HVA 帧 {}/{}   |   {house}   |   {lighting}{anim}{palette}",
            model.name,
            self.frame + 1,
            self.frame_count
        );
    }

    fn update_pose(&mut self, key: u16) -> Result<()> {
        let Some(model) = &self.model else {
            return Ok(());
        };
        let frame = match key {
            PREVIOUS_FRAME if self.frame == 0 => self.frame_count - 1,
            PREVIOUS_FRAME => self.frame - 1,
            NEXT_FRAME => (self.frame + 1) % self.frame_count,
            _ => self.frame,
        };
        let house = if key == HOUSE_COLOR && model.color_count() > 0 {
            match self.house {
                Some(index) if usize::from(index) + 1 < model.color_count().min(256) => {
                    Some(index + 1)
                }
                Some(_) => None,
                None => Some(0),
            }
        } else {
            self.house
        };
        self.apply_pose(frame, house, self.turret)
    }

    fn apply_pose(&mut self, frame: u32, house: Option<u8>, turret: Option<u8>) -> Result<()> {
        let Some(model) = &self.model else {
            return Ok(());
        };
        let frame_count = model.frame_count(turret)?;
        let frame = frame % frame_count;
        self.faces = model
            .render(frame, house, self.lighting, turret)?
            .into_iter()
            .map(Face::from)
            .collect();
        self.frame = frame;
        self.frame_count = frame_count;
        self.turret = turret;
        self.house = house;
        self.refresh_status();
        Ok(())
    }

    fn set_lighting(&mut self, lighting: PreviewLighting) -> Result<()> {
        if self.lighting == lighting {
            return Ok(());
        }
        let old = self.lighting;
        self.lighting = lighting;
        if let Err(error) = self.update_pose(0) {
            self.lighting = old;
            return Err(error);
        }
        Ok(())
    }
}

fn chooser(window: HWND) -> Option<PathBuf> {
    let mut file = vec![0u16; 32768];
    let filter = wide("体素模型 (*.vxl)\0*.vxl\0所有文件 (*.*)\0*.*\0");
    let mut config = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: the dialog only uses the live config and its live buffers.
    if unsafe { GetOpenFileNameW(&mut config) } == 0 {
        return None;
    }
    let count = file.iter().position(|&c| c == 0)?;
    Some(PathBuf::from(std::ffi::OsString::from_wide(&file[..count])))
}

fn export_lighting(window: HWND, lighting: PreviewLighting) -> Result<Option<PathBuf>> {
    let mut file = wide("voxel-lighting.toml");
    file.resize(32768, 0);
    let filter = wide("TOML 配置片段 (*.toml)\0*.toml\0");
    let title = wide("导出光照配置片段");
    let extension = wide("toml");
    let mut config = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrTitle: title.as_ptr(),
        lpstrDefExt: extension.as_ptr(),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: the dialog only uses this configuration and its live buffers.
    if unsafe { GetSaveFileNameW(&mut config) } == 0 {
        // SAFETY: this reads the status of the common dialog just closed.
        let error = unsafe { CommDlgExtendedError() };
        ensure!(error == 0, "无法打开光照导出对话框 (0x{error:X})");
        return Ok(None);
    }
    let count = file
        .iter()
        .position(|&c| c == 0)
        .context("导出文件名过长")?;
    let path = PathBuf::from(OsString::from_wide(&file[..count]));
    std::fs::write(&path, lighting.light_config().to_toml())
        .with_context(|| format!("写入 {}", path.display()))?;
    Ok(Some(path))
}

fn paint(window: HWND, viewer: &Viewer, dpi: u32, font: HFONT) {
    let px = |value| dpi_pixels(value, dpi);
    // SAFETY: a WM_PAINT call owns the paint DC until EndPaint. GDI pointers
    // below all describe initialized buffers that remain live through the call.
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(window, &mut paint);
        if dc.is_null() {
            return;
        }
        let mut bounds = RECT::default();
        GetClientRect(window, &mut bounds);
        SetDCBrushColor(dc, color([22, 25, 30]));
        let brush = GetStockObject(DC_BRUSH);
        FillRect(dc, &bounds, brush.cast());
        let old_font = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color([232, 235, 241]));
        SetStretchBltMode(dc, COLORONCOLOR);
        let text = |value: &str, mut rect: RECT, flags| {
            DrawTextW(dc, wide(value).as_ptr(), -1, &mut rect, flags);
        };

        let preview_top = px(PREVIEW_TOP);
        let usable_width = (bounds.right - px(16)).max(4);
        let usable_height = (bounds.bottom - preview_top - px(44)).max(2);
        if viewer.faces.is_empty() {
            text(
                "打开或拖入 .vxl 文件，也可以输入游戏档案中的素材名。",
                RECT {
                    left: px(20),
                    top: preview_top,
                    right: bounds.right - px(20),
                    bottom: bounds.bottom - px(42),
                },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        } else {
            let min_x = viewer
                .faces
                .iter()
                .map(|face| face.origin[0])
                .min()
                .unwrap_or(0);
            let min_y = viewer
                .faces
                .iter()
                .map(|face| face.origin[1])
                .min()
                .unwrap_or(0);
            let width = viewer
                .faces
                .iter()
                .map(|face| face.origin[0] + face.width)
                .max()
                .unwrap_or(1)
                - min_x;
            let height = viewer
                .faces
                .iter()
                .map(|face| face.origin[1] + face.height)
                .max()
                .unwrap_or(1)
                - min_y;
            let fit = ((usable_width / 4 - px(28)).max(1) as f32 / width.max(1) as f32)
                .min((usable_height / 2 - px(35)).max(1) as f32 / height.max(1) as f32);
            let scale = if fit >= 1.0 {
                fit.floor().min(8.0)
            } else {
                fit
            };
            for (index, (face, (_, label))) in viewer.faces.iter().zip(FACINGS).enumerate() {
                let col = (index % 4) as i32;
                let row = (index / 4) as i32;
                let left = px(8) + usable_width * col / 4;
                let right = px(8) + usable_width * (col + 1) / 4 - px(5);
                let top = preview_top + usable_height * row / 2;
                let bottom = preview_top + usable_height * (row + 1) / 2 - px(5);
                let tile = RECT {
                    left,
                    top,
                    right,
                    bottom,
                };
                SetDCBrushColor(dc, color(BACKGROUND));
                FillRect(dc, &tile, brush.cast());
                text(
                    label,
                    RECT {
                        bottom: top + px(25),
                        ..tile
                    },
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                let x = (left + right - (width as f32 * scale).round() as i32) / 2
                    + ((face.origin[0] - min_x) as f32 * scale).round() as i32;
                let y = (top + px(24) + bottom - (height as f32 * scale).round() as i32) / 2
                    + ((face.origin[1] - min_y) as f32 * scale).round() as i32;
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: face.width,
                        biHeight: -face.height,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                StretchDIBits(
                    dc,
                    x,
                    y,
                    (face.width as f32 * scale).round().max(1.0) as i32,
                    (face.height as f32 * scale).round().max(1.0) as i32,
                    0,
                    0,
                    face.width,
                    face.height,
                    face.bgrx.as_ptr().cast(),
                    &bmi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            }
        }
        text(
            &viewer.status,
            RECT {
                left: px(12),
                top: bounds.bottom - px(35),
                right: bounds.right - px(12),
                bottom: bounds.bottom - px(6),
            },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if !old_font.is_null() {
            SelectObject(dc, old_font);
        }
        EndPaint(window, &paint);
    }
}

fn control_lighting(window: HWND) -> PreviewLighting {
    // SAFETY: control IDs belong to this viewer window.
    unsafe {
        let selected = SendDlgItemMessageW(window, i32::from(MAP_TIME), CB_GETCURSEL, 0, 0);
        let [intensity, azimuth, elevation] = LIGHT_SLIDERS.each_ref().map(|slider| {
            SendDlgItemMessageW(window, i32::from(slider.id), TBM_GETPOS, 0, 0) as i16
        });
        PreviewLighting {
            map: MAP_TIMES
                .get(selected as usize)
                .map_or(MapTime::Day, |item| item.0),
            intensity: intensity as u16,
            azimuth,
            elevation,
        }
    }
}

fn show_lighting(window: HWND, lighting: PreviewLighting) {
    let values = [
        lighting.intensity as i16,
        lighting.azimuth,
        lighting.elevation,
    ];
    let selected = MAP_TIMES
        .iter()
        .position(|item| item.0 == lighting.map)
        .unwrap_or(0);
    let selection_changed = control_lighting(window) != lighting;
    // SAFETY: control IDs belong to this viewer window. The strings passed to
    // SetWindowTextW are copied during the call.
    unsafe {
        if selection_changed {
            SendDlgItemMessageW(window, i32::from(MAP_TIME), CB_SETCURSEL, selected, 0);
        }
        for (slider, value) in LIGHT_SLIDERS.iter().zip(values) {
            if selection_changed {
                SendDlgItemMessageW(
                    window,
                    i32::from(slider.id),
                    TBM_SETPOS,
                    1,
                    isize::from(value),
                );
            }
            let label = GetDlgItem(window, i32::from(slider.id) + 10);
            let text = wide(format!("{}  {value}{}", slider.caption, slider.unit));
            SetWindowTextW(label, text.as_ptr());
        }
    }
}

fn update_lighting(window: HWND, viewer: &mut Viewer, lighting: PreviewLighting) -> Result<()> {
    let result = viewer.set_lighting(lighting);
    show_lighting(window, viewer.lighting);
    result
}

fn show_turrets(window: HWND, viewer: &Viewer) {
    // SAFETY: the combo box belongs to this window and copies each label.
    unsafe {
        let combo = GetDlgItem(window, i32::from(TURRET));
        SendMessageW(combo, CB_RESETCONTENT, 0, 0);
        let mut selection = None;
        let numbers = viewer.model.iter().flat_map(VoxelPreview::turret_numbers);
        for (row, number) in numbers.enumerate() {
            let label = if number == 0 {
                "默认".to_owned()
            } else {
                number.to_string()
            };
            SendMessageW(combo, CB_ADDSTRING, 0, wide(label).as_ptr() as LPARAM);
            if viewer.turret == Some(number) {
                selection = Some(row);
            }
        }
        if SendMessageW(combo, CB_GETCOUNT, 0, 0) == 0 {
            SendMessageW(combo, CB_ADDSTRING, 0, wide("无").as_ptr() as LPARAM);
            selection = Some(0);
        }
        SendMessageW(combo, CB_SETCURSEL, selection.unwrap_or(usize::MAX), 0);
    }
}

fn command(window: HWND, viewer: &mut Viewer, id: u16, notification: u32) {
    let result = match id {
        OPEN_FILE => {
            let Some(path) = chooser(window) else {
                return;
            };
            viewer.load(Some(&path), "")
        }
        OPEN_ARCHIVE => {
            let mut name = [0u16; 256];
            // SAFETY: the edit belongs to this window and the buffer has the passed length.
            let len =
                unsafe { GetWindowTextW(viewer.name_box, name.as_mut_ptr(), name.len() as i32) };
            viewer.load(None, &String::from_utf16_lossy(&name[..len as usize]))
        }
        PREVIOUS_FRAME | NEXT_FRAME | HOUSE_COLOR => viewer.update_pose(id),
        TURRET if notification == CBN_SELCHANGE => {
            // SAFETY: the combo box belongs to this viewer window.
            let selected =
                unsafe { SendDlgItemMessageW(window, i32::from(TURRET), CB_GETCURSEL, 0, 0) };
            match viewer.model.as_ref().and_then(|model| {
                usize::try_from(selected)
                    .ok()
                    .and_then(|row| model.turret_numbers().nth(row))
            }) {
                Some(number) => viewer.apply_pose(viewer.frame, viewer.house, Some(number)),
                None => Ok(()),
            }
        }
        MAP_TIME if notification == CBN_SELCHANGE => {
            update_lighting(window, viewer, control_lighting(window))
        }
        RESET_LIGHT => update_lighting(window, viewer, PreviewLighting::default()),
        EXPORT_LIGHT => export_lighting(window, viewer.lighting).map(|saved| {
            if let Some(path) = saved {
                viewer.status = format!("已导出光照配置  |  {}", path.display());
            }
        }),
        _ => return,
    };
    if matches!(id, OPEN_FILE | OPEN_ARCHIVE) || (id == TURRET && result.is_err()) {
        show_turrets(window, viewer);
    }
    if let Err(error) = result {
        viewer.status = format!("{error:#}");
    }
    // SAFETY: window is the HWND supplied by the current Windows callback.
    unsafe {
        InvalidateRect(window, null(), 0);
    }
}

unsafe extern "system" fn wnd_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: Win32 supplies the documented message parameters. The pointer
    // stored at WM_NCCREATE is owned by run until the message loop exits.
    unsafe {
        if message == WM_NCCREATE {
            let creation = &*(l as *const CREATESTRUCTW);
            SetWindowLongPtrW(window, GWLP_USERDATA, creation.lpCreateParams as isize);
            return DefWindowProcW(window, message, w, l);
        }
        if message == WM_DESTROY {
            PostQuitMessage(0);
            return 0;
        }
        if message == WM_CTLCOLORSTATIC {
            let dc = w as HDC;
            SetTextColor(dc, color([232, 235, 241]));
            SetBkMode(dc, TRANSPARENT as i32);
            SetDCBrushColor(dc, color([22, 25, 30]));
            return GetStockObject(DC_BRUSH) as LRESULT;
        }
        let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *const ViewerWindow;
        let Some(state) = state.as_ref() else {
            return DefWindowProcW(window, message, w, l);
        };
        if message == WM_GETMINMAXINFO {
            let bounds = &mut *(l as *mut MINMAXINFO);
            let [width, height] = MINIMUM_SIZE.map(|value| dpi_pixels(value, state.dpi.get()));
            bounds.ptMinTrackSize.x = width;
            bounds.ptMinTrackSize.y = height;
            return 0;
        }
        if message == WM_DPICHANGED {
            let dpi = (w & 0xffff) as u32;
            if dpi != 0 {
                state.update_dpi(dpi);
                if let Some(rect) = (l as *const RECT).as_ref() {
                    SetWindowPos(
                        window,
                        null_mut(),
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
                    );
                }
            }
        }
        if matches!(message, WM_DPICHANGED | WM_EXITSIZEMOVE) {
            RedrawWindow(
                window,
                null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
            return 0;
        }
        // Common dialogs and control messages may re-enter the parent callback.
        let Ok(mut viewer) = state.viewer.try_borrow_mut() else {
            return DefWindowProcW(window, message, w, l);
        };
        match message {
            WM_PAINT => paint(window, &viewer, state.dpi.get(), state.font()),
            WM_COMMAND => command(window, &mut viewer, w as u16, (w >> 16) as u32),
            WM_HSCROLL if l != 0 => {
                if let Err(error) = update_lighting(window, &mut viewer, control_lighting(window)) {
                    viewer.status = format!("{error:#}");
                }
                InvalidateRect(window, null(), 0);
            }
            WM_DROPFILES => {
                let dropped = w as HDROP;
                let len = DragQueryFileW(dropped, 0, null_mut(), 0);
                if len > 0 {
                    let mut path = vec![0u16; len as usize + 1];
                    DragQueryFileW(dropped, 0, path.as_mut_ptr(), len + 1);
                    let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..len as usize]));
                    if let Err(error) = viewer.load(Some(&path), "") {
                        viewer.status = format!("{error:#}");
                    }
                }
                DragFinish(dropped);
                show_turrets(window, &viewer);
                InvalidateRect(window, null(), 0);
            }
            _ => return DefWindowProcW(window, message, w, l),
        }
        0
    }
}

fn export_check(model: &VoxelPreview, path: &Path, lighting: PreviewLighting) -> Result<()> {
    let faces = model.render(
        0,
        Some(DEFAULT_SCHEME_ENTRY as u8),
        lighting,
        model.default_turret(),
    )?;
    ensure!(
        faces.len() == FACINGS.len(),
        "Expected all eight compass facings"
    );
    let cells: Vec<_> = faces
        .into_iter()
        .zip(FACINGS)
        .map(|(face, (_, label))| SheetCell {
            image: canvas::upscale_nearest(&face.image, 2),
            label: label.into(),
        })
        .collect();
    let sheet = canvas::build_contact_sheet(&[model.name.clone()], &cells);
    canvas::save_png(path, &sheet).map_err(anyhow::Error::msg)
}

fn parse_sheet_lighting(mut args: impl Iterator<Item = OsString>) -> Result<PreviewLighting> {
    let mut light = PreviewLighting::default();
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .with_context(|| format!("{} needs a value", flag.display()))?;
        let value = value.to_str().context("Expected a UTF-8 lighting option")?;
        if flag == "--map" {
            light.map = MAP_TIMES
                .iter()
                .find(|item| item.2 == value)
                .context("--map expects day, dusk, or night")?
                .0;
            continue;
        }
        let (index, field) = match flag.to_str() {
            Some("--intensity") => (0, None),
            Some("--azimuth") => (1, Some(&mut light.azimuth)),
            Some("--elevation") => (2, Some(&mut light.elevation)),
            _ => anyhow::bail!("Unknown lighting option {}", flag.display()),
        };
        let slider = &LIGHT_SLIDERS[index];
        let value: i16 = value
            .parse()
            .context("Expected a whole number for the light setting")?;
        ensure!(
            (slider.min..=slider.max).contains(&value),
            "{} expects {} to {}",
            flag.display(),
            slider.min,
            slider.max
        );
        if let Some(field) = field {
            *field = value;
        } else {
            light.intensity = value as u16;
        }
    }
    Ok(light)
}

pub(super) fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref() == Some(OsStr::new("--sheet")) {
        let output = PathBuf::from(
            args.next()
                .context("--sheet needs an output PNG filename")?,
        );
        let model = args
            .next()
            .context("--sheet needs a VXL filename or archive asset name")?;
        let lighting = parse_sheet_lighting(args)?;
        let input = Path::new(&model);
        let assets = open_game_data();
        let preview = if input.is_file() {
            VoxelPreview::from_file(input, assets.as_ref().ok())?
        } else {
            VoxelPreview::from_archive(&model.to_string_lossy(), &assets?)?
        };
        return export_check(&preview, &output, lighting);
    }

    let mut viewer = Viewer::default();
    let loaded = match first.as_deref().map(Path::new) {
        Some(path) => viewer.load(Some(path), ""),
        None => viewer.load(None, "GTNK"),
    };
    if let Err(error) = loaded {
        viewer.status = format!("{error:#}");
    }
    let state = Box::new(ViewerWindow {
        viewer: RefCell::new(viewer),
        dpi: Cell::new(BASE_DPI),
        font: Cell::new(null_mut()),
        controls: OnceCell::new(),
    });
    let title = wide("VXL 查看器 | Vera20K");
    let class = wide("Vera20kVoxelViewer");
    // SAFETY: the window class and its handles belong to this GUI thread. The
    // class/title strings live through creation, and state outlives the window.
    unsafe {
        // Draw native child controls at the monitor's DPI so the compositor
        // can move the window without rescaling its legacy backing bitmap.
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let system_dpi = GetDpiForSystem();
        state.dpi.set(system_dpi);
        let [width, height] = INITIAL_SIZE.map(|value| dpi_pixels(value, system_dpi));
        let controls = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        ensure!(InitCommonControlsEx(&controls) != 0, "初始化光照控件");
        let instance = GetModuleHandleW(null());
        let kind = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        ensure!(RegisterClassW(&kind) != 0, "Register VXL Viewer window");
        let w = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            (&*state as *const ViewerWindow).cast(),
        );
        ensure!(!w.is_null(), "Create VXL Viewer window");
        let dpi = GetDpiForWindow(w);
        state.update_dpi(dpi);
        if dpi != system_dpi {
            let [width, height] = INITIAL_SIZE.map(|value| dpi_pixels(value, dpi));
            SetWindowPos(
                w,
                null_mut(),
                0,
                0,
                width,
                height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let mut controls = Vec::new();
        let mut create_control =
            |kind: &str, label: &str, id: u16, bounds: [i32; 4], style: u32| {
                let [x, y, width, height] = bounds.map(|value| dpi_pixels(value, dpi));
                let hwnd = CreateWindowExW(
                    0,
                    wide(kind).as_ptr(),
                    wide(label).as_ptr(),
                    WS_VISIBLE | WS_CHILD | style,
                    x,
                    y,
                    width,
                    height,
                    w,
                    usize::from(id) as HMENU,
                    instance,
                    null(),
                );
                SendMessageW(hwnd, WM_SETFONT, state.font() as WPARAM, 0);
                controls.push(ViewerControl { window: hwnd, bounds });
                hwnd
            };
        let mut child = |kind, label, id, x, width, style| {
            create_control(kind, label, id, [x, 12, width, 29], WS_TABSTOP | style)
        };
        child(
            "BUTTON",
            "打开 VXL…",
            OPEN_FILE,
            12,
            106,
            BS_PUSHBUTTON as u32,
        );
        state.viewer.borrow_mut().name_box = child(
            "EDIT",
            "GTNK",
            NAME_BOX,
            130,
            94,
            WS_BORDER | ES_AUTOHSCROLL as u32,
        );
        child(
            "BUTTON",
            "打开游戏素材",
            OPEN_ARCHIVE,
            232,
            108,
            BS_PUSHBUTTON as u32,
        );
        child(
            "BUTTON",
            "上一帧",
            PREVIOUS_FRAME,
            350,
            82,
            BS_PUSHBUTTON as u32,
        );
        child(
            "BUTTON",
            "下一帧",
            NEXT_FRAME,
            440,
            82,
            BS_PUSHBUTTON as u32,
        );
        child(
            "BUTTON",
            "阵营色",
            HOUSE_COLOR,
            530,
            80,
            BS_PUSHBUTTON as u32,
        );
        create_control("STATIC", "炮塔", 0, [621, 19, 32, 20], 0);
        create_control(
            "COMBOBOX",
            "",
            TURRET,
            [657, 12, 67, 230],
            WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
        );
        create_control("STATIC", "地图昼夜", 0, [12, 49, 110, 20], 0);
        let map = create_control(
            "COMBOBOX",
            "",
            MAP_TIME,
            [12, 71, 110, 110],
            WS_TABSTOP | CBS_DROPDOWNLIST as u32,
        );
        for (_, label, _) in MAP_TIMES {
            SendMessageW(map, CB_ADDSTRING, 0, wide(label).as_ptr() as LPARAM);
        }
        for slider in &LIGHT_SLIDERS {
            create_control(
                "STATIC",
                slider.caption,
                slider.id + 10,
                [slider.x, 49, 144, 20],
                0,
            );
            let hwnd = create_control(
                "msctls_trackbar32",
                "",
                slider.id,
                [slider.x, 71, 144, 28],
                WS_TABSTOP | TBS_NOTICKS,
            );
            SendMessageW(hwnd, TBM_SETRANGEMIN, 0, isize::from(slider.min));
            SendMessageW(hwnd, TBM_SETRANGEMAX, 0, isize::from(slider.max));
        }
        create_control(
            "BUTTON",
            "重置",
            RESET_LIGHT,
            [593, 71, 50, 27],
            WS_TABSTOP | BS_PUSHBUTTON as u32,
        );
        create_control(
            "BUTTON",
            "导出光照…",
            EXPORT_LIGHT,
            [651, 71, 73, 27],
            WS_TABSTOP | BS_PUSHBUTTON as u32,
        );
        show_lighting(w, PreviewLighting::default());
        let _ = state.controls.set(controls);
        show_turrets(w, &state.viewer.borrow());
        DragAcceptFiles(w, 1);
        ShowWindow(w, SW_SHOW);
        let mut message = MSG::default();
        loop {
            let result = GetMessageW(&mut message, null_mut(), 0, 0);
            ensure!(result != -1, "Read VXL Viewer window messages");
            if result == 0 {
                break;
            }
            if message.message == WM_KEYDOWN
                && message.hwnd == state.viewer.borrow().name_box
                && message.wParam == 13
            {
                SendMessageW(w, WM_COMMAND, usize::from(OPEN_ARCHIVE), 0);
            } else if IsDialogMessageW(w, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    Ok(())
}
