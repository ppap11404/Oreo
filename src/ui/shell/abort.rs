//! Full-screen B6, original4F1840/4F18B0 and resourceBEFBC0. Its init
//! (`0x004F18EE..0x004F1A29`) captions6C9 `GUI:Leave` and sets the secondary
//! action712 by GameMode: campaign `GUI:Restart` (result5), skirmish hidden,
//! LAN/WOL `GUI:Observe` (result4, Leave result3) with two or more live
//! humans while the local House is not defeated, otherwise hidden. The
//! ordinary question uses60B7A0.

use vera20k_gui::{NodeKind, NodeSpec, Prop, Value};

use super::descriptor::DialogResourceId;
use super::geom::{self, RectPx};
use super::in_game_shell::{self, InGameShellLayout};

pub const DIALOG: DialogResourceId = DialogResourceId(0xB6);

/// The question static's node: the resource's id-less static (`0xFFFF`).
pub const QUESTION: u16 = 0xFFFF;

/// The question's caption.
pub const QUESTION_LABEL: (&str, &str) = ("GUI:AskAbortMission", "What would you like to do?");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbortButton {
    Leave,
    /// Control712 with whichever caption the mode gave it.
    Secondary,
    Resume,
}

impl AbortButton {
    pub const ALL: [Self; 3] = [Self::Leave, Self::Secondary, Self::Resume];

    /// Resource ids 6C9, 712 and Resume 686.
    pub const fn id(self) -> u16 {
        match self {
            Self::Leave => 0x6C9,
            Self::Secondary => 0x712,
            Self::Resume => 0x686,
        }
    }

    pub fn from_id(id: u16) -> Option<Self> {
        Self::ALL.into_iter().find(|button| button.id() == id)
    }

    pub fn label(self, secondary: AbortSecondary) -> (&'static str, &'static str) {
        match (self, secondary) {
            (Self::Leave, _) => ("GUI:Leave", "Quit"),
            // String 0x008240E4, written through msg 0x4B2 at 0x004F1969.
            (Self::Secondary, AbortSecondary::Restart) => ("GUI:Restart", "Restart"),
            // String 0x008240D8, written at 0x004F19FD.
            (Self::Secondary, _) => ("GUI:Observe", "Observe"),
            (Self::Resume, _) => ("GUI:ResumeMission", "Resume Mission"),
        }
    }

    /// `0x006040B0`'s B6 branch keys 6C9 and 712 on the result each holds in
    /// its owner-draw record (`+0xC0`, stored by `0x00603E40` at init): Leave
    /// 2 or 3 (`LeaveEx`), secondary 4 (Observe) or 5 (Restart).
    pub fn help(self, secondary: AbortSecondary) -> (&'static str, &'static str) {
        match (self, secondary) {
            (Self::Leave, AbortSecondary::Observe) => {
                ("STT:ConfirmExitButtonLeaveEx", "Abort and leave the game.")
            }
            (Self::Leave, _) => ("STT:ConfirmExitButtonLeave", "Abort and leave the game."),
            (Self::Secondary, AbortSecondary::Restart) => (
                "STT:ConfirmExitButtonRestart",
                "Restart the campaign mission.",
            ),
            (Self::Secondary, _) => (
                "STT:ConfirmExitButtonObserve",
                "Abort and observe the game.",
            ),
            (Self::Resume, _) => ("STT:ConfirmExitButtonResume", "Resume mission."),
        }
    }
}

/// What B6's init does with control712 for the running GameMode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AbortSecondary {
    /// Skirmish `ShowWindow(712, SW_HIDE)` (`0x004F197F..0x004F1A0E`), and
    /// LAN/WOL with fewer than two live humans or a defeated local House.
    #[default]
    Hidden,
    /// Campaign: caption `GUI:Restart`, result 5 (`0x004F194B..0x004F1975`).
    Restart,
    /// LAN/WOL: caption `GUI:Observe`, result 4; Leave becomes result 3
    /// (`0x004F19D4..0x004F1A09`).
    Observe,
}

