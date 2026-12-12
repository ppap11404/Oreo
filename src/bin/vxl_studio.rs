//! Native, DPI-aware viewer. Geometry and hit targets are produced by the same
//! layout pass. Only text entry uses child windows.
use super::*;
type Ink = [u8; 3];
type Box2 = [i32; 4];
const PANEL: Ink = [29, 34, 42];
const BAR: Ink = [24, 28, 35];
const BG: Ink = [17, 21, 27];
pub(super) const INPUT: Ink = [42, 49, 60];
const MUTED: Ink = [159, 172, 190];
const TEXT: Ink = [231, 237, 245];
const LINE: Ink = [53, 62, 75];
const MINT: Ink = [107, 225, 191];
const ACTIVE: Ink = [37, 72, 69];
const PAD: i32 = 288;
const ONE: u16 = 130;
const ALL: u16 = 131;
const COMPARE: u16 = 132;
const NATIVE: u16 = 133;
const SURFACE: u16 = 134;
const SMALLER: u16 = 135;
const LARGER: u16 = 136;
const FIT: u16 = 137;
const EXPORT: u16 = 138;
const PLAY: u16 = 139;
const LIGHT: u16 = 140;
const TIME: u16 = 145;
const DIR: u16 = 150;
const PIXELS: u16 = 160;
const PICK: u16 = 170;
const BACK: u16 = 500;
const TURN: u16 = 510;
const NAMES: [&str; 8] = ["北", "东北", "东", "东南", "南", "西南", "西", "西北"];
const DARK: Ink = [22, 28, 36];
const SKY: Ink = [170, 191, 202];
const GRASS: Ink = [112, 128, 78];
const STAGES: [Ink; 3] = [DARK, SKY, GRASS];

pub(super) struct Studio {
    pub zoom: f32,
    pub play: bool,
    angle: usize,
    mode: u16,
    fine: bool,
    bg: usize,
    hits: Vec<(Box2, u16)>,
    hover: u16,
    pressed: u16,
    start: i32,
}
impl Default for Studio {
    fn default() -> Self {
        Self {
            zoom: 0.,
            play: false,
            angle: 6,
            mode: ONE,
            fine: true,
            bg: 0,
            hits: vec![],
            hover: 0,
            pressed: 0,
            start: 0,
        }
    }
}
impl Studio {
    fn hit(&self, x: i32, y: i32) -> u16 {
        self.hits
            .iter()
            .rev()
            .find(|&&([a, b, w, h], _)| x >= a && x < a + w && y >= b && y < b + h)
            .map_or(0, |p| p.1)
    }
}

