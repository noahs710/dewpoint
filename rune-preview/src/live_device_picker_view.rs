//! Explicit live-only device picker visuals. No scan/connect on construction; every action
//! revalidates mode, current identity and snapshot at click before State's central dispatch.
use crate::{
    DIM, MUTED, State, TEXT, ca,
    device_picker_model::{DeviceChoice, capture_current_device, intent},
    engine_session::SessionMode,
    label, mono,
    palette::Palette,
    panel, pill, tile,
};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use rune::{El, ScrollSpec, col, el, row};
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn carta_disconnect_survives_link_loss_but_not_reconnect() {
        let mut s = crate::synthetic_fixture();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("selected".into());
        s.carta_generation = 12;
        let mode = Some(SessionMode::CallerOwnedStore);
        assert!(can_close_carta(&s, mode, 0, "selected", 12));
        assert!(!can_close_carta(&s, mode, 1, "selected", 12));
        assert!(!can_close_carta(&s, mode, 0, "other", 12));
        assert!(!can_close_carta(&s, None, 0, "selected", 12));
        s.connection.status = ConnStatus::Error;
        if let Some(carta) = s.carta.as_mut() {
            carta.connected = false;
            carta.stale = true;
            carta.sample = None;
        }
        assert!(can_close_carta(&s, mode, 0, "selected", 12));
        s.carta_generation += 1;
        assert!(!can_close_carta(&s, mode, 0, "selected", 12));
        s.carta = None;
        assert!(!can_close_carta(&s, mode, 0, "selected", 13));
    }
}

fn can_close_carta(s: &Snapshot, mode: Option<SessionMode>, pending: usize, id: &str, generation: u64) -> bool {
    mode == Some(SessionMode::CallerOwnedStore)
        && generation != 0
        && pending == 0
        && s.device.is_none()
        && s.carta.is_some()
        && matches!(s.connection.status, ConnStatus::Connected | ConnStatus::Error)
        && !id.is_empty()
        && s.connection.device_id.as_deref() == Some(id)
        && s.carta_generation == generation
}

