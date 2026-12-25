//! Read-only observations and exclusive, offline development commands.
//! Projection is strictly local. Nothing about wall time, selection or
//! rendering enters the deterministic plugin VM.
use super::*;
use crate::app::match_runtime::state::MatchState;
use crate::sim::ext_modules::PreparedExtModules;
use winit::keyboard::KeyCode;

#[derive(Default)]
pub(super) struct Inspector {
    pub open: bool,
    pub paused: bool,
    owns_pause: bool,
    pub rect: Rect,
    pub micros: u64,
    page: usize,
    offset: usize,
    notice: Option<(String, bool)>,
    loads: u32,
    pane_len: usize,
}

fn available(s: &MatchState) -> bool {
    s.live_network.is_none()
        && !s.match_diagnostics.is_replay_playback()
        && s.sim_runtime
            .runtime()
            .is_some_and(|r| !r.simulation.session().execution_topology().is_lockstep())
        && !s.match_presentation.in_game_menu.is_open()
}
fn inspector(s: &mut MatchState) -> Option<&mut Gameplay> {
    s.ui_modules.as_mut()?.gameplay.as_mut()
}

fn reload(state: &mut AppState, logic: bool) -> Result<&'static str, String> {
    let s = &mut state.match_state;
    let hud = inspector(s).ok_or("no gameplay project")?;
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
        let assets = state
            .process_assets
            .manager()
            .ok_or("asset catalogue absent")?;
        let bytes = PreparedExtModules::read_mod_file(assets)?.ok_or("no rules found")?;
        // Reclaim any lent tick at a complete frame boundary. The load
        // function swaps atomically or leaves both old VMs untouched.
        let (r, _) = s
            .sim_runtime
            .tick_parts()
            .ok_or("simulation not installed")?;
        r.simulation.reload_gameplay_logic(&bytes)?
    } else {
        false
    };
    let hud = inspector(s).ok_or("gameplay project was detached")?;
    fresh.dev = std::mem::take(&mut hud.dev);
    fresh.dev.loads = fresh.dev.loads.saturating_add(1);
    fresh.revision = hud.revision.wrapping_add(1);
    *hud = fresh;
    Ok(if changed {
        "已重载规则和界面，本局记录一致"
    } else if logic {
        "规则未变化，已重载界面"
    } else {
        "已重载界面，模拟未变"
    })
}

pub(crate) fn paused_key(state: &mut AppState, code: KeyCode, pressed: bool, repeat: bool) -> bool {
    let s = &mut state.match_state;
    if !s.debug_pause
        || s.local_modal_paused()
        || !inspector(s).is_some_and(|h| h.dev.open && h.dev.owns_pause)
    {
        return false;
    }
    key(state, code, pressed, repeat)
}

pub(crate) fn key(state: &mut AppState, code: KeyCode, pressed: bool, repeat: bool) -> bool {
    use KeyCode::*;
    if !matches!(code, F12 | F5 | F6 | F8 | F9 | F10 | PageUp | PageDown) {
        return false;
    }
    if !available(&state.match_state) {
        return false;
    }
    let Some(h) = inspector(&mut state.match_state) else {
        return false;
    };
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
            } else if !state.match_state.paused() {
                inspector(&mut state.match_state).unwrap().dev.owns_pause = true;
                state.match_state.debug_pause = true;
            }
        }
        F10 => {
            if h.dev.owns_pause && state.match_state.debug_pause {
                state.diag.frame_step.request();
            } else if let Some(h) = inspector(&mut state.match_state) {
                h.dev.notice = Some(("请先按 F8 暂停".into(), true));
            }
        }
        F5 | F6 => {
            let msg = match reload(state, code == F5) {
                Ok(msg) => {
                    log::info!(target:"gameplay","SDK {code:?}: {msg}");
                    (msg.into(), false)
                }
                Err(msg) => {
                    log::warn!(target:"gameplay","SDK {code:?} kept previous: {msg}");
                    (format!("未替换  {msg}"), true)
                }
            };
            if let Some(h) = inspector(&mut state.match_state) {
                h.dev.offset = 0;
                h.dev.notice = Some(msg);
            }
        }
        _ => return false,
    }
    if resume {
        state.match_state.debug_pause = false;
        state.diag.frame_step.consume();
        state.platform.frame_pacer.reset_for_immediate_frame();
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
        canvas: Rect,
        huds: &[Hud],
        selected: i64,
        mon: u32,
    ) {
        if !self.open {
            return;
        }
        let sim = &view.runtime.simulation;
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
                rows.extend(values.fields(scope).take(512).map(|(k, v)| {
                    (
                        format!("  {k}   {v}"),
                        if k.contains(":mod.") { AMBER } else { INK },
                    )
                }));
            }
        };
        match self.page {
            0 => {
                if selected > 0
                    && let Some(unit) = sim.entities().get(selected as u64)
                {
                    fields(
                        selected,
                        format!(
                            "#{}   HP {}   ({}, {})",
                            selected,
                            unit.health.current(),
                            unit.position.rx(),
                            unit.position.ry()
                        ),
                        MINT,
                    );
                } else {
                    rows.push(("选中单位以查看属性和修正来源".into(), DIM));
                }
                if let Some(values) = modules.gameplay_view() {
                    rows.push(("最近事件".into(), MINT));
                    rows.extend(values.trace().rev().take(8).map(|s| (s.to_owned(), INK)));
                }
            }
            1 => {
                fields(view.viewer.house, "当前玩家".into(), MINT);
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
                rows.push((
                    format!("最近一帧模拟消耗  {:?} ops", modules.last_frame_ops()),
                    INK,
                ));
                rows.push(("每 10 帧采样    每次回调单独限额".into(), DIM));
                if let Some(v) = modules.gameplay_view() {
                    for hud in huds {
                        let n = |key: &str| v.get(-1, &format!("{}:{key}", hud.id)).unwrap_or(0);
                        let limit = n("budget").max(1);
                        let peak = n("peak");
                        rows.push((hud.id.clone(), MINT));
                        rows.push((
                            format!(
                                "  调用 {}   合计 {}   峰值 {peak} / {limit}",
                                n("calls"),
                                n("ops")
                            ),
                            if peak > limit * 8 / 10 { AMBER } else { INK },
                        ));
                    }
                }
            }
            _ => {
                rows.push(("本局最近 64 条事件    新 → 旧".into(), MINT));
                if let Some(values) = modules.gameplay_view() {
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
