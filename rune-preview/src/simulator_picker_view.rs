//! In-memory simulator picker UI. Not shown by default; only explicit owned simulator mode.
use crate::{
    MUTED, State,
    engine_session::SessionMode,
    label,
    palette::Palette,
    simulator_picker::{SimulatorChoice, intent},
};
use dewpoint_core::snapshot::Snapshot;
use rune::{El, col, row};
use crate::overlays::{sheet_action, sheet_separator, sheet_title, SheetAction};
pub fn view(p: Palette, s: &Snapshot, mode: Option<SessionMode>, pending: usize) -> Option<El> {
    if mode != Some(SessionMode::SimulatorOnly) {
        return None;
    }
    let mut buttons = row().w_full().gap(8.).center_y().flex_wrap();
    for (caption, choice) in [
        ("Connect virtual Peak", SimulatorChoice::ConnectPeak),
        ("Connect virtual Proxy", SimulatorChoice::ConnectProxy),
        ("Disconnect simulator", SimulatorChoice::Disconnect),
    ] {
        let allowed = intent(mode, s, pending, choice).is_ok();
        let mut button = sheet_action(p, format!("simulator-{choice:?}"), caption, SheetAction::Secondary, allowed);
        if allowed {
            button = button.on_press(
                move |state: &mut State| {
                    let snap = state.bridge.snapshot();
                    if intent(
                        state.bridge.owned_mode(),
                        &snap,
                        state.bridge.pending_count(),
                        choice,
                    )
                    .is_ok()
                    {
                        match choice {
                            SimulatorChoice::ConnectPeak => {
                                state.request_connect_simulator(dewpoint_core::fields::Family::Peak)
                            }
                            SimulatorChoice::ConnectProxy => state
                                .request_connect_simulator(dewpoint_core::fields::Family::Proxy),
                            SimulatorChoice::Disconnect => state.request_disconnect_simulator(),
                        }
                    }
                },
            );
        }
        buttons = buttons.child(button);
    }
    Some(col().w_full().padding(20.).gap(12.)
        .child(sheet_title("Virtual device", "In-memory simulation only; Bluetooth and real-device controls are unavailable."))
        .child(sheet_separator())
        .child(label("Choose a simulated model", 12., 600., MUTED))
        .child(buttons))
}