pub(super) fn initial_size(dpi: u32) -> [i32; 2] {
    let mut area = RECT::default();
    // SAFETY: Win32 writes a RECT into the stack object.
    let ok =
        unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0) };
    let mut s = INITIAL_SIZE.map(|v| dpi_pixels(v, dpi));
    if ok != 0 {
        s[0] = s[0].min(area.right - area.left);
        s[1] = s[1].min(area.bottom - area.top);
    }
    s
}
fn dims(window: HWND, dpi: u32) -> [i32; 2] {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(window, &mut r);
    }
    [r.right, r.bottom].map(|v| ((v as i64 * 96 + i64::from(dpi) / 2) / i64::from(dpi)) as i32)
}
fn step(h: i32) -> i32 {
    ((h - 442) / 3).clamp(44, 67)
}
fn y_for(h: i32, i: i32) -> i32 {
    let first = if h < 578 { 210 } else { 324 };
    first + i * step(h)
}
fn field(w: i32, h: i32, id: u16) -> Box2 {
    if id == NAME_BOX {
        [323, 13, (w - 636).clamp(110, 208), 31]
    } else {
        [w - 93, y_for(h, i32::from(id) - 120) - 2, 55, 25]
    }
}
pub(super) fn layout_controls(window: HWND, state: &ViewerWindow) {
    let dpi = state.dpi.get();
    let [w, h] = dims(window, dpi);
    if let Some(items) = state.controls.get() {
        for item in items {
            let [x, y, width, height] = field(w, h, item.id);
            let [x, y, width, height] =
                [x + 5, y + (height - 17) / 2, width - 10, 18].map(|v| dpi_pixels(v, dpi));
            unsafe {
                SetWindowPos(
                    item.window,
                    null_mut(),
                    x,
                    y,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
}
fn values(v: &Viewer) -> [i16; 3] {
    [
        v.lighting.intensity as i16,
        v.lighting.azimuth,
        v.lighting.elevation,
    ]
}
pub(super) fn sync(w: HWND, v: &Viewer) {
    for (i, value) in values(v).into_iter().enumerate() {
        unsafe {
            SetWindowTextW(
                GetDlgItem(w, 120 + i as i32),
                wide(value.to_string()).as_ptr(),
            );
        }
    }
}
fn read_edit(edit: HWND) -> String {
    let mut buf = [0; 256];
    let n = unsafe { GetWindowTextW(edit, buf.as_mut_ptr(), 256) };
    String::from_utf16_lossy(&buf[..n as usize])
}
fn light(w: HWND, v: &mut Viewer, i: usize, value: i16) {
    let slider = &LIGHT_SLIDERS[i];
    let x = value.clamp(slider.min, slider.max);
    let mut l = v.lighting;
    match i {
        0 => l.intensity = x as u16,
        1 => l.azimuth = x,
        _ => l.elevation = x,
    }
    if let Err(e) = v.set_lighting(l) {
        v.status = format!("{e:#}");
    }
    sync(w, v);
    unsafe {
        InvalidateRect(w, null(), 0);
    }
}
pub(super) fn commit_number(w: HWND, v: &mut Viewer, id: u16) {
    let i = usize::from(id - 120);
    let text = read_edit(unsafe { GetDlgItem(w, id.into()) });
    light(w, v, i, text.trim().parse().unwrap_or(values(v)[i]));
}

fn png(w: HWND, v: &mut Viewer) -> Result<()> {
    let Some(m) = v.model.as_ref() else {
        return Ok(());
    };
    let mut file = wide(format!(
        "{}-{}-{:03}.png",
        m.name,
        FACINGS[v.studio.angle].1,
        v.frame + 1
    ));
    file.resize(32768, 0);
    let filter = wide("PNG (*.png)\0*.png\0");
    let ext = wide("png");
    let title = wide("导出当前朝向 · 透明背景");
    let mut cfg = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: w,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrTitle: title.as_ptr(),
        lpstrDefExt: ext.as_ptr(),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut cfg) } == 0 {
        ensure!(unsafe { CommDlgExtendedError() } == 0, "无法打开导出窗口");
        return Ok(());
    }
    let count = file.iter().position(|&x| x == 0).context("PNG 路径过长")?;
    let path = PathBuf::from(OsString::from_wide(&file[..count]));
    let faces = if v.studio.fine { &v.detail } else { &v.faces };
    let face = faces.get(v.studio.angle).context("没有当前帧")?;
    canvas::save_png(&path, &face.image).map_err(anyhow::Error::msg)?;
    v.status = format!("已导出透明 PNG   {}", path.display());
    Ok(())
}
fn menu(w: HWND, labels: Vec<String>, active: usize) -> Option<usize> {
    // SAFETY: the popup belongs to this call and the strings are copied by Win32.
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return None;
        }
        for (i, label) in labels.iter().enumerate() {
            AppendMenuW(
                m,
                MF_STRING | if i == active { MF_CHECKED } else { 0 },
                i + 1,
                wide(label).as_ptr(),
            );
        }
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        let choice = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY, p.x, p.y, 0, w, null());
        DestroyMenu(m);
        (choice as usize).checked_sub(1)
    }
}
fn select(w: HWND, v: &mut Viewer, id: u16) -> Result<()> {
    match id {
        OPEN_FILE => {
            if let Some(path) = chooser(w) {
                v.load(Some(&path), "")?;
            }
        }
        OPEN_ARCHIVE => v.load(None, &read_edit(v.name_box))?,
        PREVIOUS_FRAME | NEXT_FRAME => v.update_pose(id)?,
        HOUSE_COLOR => {
            let count = v
                .model
                .as_ref()
                .map_or(0, VoxelPreview::color_count)
                .min(256);
            let labels = std::iter::once("原始调色板".into())
                .chain((1..=count).map(|i| format!("阵营色 {i}")))
                .collect();
            if let Some(i) = menu(w, labels, v.house.map_or(0, |a| usize::from(a) + 1)) {
                v.apply_pose(v.frame, i.checked_sub(1).map(|a| a as u8), v.turret)?;
            }
        }
        TURRET => {
            let nums: Vec<_> = v
                .model
                .iter()
                .flat_map(VoxelPreview::turret_numbers)
                .collect();
            if !nums.is_empty() {
                let labels = nums
                    .iter()
                    .map(|n| {
                        if *n == 0 {
                            "默认".into()
                        } else {
                            format!("炮塔 {n}")
                        }
                    })
                    .collect();
                if let Some(i) = menu(
                    w,
                    labels,
                    nums.iter().position(|&n| Some(n) == v.turret).unwrap_or(0),
                ) {
                    v.apply_pose(v.frame, v.house, Some(nums[i]))?;
                }
            }
        }
        RESET_LIGHT => {
            v.set_lighting(PreviewLighting::default())?;
            sync(w, v);
        }
        EXPORT_LIGHT => {
            if let Some(p) = export_lighting(w, v.lighting)? {
                v.status = format!("已导出光照配置   {}", p.display());
            }
        }
        EXPORT => png(w, v)?,
        ONE | ALL | COMPARE => {
            v.studio.mode = id;
            v.studio.zoom = 0.;
        }
        NATIVE | SURFACE => v.studio.fine = id == SURFACE,
        PLAY => v.studio.play = !v.studio.play && v.frame_count > 1,
        FIT => v.studio.zoom = 0.,
        SMALLER | LARGER => {
            let z = if v.studio.zoom == 0. {
                {
                    let dpi = unsafe { GetDpiForWindow(w) };
                    fit(v, dims(w, dpi), dpi)
                }
            } else {
                v.studio.zoom
            };
            v.studio.zoom = (if id == LARGER { z * 1.25 } else { z / 1.25 }).clamp(0.01, 64.);
        }
        PIXELS => v.studio.zoom = 1.,
        _ if (DIR..DIR + 8).contains(&id) => {
            v.studio.angle = (id - DIR) as usize;
            if v.studio.mode == ALL {
                v.studio.mode = ONE;
                v.studio.zoom = 0.;
            }
        }
        _ if (BACK..BACK + 3).contains(&id) => v.studio.bg = (id - BACK) as usize,
        _ if (PICK..PICK + 256).contains(&id) => {
            v.apply_pose(v.frame, Some((id - PICK) as u8), v.turret)?
        }
        _ if (LIGHT..LIGHT + 2).contains(&id) => v.set_lighting(PreviewLighting {
            ts_diffuse: id != LIGHT,
            ..v.lighting
        })?,
        _ if (TIME..TIME + 3).contains(&id) => v.set_lighting(PreviewLighting {
            map: MAP_TIMES[(id - TIME) as usize].0,
            ..v.lighting
        })?,
        _ => {}
    }
    Ok(())
}
pub(super) fn action(w: HWND, v: &mut Viewer, id: u16) {
    let running = v.studio.play;
    if let Err(e) = select(w, v, id) {
        v.status = format!("{e:#}");
        v.studio.play = false;
    }
    if v.frame_count <= 1 {
        v.studio.play = false;
    }
    unsafe {
        if running != v.studio.play {
            if v.studio.play {
                SetTimer(w, 1, 125, None);
            } else {
                KillTimer(w, 1);
            }
        }
        InvalidateRect(w, null(), 0);
    }
}
pub(super) fn shortcut(w: HWND, v: &mut Viewer, key: usize) {
    let ctrl = unsafe { GetKeyState(17) } < 0;
    let id = match key {
        37 | 39 => DIR + ((v.studio.angle + if key == 37 { 7 } else { 1 }) % 8) as u16,
        49..=51 => ONE + (key - 49) as u16,
        32 => PLAY,
        219 => PREVIOUS_FRAME,
        221 => NEXT_FRAME,
        70 | 48 => FIT,
        80 => PIXELS,
        187 | 107 => LARGER,
        189 | 109 => SMALLER,
        79 if ctrl => OPEN_FILE,
        83 if ctrl => EXPORT,
        86 => {
            if v.studio.fine {
                NATIVE
            } else {
                SURFACE
            }
        }
        9 => {
            unsafe {
                SetFocus(v.name_box);
            }
            return;
        }
        _ => return,
    };
    action(w, v, id);
}
pub(super) fn pointer(w: HWND, v: &mut Viewer, dpi: u32, msg: u32, wp: usize, lp: isize) {
    if msg == WM_CAPTURECHANGED {
        v.studio.pressed = 0;
        return;
    }
    if msg == WM_MOUSEWHEEL {
        action(
            w,
            v,
            if (wp >> 16) as i16 > 0 {
                LARGER
            } else {
                SMALLER
            },
        );
        return;
    }
    let x = (lp as i16 as i32) * 96 / dpi as i32;
    let y = ((lp >> 16) as i16 as i32) * 96 / dpi as i32;
    let id = v.studio.hit(x, y);
    if v.studio.hover != id {
        v.studio.hover = id;
        unsafe {
            InvalidateRect(w, null(), 0);
        }
    }
    if msg == WM_LBUTTONDOWN {
        let focused = unsafe { GetFocus() };
        if !focused.is_null() {
            let edit_id = unsafe { GetDlgCtrlID(focused) } as u16;
            if (120..123).contains(&edit_id) {
                commit_number(w, v, edit_id);
            }
        }
        unsafe {
            SetFocus(w);
            SetCapture(w);
        }
        v.studio.pressed = id;
        v.studio.start = x;
    }
    let pressed = v.studio.pressed;
    if (110..113).contains(&pressed) && msg != WM_LBUTTONUP {
        let i = (pressed - 110) as usize;
        let s = &LIGHT_SLIDERS[i];
        let t = ((x - dims(w, dpi)[0] + PAD - 24) as f32 / (PAD - 48) as f32).clamp(0., 1.);
        let value = s.min + (t * f32::from(s.max - s.min)).round() as i16;
        if value != values(v)[i] {
            light(w, v, i, value);
        }
    } else if pressed == TURN && msg == WM_MOUSEMOVE {
        let turns = (x - v.studio.start) / 42;
        if turns != 0 {
            v.studio.start += 42 * turns;
            v.studio.angle = (v.studio.angle as i32 + turns).rem_euclid(8) as usize;
            unsafe {
                InvalidateRect(w, null(), 0);
            }
        }
    }
    if msg == WM_LBUTTONUP {
        v.studio.pressed = 0;
        unsafe {
            ReleaseCapture();
        }
        if id != 0 && id == pressed && id != TURN {
            action(w, v, id);
        }
    }
}

