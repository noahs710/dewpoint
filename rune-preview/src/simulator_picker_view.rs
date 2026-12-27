//! In-memory simulator picker UI. Not shown by default; only explicit owned simulator mode.
use crate::{
    DIM, State, TEXT, ca,
    engine_session::SessionMode,
    label,
    palette::Palette,
    panel, pill,
    simulator_picker::{SimulatorChoice, intent},
};
use dewpoint_core::snapshot::Snapshot;
use rune::{El, col, row};
pub fn view(p: Palette, s: &Snapshot, mode: Option<SessionMode>, pending: usize) -> Option<El> {
    if mode != Some(SessionMode::SimulatorOnly) {
        return None;
    }
    let mut buttons = row().gap(8.0).center_y();
    for (caption, choice) in [
        ("Connect virtual Peak", SimulatorChoice::ConnectPeak),
        ("Connect virtual Proxy", SimulatorChoice::ConnectProxy),
        ("Disconnect simulator", SimulatorChoice::Disconnect),
    ] {
        let allowed = intent(mode, s, pending, choice).is_ok();
        let mut button = pill(caption, if allowed { p.primary } else { DIM })
            .key(format!("simulator-{choice:?}"))
            .role("button")
            .label(caption);
        if allowed {
            button = button.focusable(true).hover(ca(p.primary, 0.25)).on_press(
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
    Some(panel(p).w_full().padding(12.0).gap(6.0).child(label("IN-MEMORY SIMULATOR",11.5,600.0,p.primary)).child(label("Virtual device only. Bluetooth and real-device controls are unavailable in this mode.",12.0,400.0,TEXT)).child(col().w_full().child(buttons)))
}
