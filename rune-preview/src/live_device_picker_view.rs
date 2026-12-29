//! Explicit live-only device picker visuals. No scan/connect on construction; every action
//! revalidates mode, current identity and snapshot at click before State's central dispatch.
use crate::{
    DIM, MUTED, State, TEXT, ca,
    device_picker_model::{DeviceChoice, can_cancel_auto_connect, capture_current_device, intent},
    engine_session::SessionMode,
    label, mono,
    palette::Palette,
    panel, pill, tile,
};
use dewpoint_core::{ble::{DeviceCandidateSupport, ScannedDevice}, snapshot::{ConnStatus, Snapshot}};
use rune::{El, ScrollSpec, col, el, row};
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picker_discovery_evidence_never_inherits_another_devices_family() {
        use dewpoint_core::{fields::Family, snapshot::DeviceInfo};
        let scanned = ScannedDevice {
            id: "A".into(), name: "Proxy by name".into(), address: String::new(),
            rssi: None, is_puffco: true, hint: "lorax".into(),
            model_label: Some("Peak Pro V2".into()), services: Vec::new(),
        };
        let mut s = Snapshot::default();
        assert_eq!(picker_labels(&s, &scanned), ("Peak Pro V2".into(), "Lorax advertised; verify family on connect"));
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("B".into());
        s.device = Some(DeviceInfo { family: Family::Proxy, ..Default::default() });
        assert_eq!(picker_labels(&s, &scanned).0, "Peak Pro V2");
        s.connection.device_id = Some("A".into());
        assert_eq!(picker_labels(&s, &scanned), ("Proxy (verified family)".into(), "Lorax family verified"));
        s.device.as_mut().unwrap().family = Family::Peak;
        assert_eq!(picker_labels(&s, &scanned), ("Peak Pro V2".into(), "Peak Pro family verified (Lorax)"));
        s.connection.status = ConnStatus::Error;
        assert_eq!(picker_labels(&s, &scanned).0, "Peak Pro V2");
    }

    #[test]
    fn first_streamed_device_is_focusable_without_waiting_for_scan_end() {
        let mut s=Snapshot::default();
        s.scan.scanning=true;
        s.scan.bluetooth_on=true;
        s.scan.devices=vec![ScannedDevice{id:"first".into(),name:"First discovered".into(),address:"fixture".into(),rssi:Some(-60),is_puffco:true,hint:"lorax".into(),model_label:None,services:vec![]}];
        fn render(state:&State,_:&mut rune::Cx<State>)->El {
            let snap=state.bridge.snapshot();
            // Visual fixture only; caller-owned mode enables render admission but
            // this preview State does not own a live engine or Bluetooth service.
            view(crate::palette::THEMES[0],&snap,Some(SessionMode::CallerOwnedStore),state.bridge.pending_count(),&state.remember_flow).unwrap()
        }
        let mut rt=rune::Runtime::new(State::from_preview_snapshot(s.clone()),render,(720.,620.),rune::Env::new(true,1.));
        rt.frame(0.);
        let elements=rt.elements();
        for key in ["live-device-first","live-device-remember-before-first"] {
            let e=elements.iter().find(|e|e.key.as_deref()==Some(key)).unwrap();
            assert!(e.focusable && !e.disabled,"{key} must be actionable during scan");
        }
        let scan=elements.iter().find(|e|e.key.as_deref()==Some("live-device-scan")).unwrap();
        assert!(scan.disabled && !scan.focusable);
        assert!(elements.iter().any(|e|e.text.as_deref().is_some_and(|t|t.contains("no need to wait"))));
        rt.click("live-device-first");
        assert_eq!(rt.state.bridge.pending_count(),0,"preview fixture must never dispatch Bluetooth");
        assert_eq!(*rt.state.bridge.snapshot(),s);
    }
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
        .aria_disabled(!allowed).disabled(!allowed);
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
fn cancel_auto_connect_action(p: Palette, s: &Snapshot, mode: Option<SessionMode>, pending: usize) -> El {
    let expected_id = s.settings.startup_device.as_ref().map(|d| d.id.clone()).unwrap_or_default();
    let allowed = can_cancel_auto_connect(mode, s, pending, &expected_id);
    let mut e = pill("Cancel auto-connect", if allowed { p.primary } else { DIM })
        .key("cancel-auto-connect")
        .role("button").label("Cancel auto-connect").aria_disabled(!allowed);
    if allowed {
        e = crate::interactive_feedback(e, p.primary, true).focusable(true)
            .on_press(move |state: &mut State| {
                if !state.live_launch || state.bridge.is_closed()
                    || !can_cancel_auto_connect(state.bridge.owned_mode(), &state.bridge.snapshot(),
                        state.bridge.pending_count(), &expected_id) {
                    state.action_note = Some("Auto-connect changed; no cancellation was sent.".into());
                    return;
                }
                let op = dewpoint_core::engine::Op::CancelAutoConnect { expected_id: expected_id.clone() };
                if let Err(err) = state.submit_preview_or_attached(op) {
                    state.action_note = Some(format!("Could not cancel auto-connect: {err}"));
                }
            });
    }
    e
}

