//! The Quick Match page `0x117` (proc `0x007A2110`), which the Quick Match
//! runner `0x0079FC40` shows while it talks to the matchbot: a family page
//! (`0x0060C540` accepts it) with the heading, the "Match Status" caption,
//! the status transcript `0x53F`, the status line and Cancel `0x5C0`.
//!
//! The model owns the transcript and Cancel; the runner, its stage machine
//! and what Cancel does belong to the app's WOL owner.

use vera20k_gui::{NodeKind, NodeSpec, Prop, Value};

use crate::ui::lan_shell::LanChatLine;
use crate::ui::shell::descriptor::DialogResourceId;
use crate::ui::shell::geom::{RectPx, ShellScale};
use crate::ui::shell::layout::RectTable;
use crate::ui::shell::layout_data;
use crate::ui::shell::menu_page::{MenuPageButtonSpec, MenuPageLayout, MenuPageSpec};
use crate::ui::shell::page;

pub(crate) const DIALOG: DialogResourceId = DialogResourceId(0x0117);
pub(crate) const CANCEL: u16 = 0x05C0;
pub(crate) const TRANSCRIPT: u16 = 0x053F;
/// The "Match Status" caption (template static `0xFFFF`).
pub(crate) const CAPTION: u16 = 0xFF00;

/// RT_DIALOG `0x117`: no stacked buttons, Cancel on the bottom row. Help
/// keys from the executed `0x006040B0`; Cancel's `WOL:WDTMatchBack`
/// variant (`0x0060583B`) is for mode 3, which no welcome writes.
pub(crate) const PAGE: MenuPageSpec = MenuPageSpec {
    dialog: DIALOG,
    title_key: "GUI:Matching",
    stacked: &[],
    back: MenuPageButtonSpec::new(CANCEL, 257, "GUI:Cancel", "STT:WOLMatchCancel"),
};

/// The caption over the transcript (a left static, `0x50020000`).
pub(crate) const MATCH_STATUS_KEY: &str = "GUI:MatchStatus";

/// `0x005E2AC0`'s limit: a last row shorter than this takes the next dot.
pub(crate) const DOT_ROW_LIMIT: usize = 0x24;

const TRANSCRIPT_HELP: &str = "STT:WOLMatchOutput";

/// `0x117`'s widgets: Cancel, the caption and the transcript (`LBS_NOSEL`:
/// a row press selects nothing it shows, and plays nothing), its rows the
/// page's, inset two pixels each side.
pub(crate) fn spec() -> NodeSpec {
    NodeSpec::new(NodeKind::Dialog)
        .children(page::menu_buttons(&PAGE))
        .child(
            NodeSpec::new(NodeKind::Text)
                .id(CAPTION.into())
                .with(Prop::Label, Value::Text(MATCH_STATUS_KEY.into())),
        )
        .child(
            NodeSpec::new(NodeKind::List)
                .id(TRANSCRIPT.into())
                .tooltip(TRANSCRIPT_HELP)
                .with(Prop::RowCount, Value::Int(0))
                .with(Prop::NoSelectionFill, Value::Bool(true))
                .with(Prop::TextInset, Value::Rect(RectPx::new(2, 0, 2, 0))),
        )
}

/// Dialog `0x117` while it exists: the transcript's rows (its scroll is the
/// list widget's).
#[derive(Debug, Clone, Default)]
pub(crate) struct WolQuickMatchPage {
    pub(crate) lines: Vec<LanChatLine>,
}

impl WolQuickMatchPage {
    /// `0x005E2AC0` on the transcript, for each 2000 ms tick: a last row
    /// shorter than [`DOT_ROW_LIMIT`] is deleted and added again with a
    /// `"."` appended; otherwise a new `"."` row is added. Both go through
    /// the list adder with colour -1, as `add` does here.
    pub(crate) fn dot(&mut self, add: impl FnOnce(&mut Self, Vec<u16>)) {
        let text = match self.lines.last() {
            Some(last) if last.text.len() < DOT_ROW_LIMIT => {
                let mut text = self.lines.pop().expect("checked").text;
                text.push(u16::from(b'.'));
                text
            }
            _ => vec![u16::from(b'.')],
        };
        add(self, text);
    }
}

