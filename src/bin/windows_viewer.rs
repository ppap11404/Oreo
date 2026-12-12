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
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::Dialogs::{
            CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST,
            OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        },
        Controls::EM_SETLIMITTEXT,
        HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, GetDpiForWindow,
            SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext,
            SystemParametersInfoForDpi,
        },
        Input::KeyboardAndMouse::{GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus},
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
const RESET_LIGHT: u16 = 108;
const TURRET: u16 = 109;
const EXPORT_LIGHT: u16 = 113;
#[path = "vxl_studio.rs"]
mod studio;
use studio::*;

const BASE_DPI: u32 = 96;
const INITIAL_SIZE: [i32; 2] = [1180, 798];
const MINIMUM_SIZE: [i32; 2] = [850, 656];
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
}

const LIGHT_SLIDERS: [LightSlider; 3] = [
    LightSlider {
        id: 110,
        caption: "光源强度",
        unit: "%",
        min: *VoxelLightConfig::INTENSITY.start(),
        max: *VoxelLightConfig::INTENSITY.end(),
    },
    LightSlider {
        id: 111,
        caption: "方位偏移",
        unit: "°",
        min: *VoxelLightConfig::AZIMUTH.start(),
        max: *VoxelLightConfig::AZIMUTH.end(),
    },
    LightSlider {
        id: 112,
        caption: "仰角偏移",
        unit: "°",
        min: *VoxelLightConfig::ELEVATION.start(),
        max: *VoxelLightConfig::ELEVATION.end(),
    },
];

fn dpi_pixels(value: i32, dpi: u32) -> i32 {
    let base = BASE_DPI as i32;
    (value * dpi as i32 + value.signum() * (base / 2)) / base
}

struct ViewerControl {
    window: HWND,
    id: u16,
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

#[derive(Default)]
struct Viewer {
    assets: Option<AssetManager>,
    name_box: HWND,
    model: Option<VoxelPreview>,
    faces: Vec<FacingImage>,
    detail: Vec<FacingImage>,
    studio: Studio,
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
        let (faces, detail) = model.render_views(0, house, self.lighting, turret, true)?;
        if !self.name_box.is_null() {
            // SAFETY: the input belongs to this viewer on the current thread.
            unsafe {
                SetWindowTextW(self.name_box, wide(&model.name).as_ptr());
            }
        }
        self.model = Some(model);
        self.frame = 0;
        self.frame_count = frame_count;
        self.turret = turret;
        self.house = house;
        self.faces = faces;
        self.detail = detail;
        self.studio.zoom = 0.0;
        self.studio.play = false;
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
        if self.model.is_none() {
            return Ok(());
        }
        let frame = match key {
            PREVIOUS_FRAME if self.frame == 0 => self.frame_count - 1,
            PREVIOUS_FRAME => self.frame - 1,
            NEXT_FRAME => (self.frame + 1) % self.frame_count,
            _ => self.frame,
        };
        self.apply_pose(frame, self.house, self.turret)
    }

