//! Read-only observations and exclusive, offline development commands.
//! Projection is strictly local. Nothing about wall time, selection or
//! rendering enters the deterministic plugin VM.
use super::*;
use crate::app::diagnostics::state::DebugFrameStep;
use crate::app::match_runtime::frame_pacer::LocalFramePacer;
use crate::app::match_runtime::sim_host::SimHost;
use crate::assets::asset_manager::AssetManager;
use crate::sim::ext_modules::PreparedExtModules;
use winit::keyboard::KeyCode;

#[derive(Default)]
pub(super) struct Inspector {
    pub open: bool,
    pub paused: bool,
    pub full_trace: bool,
    owns_pause: bool,
    pub rect: Rect,
    pub micros: u64,
    page: usize,
    offset: usize,
    notice: Option<(String, bool)>,
    loads: u32,
    pane_len: usize,
}

pub(in crate::app::ui_modules) struct Session<'a> {
    pub hud: &'a mut Gameplay,
    pub host: &'a mut SimHost,
    pub debug_pause: &'a mut bool,
    pub paused: bool,
}

pub(crate) struct InspectorControls<'a> {
    pub assets: Option<&'a AssetManager>,
    pub frame_step: &'a mut DebugFrameStep,
    pub pacer: &'a mut LocalFramePacer,
    pub paused_event: bool,
}

pub(super) fn reload(
    hud: &mut Gameplay,
    host: &mut SimHost,
    assets: Option<&AssetManager>,
    logic: bool,
) -> Result<(&'static str, bool), String> {
    if hud.pressed != 0 || hud.armed.is_some() || !hud.packets.is_empty() {
        return Err("finish input before reloading".into());
    }
    let mut fresh = Gameplay::read(&hud.root)?;
    crate::sim::gameplay_sdk::check::validate_directory(&hud.root)?;
    if !fresh
        .huds
        .iter()
        .map(|p| &p.id)
        .eq(hud.huds.iter().map(|p| &p.id))
    {
        return Err("changed plugin order requires restart".into());
    }
    let changed = if logic {
        let assets = assets.ok_or("asset catalogue absent")?;
        let bytes = PreparedExtModules::read_mod_file(assets)?.ok_or("no rules found")?;
        // Reclaim any lent tick at a complete frame boundary. The load
        // function swaps atomically or leaves both old VMs untouched.
        let (r, _) = host.tick_parts().ok_or("simulation not installed")?;
        r.simulation.reload_gameplay_logic(&bytes)?
    } else {
        false
    };
    fresh.dev = std::mem::take(&mut hud.dev);
    fresh.dev.loads = fresh.dev.loads.saturating_add(1);
    fresh.revision = hud.revision.wrapping_add(1);
    *hud = fresh;
    let message = if changed {
        "已重载规则和界面，本局记录一致"
    } else if logic {
        "规则未变化，已重载界面"
    } else {
        "已重载界面，模拟未变"
    };
    Ok((message, changed))
}

pub(in crate::app::ui_modules) fn handles(code: KeyCode) -> bool {
    use KeyCode::*;
    matches!(code, F12 | F5 | F6 | F8 | F9 | F10 | PageUp | PageDown)
}

pub(in crate::app::ui_modules) fn key(
    session: Session<'_>,
    controls: InspectorControls<'_>,
    code: KeyCode,
    pressed: bool,
    repeat: bool,
) -> bool {
    use KeyCode::*;
    let Session {
        hud: h,
        host,
        debug_pause,
        paused,
    } = session;
    if controls.paused_event && !(*debug_pause && h.dev.open && h.dev.owns_pause) {
        return false;
    }
    if code != F12 && !h.dev.open {
        return false;
    }
    if !pressed || repeat {
        return true;
    }
    h.dirty = true;
    let mut resume = false;
    match code {
        F12 => {
            h.dev.open = !h.dev.open;
            if !h.dev.open && h.dev.owns_pause {
                h.dev.owns_pause = false;
                resume = true;
            }
        }
        F9 => {
            h.dev.page = (h.dev.page + 1) % 4;
            h.dev.offset = 0;
        }
        PageUp => h.dev.scroll(-8),
        PageDown => h.dev.scroll(8),
        F8 => {
            if h.dev.owns_pause {
                h.dev.owns_pause = false;
                resume = true;
            } else if !paused {
                h.dev.owns_pause = true;
                *debug_pause = true;
            }
        }
        F10 => {
            if h.dev.owns_pause && *debug_pause {
                controls.frame_step.request();
            } else {
                h.dev.notice = Some(("请先按 F8 暂停".into(), true));
            }
        }
        F5 | F6 => {
            let msg = match reload(h, host, controls.assets, code == F5) {
                Ok((msg, _)) => {
                    log::info!(target:"gameplay","SDK {code:?}: {msg}");
                    (msg.into(), false)
                }
                Err(msg) => {
                    log::warn!(target:"gameplay","SDK {code:?} kept previous: {msg}");
                    (format!("未替换  {msg}"), true)
                }
            };
            h.dev.offset = 0;
            h.dev.notice = Some(msg);
        }
        _ => return false,
    }
    if resume {
        *debug_pause = false;
        controls.frame_step.consume();
        controls.pacer.reset_for_immediate_frame();
    }
    true
}