// All UI dimensions are logical pixels, image clipping and sampling are
// performed in the DIB's physical pixels.
struct Canvas {
    dc: HDC,
    bits: *mut u32,
    size: [i32; 2],
    dpi: u32,
    fonts: [HFONT; 4],
    hits: Vec<(Box2, u16)>,
    hover: u16,
}
impl Canvas {
    fn px(&self, v: i32) -> i32 {
        dpi_pixels(v, self.dpi)
    }
    fn rect(&self, [x, y, w, h]: Box2) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
    fn fill(&self, b: Box2, ink: Ink) {
        unsafe {
            SetDCBrushColor(self.dc, color(ink));
            FillRect(self.dc, &self.rect(b), GetStockObject(DC_BRUSH));
        }
    }
    fn round(&self, b: Box2, r: i32, ink: Ink) {
        let a = self.rect(b);
        let radius = self.px(2 * r);
        unsafe {
            SetDCBrushColor(self.dc, color(ink));
            RoundRect(self.dc, a.left, a.top, a.right, a.bottom, radius, radius);
        }
    }
    fn label(&self, b: Box2, text: &str, ink: Ink, font: usize, align: u32) {
        let mut r = self.rect(b);
        unsafe {
            SetTextColor(self.dc, color(ink));
            SelectObject(self.dc, self.fonts[font]);
            DrawTextW(
                self.dc,
                wide(text).as_ptr(),
                -1,
                &mut r,
                align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
    }
    fn button(&mut self, b: Box2, id: u16, text: &str, active: bool) {
        let bright = id == EXPORT;
        let hot = self.hover == id && id != 0;
        let bg = if bright {
            if hot { [147, 242, 217] } else { MINT }
        } else if active {
            ACTIVE
        } else if hot {
            [58, 69, 85]
        } else {
            INPUT
        };
        self.round(b, 6, bg);
        self.label(
            b,
            text,
            if bright {
                BG
            } else if active {
                MINT
            } else if id == 0 {
                MUTED
            } else {
                TEXT
            },
            1,
            DT_CENTER,
        );
        if id != 0 {
            self.hits.push((b, id));
        }
    }
    fn segments(&mut self, b: Box2, start: u16, labels: &[&str], selected: u16) {
        self.round(b, 7, BG);
        let [x, y, w, h] = b;
        let n = labels.len() as i32;
        for (i, &text) in labels.iter().enumerate() {
            let id = start + i as u16;
            let a = i as i32 * (w - 6) / n;
            let cell = [x + 3 + a, y + 3, (i as i32 + 1) * (w - 6) / n - a, h - 6];
            if id == selected || id == self.hover {
                self.round(cell, 5, if id == selected { ACTIVE } else { INPUT });
            }
            self.label(
                cell,
                text,
                if id == selected {
                    MINT
                } else if id == self.hover {
                    TEXT
                } else {
                    MUTED
                },
                1,
                DT_CENTER,
            );
            self.hits.push((cell, id));
        }
    }
    fn logo(&self) {
        for (points, ink) in [
            ([(18, 21), (32, 14), (46, 21), (32, 28)], MINT),
            ([(18, 23), (31, 30), (31, 44), (18, 37)], [65, 173, 157]),
            ([(33, 30), (46, 23), (46, 37), (33, 44)], [41, 127, 122]),
        ] {
            let poly = points.map(|(x, y)| POINT {
                x: self.px(x),
                y: self.px(y),
            });
            unsafe {
                SetDCBrushColor(self.dc, color(ink));
                Polygon(self.dc, poly.as_ptr(), 4);
            }
        }
    }
    fn model(&self, face: &FacingImage, b: Box2, scale: f32, bounds: [i32; 4]) {
        let [ox, oy, width, height] = bounds;
        let rect = self.rect(b);
        let x = (rect.left + rect.right) as f32 * 0.5
            + scale * ((face.origin[0] - ox) as f32 - width as f32 * 0.5);
        let y = (rect.top + rect.bottom) as f32 * 0.5
            + scale * ((face.origin[1] - oy) as f32 - height as f32 * 0.5);
        let src = &face.image;
        if src.w == 0 || src.h == 0 || scale <= 0. {
            return;
        }
        let (x, y) = (x.round() as i32, y.round() as i32);
        let [w, h] = self.size;
        // SAFETY: this top-down 32-bit DIB is owned exclusively by the current
        // paint call. Flush outstanding GDI writes before accessing its pixels.
        let pixels = unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, w as usize * h as usize)
        };
        let end_x = (x + (src.w as f32 * scale).round() as i32)
            .min(rect.right)
            .min(w);
        let end_y = (y + (src.h as f32 * scale).round() as i32)
            .min(rect.bottom)
            .min(h);
        for py in y.max(rect.top).max(0)..end_y {
            let sy = (((py - y) as f32 + 0.5) / scale) as usize;
            for px in x.max(rect.left).max(0)..end_x {
                let sx = (((px - x) as f32 + 0.5) / scale) as usize;
                if sx >= src.w as usize || sy >= src.h as usize {
                    continue;
                }
                let at = (sy * src.w as usize + sx) * 4;
                let a = u32::from(src.data[at + 3]);
                if a == 0 {
                    continue;
                }
                let dest = &mut pixels[(py * w + px) as usize];
                let mix = |byte: u8, shift: u32| {
                    (u32::from(byte) * a + ((*dest >> shift) & 255) * (255 - a) + 127) / 255
                };
                *dest = (mix(src.data[at], 16) << 16)
                    | (mix(src.data[at + 1], 8) << 8)
                    | mix(src.data[at + 2], 0);
            }
        }
    }
}
fn bounds(v: &Viewer) -> Box2 {
    let left = v.faces.iter().map(|f| f.origin[0]).min().unwrap_or(0);
    let top = v.faces.iter().map(|f| f.origin[1]).min().unwrap_or(0);
    let w = v
        .faces
        .iter()
        .map(|f| f.origin[0] + f.image.w as i32 - left)
        .max()
        .unwrap_or(1);
    let h = v
        .faces
        .iter()
        .map(|f| f.origin[1] + f.image.h as i32 - top)
        .max()
        .unwrap_or(1);
    [left, top, w.max(1), h.max(1)]
}
fn fit(v: &Viewer, [w, h]: [i32; 2], dpi: u32) -> f32 {
    let [_, _, bw, bh] = bounds(v);
    let (cols, rows) = match v.studio.mode {
        COMPARE => (2, 1),
        ALL => (4, 2),
        _ => (1, 1),
    };
    // Store manual zoom in physical pixels, including across monitor changes.
    let room_x = ((w - PAD) / cols - 22).max(1);
    let room_y = ((h - 278) / rows - if rows == 1 { 76 } else { 38 }).max(1);
    let scale =
        (room_x as f32 / bw as f32).min(room_y as f32 / bh as f32) * 0.95 * dpi as f32 / 96.;
    if scale < 2.0 {
        scale.max(0.01)
    } else {
        scale.floor().min(32.)
    }
}
fn render(c: &mut Canvas, v: &Viewer, [w, h]: [i32; 2]) {
    let s = &v.studio;
    let edge = w - PAD;
    let x = edge + 18;
    let width = PAD - 36;
    let bottom = h - 30;
    let tray = bottom - 139;
    c.fill([0, 0, w, h], BG);
    c.fill([0, 0, w, 57], BAR);
    c.logo();
    c.label([56, 0, 141, 56], "VXL 查看器", TEXT, 3, DT_LEFT);
    c.fill([177, 16, 1, 25], LINE);
    c.button([197, 13, 110, 31], OPEN_FILE, "打开 VXL…", false);
    let name = field(w, h, NAME_BOX);
    c.round(name, 6, INPUT);
    c.button(
        [name[0] + name[2] + 6, 13, 96, 31],
        OPEN_ARCHIVE,
        "从档案读取",
        false,
    );
    c.button(
        [w - 136, 12, 118, 33],
        if v.model.is_some() { EXPORT } else { 0 },
        "导出 PNG",
        false,
    );
    c.fill([0, 56, w, 1], LINE);
    c.fill([edge, 57, PAD, bottom - 57], PANEL);
    c.fill([edge, 57, 1, bottom - 57], LINE);
    // Stage and view selector.
    c.fill([0, 57, edge, 52], PANEL);
    c.segments(
        [14, 66, 238, 34],
        ONE,
        &["单视图", "八方向", "对比"],
        s.mode,
    );
    let zoom = if s.zoom == 0. {
        fit(v, [w, h], c.dpi)
    } else {
        s.zoom
    };
    let z = edge - 216;
    c.button([z - 61, 68, 53, 30], PIXELS, "1:1", s.zoom == 1.);
    c.button([z, 68, 32, 30], SMALLER, "−", false);
    c.label(
        [z + 32, 68, 66, 30],
        &format!("{:.0}%", zoom * 100.),
        TEXT,
        1,
        DT_CENTER,
    );
    c.button([z + 98, 68, 32, 30], LARGER, "+", false);
    c.button([z + 138, 68, 62, 30], FIT, "适应", s.zoom == 0.);
    let stage = [0, 109, edge, tray - 109];
    let bg = STAGES[s.bg];
    c.fill(stage, bg);
    c.hits.push((stage, TURN));
    let ink = if s.bg == 1 { BG } else { TEXT };
    let dot = if s.bg == 0 {
        [49, 59, 71]
    } else {
        bg.map(|ch| ch.saturating_sub(26))
    };
    for a in (edge / 2 % 24..edge).step_by(24) {
        for b in (119..tray).step_by(24) {
            c.fill([a, b, 1, 1], dot);
        }
    }
    let box_all = bounds(v);
    let faces = if s.fine { &v.detail } else { &v.faces };
    let scale = zoom;
    if let Some(model) = &v.model {
        if s.mode == ALL {
            for (i, face) in faces.iter().enumerate() {
                let l = (i as i32 % 4) * edge / 4;
                let t = 109 + i as i32 / 4 * stage[3] / 2;
                let b = [l, t, edge / 4, stage[3] / 2];
                c.model(face, [l + 2, t + 2, b[2] - 4, b[3] - 30], scale, box_all);
                c.label(
                    [l, t + b[3] - 27, b[2], 22],
                    FACINGS[i].1,
                    ink,
                    2,
                    DT_CENTER,
                );
                c.hits.push((b, DIR + i as u16));
                if i % 4 != 0 {
                    c.fill([l, t, 1, b[3]], dot);
                }
            }
            c.fill([0, 109 + stage[3] / 2, edge, 1], dot);
        } else {
            let n = if s.mode == COMPARE { 2 } else { 1 };
            for side in 0..n {
                let fine = if n == 2 { side == 1 } else { s.fine };
                let face = if fine {
                    &v.detail[s.angle]
                } else {
                    &v.faces[s.angle]
                };
                let l = edge * side / n;
                let cell = edge / n;
                c.model(face, [l, 143, cell, tray - 175], scale, box_all);
                let tag = if fine { "精细 2×" } else { "原版" };
                if n == 2 {
                    c.round([l + 16, 124, 84, 26], 5, if fine { ACTIVE } else { INPUT });
                    c.label(
                        [l + 16, 124, 84, 26],
                        tag,
                        if fine { MINT } else { TEXT },
                        1,
                        DT_CENTER,
                    );
                } else {
                    c.label(
                        [18, 120, edge - 165, 28],
                        &format!("{}.vxl", model.name),
                        ink,
                        2,
                        DT_LEFT,
                    );
                    c.label(
                        [edge - 152, 120, 132, 28],
                        &format!("{}   /   {}", NAMES[s.angle], FACINGS[s.angle].1),
                        ink,
                        1,
                        DT_RIGHT,
                    );
                }
            }
            if n == 2 {
                c.fill([edge / 2, 109, 1, stage[3]], dot);
            }
            c.label(
                [17, tray - 33, edge - 180, 24],
                "拖动切换朝向    ·    滚轮缩放",
                if s.bg == 0 { MUTED } else { ink },
                0,
                DT_LEFT,
            );
            for (i, &col) in STAGES.iter().enumerate() {
                let b = [edge - 99 + i as i32 * 27, tray - 32, 21, 21];
                c.round(b, 5, if i == s.bg { MINT } else { LINE });
                c.round([b[0] + 2, b[1] + 2, 17, 17], 4, col);
                c.hits.push((b, BACK + i as u16));
            }
        }
    } else {
        c.label(
            [12, 109, edge - 24, stage[3]],
            "拖入 .vxl 文件，或在上方输入档案名",
            TEXT,
            3,
            DT_CENTER,
        );
    }
    // Pose strip. Native offsets stay registered across the eight directions.
    c.fill([0, tray, edge, bottom - tray], BAR);
    c.fill([0, tray, edge, 1], LINE);
    c.label([16, tray + 5, 126, 33], "朝向", TEXT, 2, DT_LEFT);
    let key = |id| if v.frame_count > 1 { id } else { 0 };
    c.label(
        [edge - 294, tray + 6, 126, 30],
        &format!(
            "HVA   {} / {}",
            if v.model.is_some() { v.frame + 1 } else { 0 },
            v.frame_count
        ),
        MUTED,
        1,
        DT_RIGHT,
    );
    c.button(
        [edge - 156, tray + 8, 36, 27],
        key(PREVIOUS_FRAME),
        "‹",
        false,
    );
    c.button(
        [edge - 115, tray + 8, 58, 27],
        key(PLAY),
        if s.play { "暂停" } else { "播放" },
        s.play,
    );
    c.button([edge - 52, tray + 8, 36, 27], key(NEXT_FRAME), "›", false);
    for (i, face) in faces.iter().enumerate() {
        let j = i as i32;
        let l = 15 + j * (edge - 24) / 8;
        let width = 15 + (j + 1) * (edge - 24) / 8 - l - 6;
        let top = tray + 43;
        let id = DIR + i as u16;
        let selected = s.angle == i;
        let b = [l, top, width, 83];
        c.round(
            b,
            7,
            if selected {
                MINT
            } else if s.hover == id {
                MUTED
            } else {
                LINE
            },
        );
        c.round(
            [l + 1, top + 1, width - 2, 81],
            6,
            if selected { [29, 61, 60] } else { PANEL },
        );
        let mini = ((width - 9) as f32 / box_all[2] as f32)
            .min(49. / box_all[3] as f32)
            .min(2.);
        c.model(
            face,
            [l + 3, top + 4, width - 6, 54],
            mini * c.dpi as f32 / 96.,
            box_all,
        );
        c.label(
            [l, top + 57, width, 20],
            FACINGS[i].1,
            if selected { MINT } else { MUTED },
            0,
            DT_CENTER,
        );
        c.hits.push((b, id));
    }
    // Inspector.
    // On a short high-DPI desktop omit the two group headings. Keep all
    // controls, their hit areas and the native edit fields reachable.
    let compact = h < 578;
    let row = |normal, short| if compact { short } else { normal };
    if !compact {
        c.label([x, 67, width, 30], "渲染模式", TEXT, 2, DT_LEFT);
    }
    c.segments(
        [x, row(101, 61), width, 36],
        NATIVE,
        &["原版", "精细 2×"],
        if s.fine { SURFACE } else { NATIVE },
    );
    c.label([x, row(147, 101), 60, 30], "炮塔", MUTED, 1, DT_LEFT);
    let turret = match v.turret {
        None => "无".into(),
        Some(0) => "默认".into(),
        Some(k) => format!("炮塔 {k}"),
    };
    let multi = v
        .model
        .as_ref()
        .is_some_and(|m| m.turret_numbers().count() > 1);
    c.button(
        [x + 77, row(147, 101), width - 77, 30],
        if multi { TURRET } else { 0 },
        &if multi {
            format!("{turret}    ▾")
        } else {
            turret
        },
        false,
    );
    c.label([x, row(188, 135), 64, 27], "阵营色", MUTED, 1, DT_LEFT);
    let count = v.model.as_ref().map_or(0, VoxelPreview::color_count);
    let swatches = count.min(6);
    let start = v
        .house
        .map_or(0, |id| usize::from(id) / 6 * 6)
        .min(count.saturating_sub(swatches));
    for k in start..start + swatches {
        if let Some(col) = v.model.as_ref().and_then(|m| m.swatch(k as u8)) {
            let l = x + 67 + (k - start) as i32 * 25;
            let b = [l, row(190, 137), 22, 22];
            c.round(
                b,
                11,
                if v.house == Some(k as u8) {
                    TEXT
                } else {
                    PANEL
                },
            );
            c.round([l + 2, row(192, 139), 18, 18], 9, PANEL);
            c.round([l + 4, row(194, 141), 14, 14], 7, col);
            c.hits.push((b, PICK + k as u16));
        }
    }
    if count > 0 {
        c.button([x + 221, row(189, 136), 31, 24], HOUSE_COLOR, "···", false);
    } else {
        c.label([x + 77, row(188, 135), 160, 27], "原始调色板", MUTED, 1, DT_LEFT);
    }
    if !compact {
        c.fill([x, 225, width, 1], LINE);
        c.label([x, 234, width, 30], "环境与光照", TEXT, 2, DT_LEFT);
    }
    c.segments(
        [x, row(269, 165), width, 36],
        TIME,
        &["白天", "黄昏", "夜晚"],
        TIME + MAP_TIMES
            .iter()
            .position(|t| t.0 == v.lighting.map)
            .unwrap_or(0) as u16,
    );
    for (i, (slider, value)) in LIGHT_SLIDERS.iter().zip(values(v)).enumerate() {
        let y = y_for(h, i as i32);
        c.label([x, y, 142, 22], slider.caption, MUTED, 1, DT_LEFT);
        c.round(field(w, h, slider.id + 10), 5, INPUT);
        c.label([w - 32, y, 24, 22], slider.unit, MUTED, 1, DT_LEFT);
        let length = PAD - 48;
        let fraction = f32::from(value - slider.min) / f32::from(slider.max - slider.min);
        let d = (length as f32 * fraction).round() as i32;
        c.round([x + 6, y + 34, length, 4], 2, LINE);
        if d > 0 {
            c.round([x + 6, y + 34, d, 4], 2, MINT);
        }
        c.round(
            [x + d, y + 30, 12, 12],
            6,
            if s.hover == slider.id { TEXT } else { MINT },
        );
        c.hits.push(([x, y + 25, width, 22], slider.id));
    }
    let end = y_for(h, 3) + 4;
    c.segments(
        [x, end, width, 34],
        LIGHT,
        &["YR 原版", "TS 漫射"],
        LIGHT + u16::from(v.lighting.ts_diffuse),
    );
    c.button([x, end + 47, 89, 32], RESET_LIGHT, "重置", false);
    c.button(
        [x + 98, end + 47, width - 98, 32],
        EXPORT_LIGHT,
        "导出光照…",
        false,
    );
    if bottom - end >= 186 {
        let y = bottom - 102;
        c.fill([x, y, width, 1], LINE);
        for (i, (keys, caption)) in [
            ("1  /  2  /  3", "切换视图"),
            ("V", "切换渲染模式"),
            ("←   →", "旋转朝向"),
        ]
        .iter()
        .enumerate()
        {
            let top = y + 10 + i as i32 * 27;
            c.label([x, top, 150, 24], caption, MUTED, 0, DT_LEFT);
            c.label([x + 150, top, width - 2 - 150, 24], keys, TEXT, 0, DT_RIGHT);
        }
    }
    c.fill([0, bottom, w, 30], BAR);
    c.fill([0, bottom, w, 1], LINE);
    c.round(
        [16, bottom + 12, 7, 7],
        4,
        if v.model.is_some() {
            MINT
        } else {
            [251, 166, 110]
        },
    );
    c.label([31, bottom, w - 160, 30], &v.status, MUTED, 0, DT_LEFT);
    if let Some(face) = faces.get(s.angle) {
        c.label(
            [w - 133, bottom, 115, 30],
            &format!("{} × {} px", face.image.w, face.image.h),
            MUTED,
            0,
            DT_RIGHT,
        );
    }
}