impl AbortSecondary {
    /// B6 init's mode switch (`0x004F1938..0x004F1A0E`). `live_humans`
    /// counts Houses with `+0x1EC` set and `+0x1F5` clear, the local House
    /// included (`0x004F1993..0x004F19BD`).
    pub const fn for_mode(
        campaign_restartable: Option<bool>,
        network: bool,
        live_humans: usize,
        local_defeated: bool,
    ) -> Self {
        match campaign_restartable {
            Some(true) => Self::Restart,
            Some(false) => Self::Hidden,
            None if network && live_humans >= 2 && !local_defeated => Self::Observe,
            None => Self::Hidden,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AbortLayout {
    pub secondary_kind: AbortSecondary,
    pub leave: RectPx,
    /// Control712 when the mode shows it.
    pub secondary: Option<RectPx>,
    pub resume: RectPx,
    pub question: RectPx,
    pub footer: RectPx,
}

impl AbortLayout {
    pub fn button(self, button: AbortButton) -> Option<RectPx> {
        match button {
            AbortButton::Leave => Some(self.leave),
            AbortButton::Secondary => self.secondary,
            AbortButton::Resume => Some(self.resume),
        }
    }

    /// The shown buttons in resource order: 6C9, 712, then Resume686.
    pub fn buttons(self) -> impl Iterator<Item = (AbortButton, RectPx)> {
        AbortButton::ALL
            .into_iter()
            .filter_map(move |button| Some((button, self.button(button)?)))
    }

    /// Control `id`'s rect, `None` for the hidden 712.
    pub fn rect(self, id: u16) -> Option<RectPx> {
        match id {
            QUESTION => return Some(self.question),
            in_game_shell::FOOTER => return Some(self.footer),
            _ => {}
        }
        self.button(AbortButton::from_id(id)?)
    }
}

/// B6's buttons in resource order, each with the help its stored result
/// keys (`0x006040B0`), then the question. Plain static `0x00615A81`
/// takes its style's horizontal centring but not `SS_CENTERIMAGE`'s
/// vertical one; it has no help, so the pointer passes it by. Then the
/// status line (B6 has no title).
pub fn spec(secondary: AbortSecondary) -> NodeSpec {
    let buttons = AbortButton::ALL.map(|button| {
        NodeSpec::new(NodeKind::Button)
            .id(button.id().into())
            .tooltip(button.help(secondary).0)
    });
    let align = crate::ui::shell::geom::ShellAlign::H_CENTER;
    let question = NodeSpec::new(NodeKind::Text)
        .id(QUESTION.into())
        .with(Prop::Align, Value::Int(i32::from(align.0)));
    NodeSpec::new(NodeKind::Dialog)
        .children(buttons)
        .child(question)
        .children(in_game_shell::panel_statics())
}

pub fn abort_layout(
    width: i32,
    height: i32,
    shell: InGameShellLayout,
    button_size: [i32; 2],
    secondary: AbortSecondary,
) -> AbortLayout {
    AbortLayout {
        secondary_kind: secondary,
        // 608CD0 B6 recognizes6C9/712/524;60B000 handles the upper action.
        leave: shell.button_rect(geom::dlu_rect(431, 122, 108, 23), button_size),
        // Resource control712 (431,149,108,23) is the next sidebar row.
        secondary: (secondary != AbortSecondary::Hidden)
            .then(|| shell.button_rect(geom::dlu_rect(431, 149, 108, 23), button_size)),
        resume: shell.lower_button_rect(width, button_size),
        // 60C3D1 selects complete60B7A0. Signed halves truncate toward zero.
        question: question_rect(width, height),
        footer: in_game_shell::status_line_rect(height),
    }
}

fn question_rect(width: i32, height: i32) -> RectPx {
    in_game_shell::ordinary_child_rect(geom::dlu_rect(99, 165, 230, 19), width, height)
}

#[cfg(all(test, tests_ui))]
mod tests {
    use super::*;

    #[test]
    fn network_modes_offer_observe_only_to_an_undefeated_player_among_live_humans() {
        use AbortSecondary::*;
        assert_eq!(
            AbortSecondary::for_mode(Some(true), false, 1, false),
            Restart
        );
        assert_eq!(
            AbortSecondary::for_mode(Some(false), false, 1, false),
            Hidden
        );
        assert_eq!(AbortSecondary::for_mode(None, false, 4, false), Hidden);
        assert_eq!(AbortSecondary::for_mode(None, true, 2, false), Observe);
        assert_eq!(AbortSecondary::for_mode(None, true, 1, false), Hidden);
        assert_eq!(AbortSecondary::for_mode(None, true, 3, true), Hidden);
        assert_eq!(
            AbortButton::help(AbortButton::Leave, Observe).0,
            "STT:ConfirmExitButtonLeaveEx"
        );
        assert_eq!(
            AbortButton::help(AbortButton::Leave, Hidden).0,
            "STT:ConfirmExitButtonLeave"
        );
        assert_eq!(
            AbortButton::label(AbortButton::Secondary, Observe).0,
            "GUI:Observe"
        );
        assert_eq!(
            AbortButton::help(AbortButton::Secondary, Restart).0,
            "STT:ConfirmExitButtonRestart"
        );
    }

}
