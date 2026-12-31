//! The ordinary HUD sender is shared by real and instrumented inputs.
use super::{CallOutput, ClientView, Source, UiModules};
use crate::app::studio_trial::Recorder;

pub(super) fn drain(
    ui: &mut UiModules,
    view: &ClientView<'_>,
    out: &mut CallOutput,
    trial: &mut Recorder,
) {
    let Some(hud) = &mut ui.gameplay else { return };
    for (bytes, argument) in hud.take_packets(view, &ui.local) {
        match ui
            .local
            .send_message(&mut out.effects, view, Source::Mod, &bytes)
        {
            Ok(vera20k_wasm_ext::Status::Ok) => {
                if trial.controls_active() {
                    trial.sent(hud.command_origin(&bytes, argument));
                }
                log::debug!(target:"gameplay","HUD command submitted")
            }
            _ => out.lines.push(("Gameplay input refused".to_owned(), false)),
        }
    }
}
