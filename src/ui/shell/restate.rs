//! In-scenario mission restate briefing, RT_DIALOG 0x10C (in-scenario state
//! 9): `ScenarioClass::ShowMissionRestateBriefing` 0x0065F520, proc
//! 0x0065F710.
//!
//! Geometry: `ResizeShellChildControl` 0x0060C0C0 places 0x10C as it does
//! Diplomacy 0x73 — title 0x694 in the right-panel static, Return 0x423 as
//! the lower button (`0x006097A0` groups 0x73 and 0x10C), status line 0x695
//! through 0x0060B550, and the briefing text 0x6E7 through 0x0060B7A0
//! (0x0060C3D9). The template, that placement and the 0x006040B0 help keys
//! are pinned by `tools/storage_oracle/restate_shell_layout.py`.
//!
//! The text is a plain kind-0 static: left and top aligned, wrapped to its
//! rect and clipped at its height, with no scrolling (`OwnerDraw_Static`
//! 0x006153E0 → `BitText__DrawText` 0x00434CD0).

use vera20k_gui::{NodeKind, NodeSpec, Prop, Value};

use super::descriptor::DialogResourceId;
use super::geom::{self, RectPx, ShellAlign};
use super::in_game_shell::{self, InGameShellLayout};

pub const DIALOG: DialogResourceId = DialogResourceId(0x10C);
pub const TITLE_LABEL: (&str, &str) = ("GUI:Briefing", "Briefing");
pub const RETURN_LABEL: (&str, &str) = ("GUI:Return", "Return");
/// The briefing text 0x6E7's template rect, in dialog units.
const CONTENT_DLU: RectPx = RectPx::new(61, 45, 301, 265);

/// A child the pointer can rest on, for the status-line help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestateControl {
    /// 0x423: the proc writes 0x423 to the result slot (0x0065F710), which
    /// ends the modal.
    Return,
    Content,
}

impl RestateControl {
    pub fn help_key(self) -> Option<&'static str> {
        match self {
            Self::Return => Some("STT:BriefingButtonReturn"),
            Self::Content => Some("STT:BriefingLabelContent"),
        }
    }

    pub fn id(self) -> u16 {
        match self {
            Self::Return => 0x423,
            Self::Content => 0x6E7,
        }
    }
}

/// Return, then the briefing text (SS_LEFT, top aligned), each with its
/// status help, then the title and status line.
pub fn spec() -> NodeSpec {
    let node = |kind, control: RestateControl| {
        NodeSpec::new(kind)
            .id(control.id().into())
            .tooltip(control.help_key().unwrap_or_default())
    };
    let align = Value::Int(i32::from(ShellAlign::NONE.0));
    NodeSpec::new(NodeKind::Dialog)
        .child(node(NodeKind::Button, RestateControl::Return))
        .child(node(NodeKind::Text, RestateControl::Content).with(Prop::Align, align))
        .children(in_game_shell::panel_statics())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestateLayout {
    pub title: RectPx,
    pub return_button: RectPx,
    pub status_line: RectPx,
    pub content: RectPx,
}

pub fn restate_layout(
    width: i32,
    height: i32,
    shell: InGameShellLayout,
    button_size: [i32; 2],
) -> RestateLayout {
    RestateLayout {
        title: in_game_shell::right_panel_title_rect(width),
        return_button: shell.lower_button_rect(width, button_size),
        status_line: in_game_shell::status_line_rect(height),
        content: in_game_shell::ordinary_child_rect(
            geom::dlu_rect(CONTENT_DLU.x, CONTENT_DLU.y, CONTENT_DLU.w, CONTENT_DLU.h),
            width,
            height,
        ),
    }
}

impl RestateLayout {
    /// Control `id`'s rect.
    pub fn rect(&self, id: u16) -> Option<RectPx> {
        match id {
            0x423 => Some(self.return_button),
            0x6E7 => Some(self.content),
            in_game_shell::TITLE => Some(self.title),
            in_game_shell::FOOTER => Some(self.status_line),
            _ => None,
        }
    }
}

#[cfg(all(test, tests_ui))]
mod tests {
    use super::*;
    use crate::ui::shell::in_game_shell::allied_fixture_layout as shell;

    #[test]
    fn title_return_and_status_line_share_the_diplomacy_placements() {
        use crate::ui::shell::diplomacy::diplomacy_layout;
        for (width, height) in [(640, 480), (800, 600), (1024, 768)] {
            let shell = shell(width, height);
            let layout = restate_layout(width, height, shell, [125, 25]);
            let diplomacy = diplomacy_layout(width, height, shell, [125, 25]);
            assert_eq!(layout.title, diplomacy.title);
            assert_eq!(layout.return_button, diplomacy.return_button);
            assert_eq!(layout.status_line, diplomacy.status_line);
        }
    }

}