/// A scan model is advertised, not verified. Replace it with the verified
/// protocol family only for the still-connected matching peripheral; never
/// inherit the connected name or capability onto another row.
fn picker_labels(s: &Snapshot, d: &ScannedDevice) -> (String, &'static str) {
    let connected = s.connection.status == ConnStatus::Connected
        && s.connection.device_id.as_deref() == Some(d.id.as_str());
    // Display the clean model name; the separate evidence line explains
    // verification status and does not grant any device capabilities.
    let advertised = || d.display_model().to_owned();
    if connected {
        if s.carta.is_some() {
            return (advertised(), "Read-only monitor connected");
        }
        if let Some(device) = s.device.as_ref() {
            let family = device.family.label();
            // A matching advertisement can still describe the marketed variant,
            // while the connected Lorax family (not that variant) is verified.
            if d.model_label.as_deref().is_some_and(|model| {
                model == family || model.strip_prefix(family).is_some_and(|tail| tail.starts_with(' '))
            }) {
                let evidence = match device.family {
                    dewpoint_core::fields::Family::Peak => "Peak Pro family verified (Lorax)",
                    dewpoint_core::fields::Family::Proxy => "Proxy family verified (Lorax)",
                };
                return (advertised(), evidence);
            }
            return (format!("{} (verified family)", family), "Lorax family verified");
        }
    }
    (advertised(), d.candidate_support().description())
}

pub fn view(p: Palette, s: &Snapshot, mode: Option<SessionMode>, pending: usize,
    remember: &crate::device_picker_model::RememberFlow) -> Option<El> {
    if mode != Some(SessionMode::CallerOwnedStore) {
        return None;
    }
    let mut list = col().w_full().h((s.scan.devices.len() as f32 * 114.).clamp(48., 310.)).gap(8.0).scroll(ScrollSpec::default());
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
        let support = d.candidate_support();
        let compatible = support.can_attempt_connection();
        let remember_choice = if !connected && support.is_puffco_candidate() {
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
        let (model, evidence) = picker_labels(s, d);
        let right = if connected {
            pill("Connected", p.primary)
        } else if compatible {
            action(
                p,
                s,
                mode,
                pending,
                if support == DeviceCandidateSupport::CartaMonitorCandidate {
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
                            .child(label(model, 12.0, 500.0, TEXT))
                            .child(label(evidence, 11.0, 400.0, MUTED))
                            .child(mono(
                                format!(
                                    "{} · {}",
                                    d.address,
                                    d.rssi
                                        .map(|r| format!("{r} dBm"))
                                        .unwrap_or_else(|| "RSSI unavailable".into())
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
                .child(if s.scan.auto_connecting {
                    cancel_auto_connect_action(p, s, mode, pending)
                } else {
                    action(p, s, mode, pending,
                        if s.scan.scanning { "Scanning..." } else { "Scan" },
                        "live-device-scan".into(), DeviceChoice::Scan)
                }),
        )
        .child(if s.scan.scanning && s.scan.devices.iter().any(|device| intent(mode,s,pending,DeviceChoice::Connect{ scanned_id:device.id.clone() }).is_ok()) {
            label("Select a discovered device now; no need to wait for the scan to finish.",11.5,400.,MUTED).wrap().w_full()
        } else { el() })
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