    fn apply_pose(&mut self, frame: u32, house: Option<u8>, turret: Option<u8>) -> Result<()> {
        let Some(model) = &self.model else {
            return Ok(());
        };
        let frame_count = model.frame_count(turret)?;
        let frame = frame % frame_count;
        (self.faces, self.detail) =
            model.render_views(frame, house, self.lighting, turret, true)?;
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
    std::fs::write(&path, lighting.to_toml())
        .with_context(|| format!("写入 {}", path.display()))?;
    Ok(Some(path))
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
        if message == WM_CTLCOLOREDIT {
            let dc = w as HDC;
            SetTextColor(dc, color([237, 241, 245]));
            SetBkColor(dc, color(INPUT));
            SetDCBrushColor(dc, color(INPUT));
            return GetStockObject(DC_BRUSH) as LRESULT;
        }
        if message == WM_ERASEBKGND {
            return 1;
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
        if matches!(message, WM_SIZE | WM_DPICHANGED | WM_EXITSIZEMOVE) {
            layout_controls(window, state);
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
            WM_PAINT | WM_PRINTCLIENT => paint(window, &mut viewer, state, message, w),
            WM_COMMAND => {
                let id = w as u16;
                let event = (w >> 16) as u32;
                if (120..123).contains(&id) && event == EN_KILLFOCUS {
                    commit_number(window, &mut viewer, id);
                } else if event == 0 && !(120..123).contains(&id) {
                    action(window, &mut viewer, id);
                }
            }
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP | WM_MOUSEWHEEL | WM_CAPTURECHANGED => {
                pointer(window, &mut viewer, state.dpi.get(), message, w, l)
            }
            WM_TIMER if w == 1 => {
                if viewer.studio.play {
                    action(window, &mut viewer, NEXT_FRAME);
                }
            }
            WM_KEYDOWN => {
                shortcut(window, &mut viewer, w);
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
                if !viewer.studio.play {
                    KillTimer(window, 1);
                }
                DragFinish(dropped);
                sync(window, &viewer);
                InvalidateRect(window, null(), 0);
            }
            _ => return DefWindowProcW(window, message, w, l),
        }
        0
    }
}

fn export_check(
    model: &VoxelPreview,
    path: &Path,
    lighting: PreviewLighting,
    surface: bool,
) -> Result<()> {
    let (native, detail) = model.render_views(
        0,
        Some(DEFAULT_SCHEME_ENTRY as u8),
        lighting,
        model.default_turret(),
        surface,
    )?;
    let faces = if surface { detail } else { native };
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

fn parse_sheet_lighting(
    mut args: impl Iterator<Item = OsString>,
) -> Result<(PreviewLighting, bool)> {
    let mut surface = false;
    let mut light = PreviewLighting::default();
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .with_context(|| format!("{} needs a value", flag.display()))?;
        let value = value.to_str().context("Expected a UTF-8 lighting option")?;
        if flag == "--style" {
            surface = match value {
                "native" => false,
                "surface" => true,
                _ => anyhow::bail!("--style expects native or surface"),
            };
            continue;
        }
        if flag == "--lighting" {
            light.ts_diffuse = match value {
                "yr" => false,
                "ts" => true,
                _ => anyhow::bail!("--lighting expects yr or ts"),
            };
            continue;
        }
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
    Ok((light, surface))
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
        let (lighting, surface) = parse_sheet_lighting(args)?;
        let input = Path::new(&model);
        let assets = open_game_data();
        let preview = if input.is_file() {
            VoxelPreview::from_file(input, assets.as_ref().ok())?
        } else {
            VoxelPreview::from_archive(&model.to_string_lossy(), &assets?)?
        };
        return export_check(&preview, &output, lighting, surface);
    }

    let mut viewer = Viewer::default();
    let loaded = match first.as_deref().map(Path::new) {
        Some(path) if path.is_file() || path.components().count() > 1 => {
            viewer.load(Some(path), "")
        }
        Some(name) => viewer.load(None, &name.to_string_lossy()),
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
    let title = wide("VXL 查看器   ·   Oreo");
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
        let [width, height] = initial_size(system_dpi);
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
            let [width, height] = initial_size(dpi);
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
        for id in [NAME_BOX, 120, 121, 122] {
            let name = id == NAME_BOX;
            let title = if name {
                state
                    .viewer
                    .borrow()
                    .model
                    .as_ref()
                    .map_or("GTNK".to_string(), |m| m.name.clone())
            } else {
                String::new()
            };
            let edit = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                wide(title).as_ptr(),
                WS_VISIBLE
                    | WS_CHILD
                    | WS_TABSTOP
                    | ES_AUTOHSCROLL as u32
                    | if name { 0 } else { ES_CENTER as u32 },
                0,
                0,
                1,
                1,
                w,
                usize::from(id) as HMENU,
                instance,
                null(),
            );
            ensure!(!edit.is_null(), "Create viewer input");
            if name {
                state.viewer.borrow_mut().name_box = edit;
            }
            SendMessageW(edit, WM_SETFONT, state.font() as WPARAM, 0);
            SendMessageW(edit, EM_SETLIMITTEXT, if name { 128 } else { 5 }, 0);
            controls.push(ViewerControl { window: edit, id });
        }
        let _ = state.controls.set(controls);
        layout_controls(w, &state);
        sync(w, &state.viewer.borrow());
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
                && message.hwnd != w
                && (message.wParam == 13 || message.wParam == 27)
            {
                let id = GetDlgCtrlID(message.hwnd) as u16;
                if message.wParam == 27 {
                    sync(w, &state.viewer.borrow());
                }
                SetFocus(w);
                if id == NAME_BOX && message.wParam == 13 {
                    SendMessageW(w, WM_COMMAND, usize::from(OPEN_ARCHIVE), 0);
                }
            } else if message.hwnd == w || IsDialogMessageW(w, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    Ok(())
}