// SAFETY: the HWND, DC, DIB and selected objects are confined to this
// paint, and all objects are deselected before being released.
pub(super) fn paint(w: HWND, v: &mut Viewer, state: &ViewerWindow, msg: u32, param: usize) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let dst = if msg == WM_PAINT {
            BeginPaint(w, &mut paint)
        } else {
            param as HDC
        };
        let mut client = RECT::default();
        GetClientRect(w, &mut client);
        let [width, height] = [client.right, client.bottom];
        if width > 0 && height > 0 && !dst.is_null() {
            let dib = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut data = null_mut();
            let bitmap = CreateDIBSection(dst, &dib, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            let dc = CreateCompatibleDC(dst);
            if !dc.is_null() && !bitmap.is_null() && !data.is_null() {
                let old = SelectObject(dc, bitmap);
                let dpi = state.dpi.get();
                let fonts = [(12, 400), (14, 400), (15, 600), (18, 600)].map(|(size, weight)| {
                    CreateFontW(
                        -dpi_pixels(size, dpi),
                        0,
                        0,
                        0,
                        weight,
                        0,
                        0,
                        0,
                        1,
                        0,
                        0,
                        5,
                        0,
                        wide("Microsoft YaHei UI").as_ptr(),
                    )
                });
                let old_font = SelectObject(dc, state.font());
                SetBkMode(dc, TRANSPARENT as i32);
                SelectObject(dc, GetStockObject(DC_BRUSH));
                SelectObject(dc, GetStockObject(NULL_PEN));
                let mut c = Canvas {
                    dc,
                    dpi,
                    fonts,
                    bits: data.cast(),
                    size: [width, height],
                    hits: Vec::new(),
                    hover: v.studio.hover,
                };
                render(&mut c, v, dims(w, dpi));
                v.studio.hits = c.hits;
                BitBlt(dst, 0, 0, width, height, dc, 0, 0, SRCCOPY);
                SelectObject(dc, old_font);
                SelectObject(dc, old);
                for font in fonts {
                    if !font.is_null() {
                        DeleteObject(font);
                    }
                }
            }
            if !dc.is_null() {
                DeleteDC(dc);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
        }
        if msg == WM_PAINT {
            EndPaint(w, &paint);
        }
    }
}