fn action(
    p: Palette,
    s: &Snapshot,
    mode: Option<SessionMode>,
    pending: usize,
    title: &str,
    key: String,
    choice: DeviceChoice,
) -> El {
    let discovery = matches!(&choice, DeviceChoice::Scan | DeviceChoice::Connect { .. });
    let scope = if discovery {
        None
    } else {
        capture_current_device(mode, s, pending, choice.clone()).ok()
    };
    let generation = s.carta_generation;
    let carta = matches!(&choice, DeviceChoice::Disconnect { current_id }
        if can_close_carta(s, mode, pending, current_id, generation));
    let allowed =
        carta || (discovery && intent(mode, s, pending, choice.clone()).is_ok()) || scope.is_some();
    let mut e = pill(title.to_owned(), if allowed { p.primary } else { DIM })
        .key(key)
        .role("button")
        .label(title.to_owned())
        .aria_disabled(!allowed);
    if allowed {
        e = crate::interactive_feedback(e, p.primary, true)
            .focusable(true)
            .on_press(move |state: &mut State| {
                if carta {
                    let DeviceChoice::Disconnect { current_id } = &choice else { return };
                    if !state.live_launch || state.bridge.is_closed()
                        || !can_close_carta(&state.bridge.snapshot(), state.bridge.owned_mode(),
                            state.bridge.pending_count(), current_id, generation) {
                        state.action_note = Some("Connection changed. Select the current device again.".into());
                        return;
                    }
                    let op = dewpoint_core::engine::Op::DisconnectCarta { id: current_id.clone(), generation };
                    if let Err(err) = state.submit_preview_or_attached(op) {
                        state.action_note = Some(format!("Could not close CARTA monitor: {err}"));
                    }
                } else if let Some(expected) = &scope {
                    state.request_live_device_scoped(expected, choice.clone());
                } else if discovery {
                    state.request_live_device(choice.clone());
                }
            });
    }
    e
}
pub fn view(p: Palette, s: &Snapshot, mode: Option<SessionMode>, pending: usize,
    remember: &crate::device_picker_model::RememberFlow) -> Option<El> {
    if mode != Some(SessionMode::CallerOwnedStore) {
        return None;
    }
    let mut list = col().w_full().h((s.scan.devices.len() as f32 * 94.).clamp(48., 280.)).gap(8.0).scroll(ScrollSpec::default());
    if s.scan.devices.is_empty() {
        list = list.child(label(
            if s.scan.scanning {
                "Scanning for nearby Bluetooth LE devices..."
            } else {
                "Wake your device and close other Bluetooth apps, then scan."
            },
            12.5,
            400.0,
            MUTED,
        ));
    }
    for d in &s.scan.devices {
        let connected = s.connection.status == ConnStatus::Connected
            && s.connection.device_id.as_ref() == Some(&d.id);
        let compatible = d.is_compatible_candidate() && d.hint != "legacy";
        let remember_choice = if !connected && compatible && d.is_puffco && d.hint != "carta" {
            let allowed = crate::device_picker_model::RememberFlow::can_preselect(mode, s, pending, &d.id);
            let checked = remember.checked(&d.id);
            let id = d.id.clone();
            let control = row().key(format!("live-device-remember-before-{}", d.id))
                .role("checkbox").label("Remember this device on startup")
                .checked(checked).aria_disabled(!allowed).disabled(!allowed)
                .center_y().gap(6.0)
                .child(el().size(15.0, 15.0).radius(4.0)
                    .border(1.0, ca(if checked { p.primary } else { p.tint }, 0.85))
                    .fill(ca(p.primary, if checked { 0.8 } else { 0.0 }))
                    .center().child(label(if checked { "✓" } else { "" }, 11., 700., if checked { 0x0c1105 } else { DIM })))
                .child(label("Remember on startup", 11.0, 500., if allowed { TEXT } else { DIM }));
            if allowed {
                crate::interactive_feedback(control, p.primary, true).focusable(true)
                    .on_press(move |state: &mut State| {
                        if !state.live_launch || state.bridge.is_closed() { return; }
                        let snap = state.bridge.snapshot();
                        state.remember_flow.toggle(state.bridge.owned_mode(), &snap, state.bridge.pending_count(), id.clone());
                    })
            } else { control }
        } else { el() };
        let name = if d.name.is_empty() {
            "Unnamed device"
        } else {
            d.name.as_str()
        };
        let hint = if d.hint == "carta" {
            format!("{} · read only", d.display_model())
        } else if d.hint == "legacy" {
            format!("{} · update firmware first", d.display_model())
        } else {
            d.display_model().to_owned()
        };
        let right = if connected {
            pill("Connected", p.primary)
        } else if compatible {
            action(
                p,
                s,
                mode,
                pending,
                if d.hint == "carta" {
                    "Monitor"
                } else {
                    "Connect"
                },
                format!("live-device-{}", d.id),
                DeviceChoice::Connect {
                    scanned_id: d.id.clone(),
                },
            )
        } else {
            pill("Unsupported", DIM)
        };
        list = list.child(
            panel(p).padding(10.0).child(
                row()
                    .center_y()
                    .gap(8.0)
                    .child(tile("◉", if compatible { p.primary } else { DIM }, 34.0))
                    .child(
                        col()
                            .grow(1.0)
                            .gap(3.0)
                            .child(label(name, 13.5, 600.0, TEXT))
                            .child(mono(
                                format!(
                                    "{} · {} · {}",
                                    d.address,
                                    d.rssi
                                        .map(|r| format!("{r} dBm"))
                                        .unwrap_or_else(|| "RSSI unavailable".into()),
                                    hint
                                ),
                                10.5,
                                MUTED,
                            ))
                            .child(remember_choice),
                    )
                    .child(right),
            ),
        );
    }
    let mut card = panel(p)
        .w(530.0)
        .padding(20.0)
        .gap(12.0)
        .radius(28.0)
        .fill(ca(p.base, 0.82))
        .border(1.0, ca(0xffffff, 0.14))
        .shadow(24.0, 72.0, ca(0x000000, 190.0 / 255.0))
        .child(
            row()
                .center_y()
                .gap(9.0)
                .child(tile("◉", p.primary, 42.0))
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(label("Connect a device", 20.0, 600.0, TEXT))
                        .child(label(
                            "Puffco control or CARTA 2 / Sport monitoring",
                            12.5,
                            400.0,
                            MUTED,
                        )),
                ),
        )
        .child(
            row()
                .center_y()
                .child(label("Bluetooth LE scan", 11.5, 600.0, MUTED))
                .child(el().grow(1.0))
                .child(action(
                    p,
                    s,
                    mode,
                    pending,
                    if s.scan.scanning {
                        "Scanning..."
                    } else {
                        "Scan"
                    },
                    "live-device-scan".into(),
                    DeviceChoice::Scan,
                )),
        )
        .child(list);
    if let Some(id) = &s.connection.device_id {
        let mut actions = row().center_y().gap(6.0).child(action(
            p,
            s,
            mode,
            pending,
            if s.carta.is_some() {
                "Disconnect CARTA"
            } else {
                "Disconnect"
            },
            "live-device-disconnect".into(),
            DeviceChoice::Disconnect {
                current_id: id.clone(),
            },
        ));
        if s.device.is_some() {
            let enabled = s
                .settings
                .startup_device
                .as_ref()
                .is_some_and(|d| d.id == *id);
            actions = actions.child(action(
                p,
                s,
                mode,
                pending,
                if enabled {
                    "Forget device"
                } else {
                    "Remember device"
                },
                "live-device-remember".into(),
                DeviceChoice::Remember {
                    current_id: id.clone(),
                    enabled: !enabled,
                },
            ));
        }
        card = card.child(actions).child(label(
            if s.carta.is_some() {
                "Read only. Close the picker to see the CARTA dashboard."
            } else {
                "Remember this device to reconnect when Dewpoint starts."
            },
            11.5,
            400.0,
            MUTED,
        ));
    }
    if let Some(err) = &s.scan.error {
        card = card.child(label(err, 12.5, 400.0, 0xf87171));
    }
    if matches!(
        s.connection.status,
        ConnStatus::Connecting | ConnStatus::Error
    ) {
        card = card.child(label(&s.connection.detail, 12.5, 400.0, MUTED));
    }
    Some(card)
}