impl Inspector {
    pub fn scroll(&mut self, delta: i32) {
        self.offset = self
            .offset
            .saturating_add_signed(delta as isize)
            .min(self.pane_len.saturating_sub(1));
    }
    pub fn draw(
        &mut self,
        out: &mut Vec<Shape>,
        view: &ClientView<'_>,
        local: &mut super::LocalState,
        canvas: Rect,
        huds: &[Hud],
        selected: super::Subject,
        mon: u32,
    ) {
        if !self.open {
            return;
        }
        let sim = &view.frame.runtime.simulation;
        let modules = sim.ext_modules();
        let [x0, y0, cw, ch] = canvas;
        let w = (cw - 20).clamp(240, 390);
        let h = (ch - 26).clamp(265, 510);
        let x = x0 + cw - w - 12;
        let y = y0 + 12;
        let rect = [x, y, w, h];
        self.rect = rect;
        let mut rows = Vec::<(String, Color)>::new();
        let mut error = false;
        if let Some((msg, bad)) = &self.notice {
            for part in msg
                .replace(['\r', '\n'], " ")
                .chars()
                .take(192)
                .collect::<Vec<_>>()
                .chunks(36)
            {
                rows.push((part.iter().collect(), if *bad { AMBER } else { MINT }));
            }
            error = *bad;
        }
        for (src, fault) in modules.status() {
            if let Some(s) = fault {
                rows.push((format!("{src:?}   STOP"), AMBER));
                for part in s.chars().take(320).collect::<Vec<_>>().chunks(36) {
                    rows.push((part.iter().collect(), AMBER));
                }
                error = true;
            }
        }
        let mut fields = |scope: i64, title: String, color: Color| {
            rows.push((title, color));
            if let Some(values) = modules.gameplay_view() {
                rows.extend(
                    values
                        .fields(scope)
                        .filter(|(k, _)| {
                            self.full_trace
                                || crate::sim::ext_modules::client_reads::public_hud_field(k)
                        })
                        .take(512)
                        .map(|(k, v)| {
                            let v = super::identity::projection(
                                view,
                                local,
                                selected,
                                scope,
                                k,
                                v,
                                self.full_trace,
                            );
                            (
                                format!("  {k}   {v}"),
                                if k.contains(":mod.") { AMBER } else { INK },
                            )
                        }),
                );
            }
        };
        match self.page {
            0 => {
                if selected.raw > 0
                    && let Some(unit) = sim.entities().get(selected.raw as u64)
                {
                    fields(
                        selected.raw,
                        format!(
                            "#{}   HP {}   ({}, {})",
                            selected.handle,
                            unit.health.current(),
                            unit.position.rx(),
                            unit.position.ry()
                        ),
                        MINT,
                    );
                } else {
                    rows.push(("选中单位以查看属性和修正来源".into(), DIM));
                }
                if self.full_trace
                    && let Some(values) = modules.gameplay_view()
                {
                    rows.push(("最近事件".into(), MINT));
                    rows.extend(values.trace().rev().take(8).map(|s| (s.to_owned(), INK)));
                }
            }
            1 => {
                fields(view.frame.viewer.house, "当前玩家".into(), MINT);
                fields(0, "全局状态".into(), MINT);
                fields(-2, "模式开关".into(), MINT);
            }
            2 => {
                rows.push((
                    format!(
                        "界面  {} µs     控件  {}     重载  {}",
                        self.micros,
                        huds.iter().map(|h| h.widgets.len()).sum::<usize>(),
                        self.loads
                    ),
                    INK,
                ));
                if self.full_trace {
                    rows.push((
                        format!("最近一帧模拟消耗  {:?} ops", modules.last_frame_ops()),
                        INK,
                    ));
                    rows.push(("每 10 帧统计一次    按模拟帧累计操作数".into(), DIM));
                    if let Some(v) = modules.gameplay_view() {
                        for hud in huds {
                            let n =
                                |key: &str| v.get(-1, &format!("{}:{key}", hud.id)).unwrap_or(0);
                            let limit = n("budget").max(1);
                            let peak = n("peak");
                            rows.push((hud.id.clone(), MINT));
                            let failure = match n("disabled") {
                                1 => Some("运行错误"),
                                2 => Some("回调超出预算"),
                                3 => Some("依赖已停用"),
                                _ => None,
                            };
                            if let Some(reason) = failure {
                                rows.push((
                                    format!("  第 {} 帧已停用 · {reason}", n("failedAt")),
                                    AMBER,
                                ));
                            }
                            rows.push((
                                format!(
                                    "  调用 {}   帧均 {}   单帧最高 {}",
                                    n("calls"),
                                    n("ops"),
                                    n("maxFrame")
                                ),
                                INK,
                            ));
                            rows.push((
                                format!("  单次峰值 {peak}   每帧预算 {limit}"),
                                if n("ops") > limit * 8 / 10 {
                                    AMBER
                                } else {
                                    INK
                                },
                            ));
                            if n("skippedCues") > 0 {
                                rows.push((
                                    format!("  已跳过 {} 次附加特效", n("skippedCues")),
                                    AMBER,
                                ));
                            }
                            if n("ai.total") > 0 || n("ai.active") > 0 {
                                rows.push((
                                    format!(
                                        "  AI {} 单位   本帧 {}   最长等待 {} 帧",
                                        n("ai.active"),
                                        n("ai.steps"),
                                        n("ai.peakLag")
                                    ),
                                    INK,
                                ));
                            }
                        }
                    }
                } else {
                    rows.push(("当前视角仅显示本地界面统计".into(), DIM));
                }
            }
            _ if !self.full_trace => {
                rows.push(("完整事件记录仅供全图观察和开发调试".into(), DIM));
            }
            _ => {
                rows.push(("本局最近 64 条事件    新 → 旧".into(), MINT));
                if let Some(values) = modules.gameplay_view() {
                    rows.extend(
                        values
                            .faults()
                            .map(|(slot, s)| (format!("#{slot}  {s}"), AMBER)),
                    );
                    rows.extend(values.trace().rev().map(|s| (s.to_owned(), INK)));
                }
            }
        }
        let count = ((h - 151) / 20).max(1) as usize;
        self.pane_len = rows.len();
        self.offset = self.offset.min(rows.len().saturating_sub(count));
        let accent = if error { AMBER } else { MINT };
        panel(out, rect, [65, 93, 106, 255], [10, 21, 30, 250]);
        out.push(Shape::Fill([x, y, w, 3], accent));
        let line = |out: &mut Vec<Shape>, dy: i32, text: String, c: Color| {
            label(out, [x + 14, y + dy, w - 28, 20], text, c, false)
        };
        line(
            out,
            12,
            format!(
                "OREO   /   SDK      {}   #{}",
                if self.paused {
                    "已暂停"
                } else {
                    "运行中"
                },
                mon
            ),
            accent,
        );
        line(
            out,
            38,
            format!(
                "0{}    {}       {} - {} / {}",
                self.page + 1,
                ["选中对象", "资源与模式", "性能", "事件记录"][self.page],
                usize::from(!rows.is_empty()) + self.offset,
                (self.offset + count).min(rows.len()),
                rows.len()
            ),
            INK,
        );
        out.push(Shape::Fill([x + 14, y + 65, w - 28, 1], RIM));
        for (i, (s, c)) in rows.into_iter().skip(self.offset).take(count).enumerate() {
            line(out, 73 + 20 * i as i32, s, c);
        }
        out.push(Shape::Fill([x + 14, y + h - 73, w - 28, 1], RIM));
        line(
            out,
            h - 67,
            "F9 切页    PgUp / PgDn 滚动    F12 关闭".into(),
            DIM,
        );
        line(out, h - 46, "F8 暂停或继续    F10 单步".into(), DIM);
        line(out, h - 25, "F5 规则与界面    F6 仅界面".into(), DIM);
    }
}