/// `0x117` at the current screen: the family right panel and status line,
/// and the left children at their template places.
#[derive(Debug, Clone)]
pub(crate) struct WolQuickMatchLayout {
    pub(crate) page: MenuPageLayout,
    pub(crate) rects: RectTable,
}

impl WolQuickMatchLayout {
    pub(crate) fn new(width: i32, height: i32, scale: ShellScale) -> Self {
        let (page, rects) = layout_data::menu_page(&PAGE, "0x117", scale, width, height);
        Self { page, rects }
    }

    /// VERA: this page, laid out on [`crate::ui::shell::menu_page::wide_scale`],
    /// as a wide one, its controls in the middle of the space left of the
    /// panel.
    pub(crate) fn widened(self) -> Self {
        let page = self.page.widened();
        let rects = self.rects.placed(|rect| page.wide_shifted(rect));
        Self { page, rects }
    }

    /// Where control `id` sits.
    pub(crate) fn rect_of(&self, id: u16) -> Option<RectPx> {
        self.rects.get(id).or_else(|| self.page.button_rect(id))
    }
}

#[cfg(all(test, tests_ui))]
mod tests {
    use super::*;

    #[test]
    fn dots_grow_the_last_short_row_then_start_a_new_one() {
        let mut page = WolQuickMatchPage::default();
        let add = |page: &mut WolQuickMatchPage, text: Vec<u16>| {
            page.lines.push(LanChatLine {
                text,
                color: u32::MAX,
            })
        };
        page.dot(add);
        assert_eq!(page.lines.len(), 1);
        page.lines[0].text = vec![u16::from(b'x'); DOT_ROW_LIMIT - 1];
        page.lines[0].color = 0x8080FF;
        page.dot(add);
        assert_eq!(page.lines.len(), 1);
        assert_eq!(page.lines[0].text.len(), DOT_ROW_LIMIT);
        assert_eq!(page.lines[0].color, u32::MAX);
        page.dot(add);
        assert_eq!(page.lines.len(), 2);
        assert_eq!(page.lines[1].text, [u16::from(b'.')]);
    }

    /// VERA: the wide page docks the panel and keeps its controls in the
    /// middle of the space beside it.
    #[test]
    fn the_wide_page_centres_its_transcript_beside_the_docked_panel() {
        use crate::ui::shell::menu_page;
        for (w, h) in [(1280, 720), (1366, 768), (1920, 1080), (1920, 1200)]
            .into_iter()
            .chain([(2560, 1440), (3440, 1440), (3840, 2160)])
        {
            let docked = menu_page::wide_scale(w, h).unwrap();
            let fitted = docked.centred();
            let wide = WolQuickMatchLayout::new(w, h, docked).widened();
            let page = WolQuickMatchLayout::new(w, h, fitted);
            let panel_x = wide.page.right_panel.top.x;
            let step = docked.factor().ceil() as i32 + 1;
            assert!(wide.page.is_wide() && !page.page.is_wide(), "{w}x{h}");
            assert_eq!(wide.page.lower_strip.x, 0, "{w}x{h}");
            assert_eq!(wide.page.lower_strip.w, panel_x, "{w}x{h}");
            let status_x = page.page.status_help.x - fitted.dialog_rect().x;
            assert!((wide.page.status_help.x - status_x).abs() <= 1, "{w}x{h}");
            for (id, centred) in page.rects.iter() {
                let placed = wide.rects.get(id).unwrap();
                assert!((placed.x - centred.x).abs() <= step, "{id:#x} at {w}x{h}");
                assert!((placed.w - centred.w).abs() <= 1, "{id:#x} at {w}x{h}");
                assert_eq!((placed.y, placed.h), (centred.y, centred.h));
                assert!(placed.x >= 0 && placed.x + placed.w <= panel_x, "{id:#x} at {w}x{h}");
            }
        }
        assert!(menu_page::wide_scale(1024, 768).is_none());
        assert!(menu_page::wide_scale(800, 600).is_none());
    }
}
