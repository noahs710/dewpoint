//! Explicit live-only device picker visuals. No scan/connect on construction; every action
//! revalidates mode, current identity and snapshot at click before State's central dispatch.
use crate::{
    DIM, MUTED, State, TEXT, ca,
    device_picker_model::{DeviceChoice, can_cancel_auto_connect, capture_current_device, intent},
    engine_session::SessionMode,
    label, mono,
    palette::Palette,
    pill,
};
use dewpoint_core::{ble::{DeviceCandidateSupport, ScannedDevice}, snapshot::{ConnStatus, Snapshot}};
use rune::{El, ScrollSpec, col, el, row};
use crate::overlays::{sheet_action, sheet_list_row, sheet_separator, sheet_title, SheetAction};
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
        assert_eq!(picker_labels(&s, &scanned), ("Peak Pro V2".into(), "Model advertised; verify family on connect"));
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("B".into());
        s.device = Some(DeviceInfo { family: Family::Proxy, ..Default::default() });
        assert_eq!(picker_labels(&s, &scanned).0, "Peak Pro V2");
        s.connection.device_id = Some("A".into());
        assert_eq!(picker_labels(&s, &scanned), ("Proxy".into(), "Family verified (Lorax); conflicting model ad ignored"));
        s.device.as_mut().unwrap().family = Family::Peak;
        assert_eq!(picker_labels(&s, &scanned), ("Peak Pro V2".into(), "Family verified (Lorax); variant advertised only"));
        s.connection.status = ConnStatus::Error;
        assert_eq!(picker_labels(&s, &scanned).0, "Peak Pro V2");
    }

    #[test]
    fn marketed_model_and_carta_monitor_provenance_remain_distinct() {
        use dewpoint_core::{fields::Family, snapshot::DeviceInfo};
        let mut d=ScannedDevice{id:"selected".into(),name:"Alias says Peak Pro V2".into(),address:String::new(),
            rssi:None,is_puffco:true,hint:"lorax".into(),model_label:None,services:vec![]};
        let mut s=Snapshot::default();
        s.connection.status=ConnStatus::Connected;
        s.connection.device_id=Some(d.id.clone());
        s.device=Some(DeviceInfo{family:Family::Peak,..Default::default()});
        assert_eq!(picker_labels(&s,&d),("Peak Pro".into(),"Family verified (Lorax); exact model unknown"));
        d.model_label=Some("Peak Pro".into());
        assert_eq!(picker_labels(&s,&d).1,"Family verified (Lorax); exact model unknown");
        s.device.as_mut().unwrap().is_demo=true;
        assert_eq!(picker_labels(&s,&d).1,"Simulator; no physical identity verified");
        let mut s=crate::synthetic_fixture();
        s.device=None; s.connection.status=ConnStatus::Connected; s.connection.device_id=Some(d.id.clone());
        s.carta.as_mut().unwrap().connected=true;
        // Conflicting advertisement must not be presented as the linked CARTA model.
        assert_eq!(picker_labels(&s,&d),("CARTA · model unknown".into(),"Monitor only; exact model unknown"));
        d.hint="carta".into();d.is_puffco=false;d.model_label=Some("CARTA Sport".into());
        assert_eq!(picker_labels(&s,&d),("CARTA Sport".into(),"Monitor only; model advertised, not verified"));
        s.carta.as_mut().unwrap().connected=false;
        assert_eq!(picker_labels(&s,&d).1,"Monitor unavailable; model not verified");
        s.connection.device_id=Some("unrelated".into());
        assert_eq!(picker_labels(&s,&d).1,"Model advertised; monitor only");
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
    fn long_device_identity_wraps_and_picker_controls_keep_accessibility() {
        let mut s = Snapshot::default();
        s.scan.bluetooth_on = true;
        s.scan.scanning = true; // Admit this streamed discovery row without authorizing real hardware.
        s.scan.devices = vec![ScannedDevice {
            id: "long".into(), name: "A nearby device with a very long explicitly advertised name ".repeat(3),
            address: "a".repeat(100), rssi: Some(-50), is_puffco: true,
            hint: "lorax".into(), model_label: None, services: vec![],
        }];
        fn render(state: &State, _: &mut rune::Cx<State>) -> El {
            view(crate::palette::THEMES[0], &state.bridge.snapshot(), Some(SessionMode::CallerOwnedStore),
                 0, &state.remember_flow).unwrap().w(360.).key("picker-test")
        }
        let mut rt = rune::Runtime::new(State::from_preview_snapshot(s), render, (360.,700.), rune::Env::new(true,1.));
        rt.frame(0.);
        let elements = rt.elements();
        let get = |key: &str| elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap();
        let picker = get("picker-test");
        let button = get("live-device-long");
        let remember = get("live-device-remember-before-long");
        assert_eq!(button.role, "button");
        assert_eq!(button.label.as_deref(), Some("Connect"));
        assert!(button.focusable && !button.disabled);
        assert!(button.rect[0] >= picker.rect[0]
            && button.rect[0] + button.rect[2] <= picker.rect[0] + picker.rect[2] + 1.,
            "connect action horizontal overflow: button {:?}, picker {:?}", button.rect, picker.rect);
        assert!(button.visible[2] + 1. >= button.rect[2] && button.visible[3] + 1. >= button.rect[3],
            "connect action clipped by picker scroll: {:?}", button.visible);
        assert_eq!(remember.role, "checkbox");
        assert!(remember.label.is_some() && remember.focusable);
        assert_eq!(rt.state.bridge.pending_count(), 0);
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
    // Scanning and connection are contextual actions, not every button a
    // prominent accent. Each device row remains individually actionable.
    let emphasis = if matches!(&choice, DeviceChoice::Connect { .. }) {
        SheetAction::Secondary
    } else if matches!(&choice, DeviceChoice::Scan) && s.scan.devices.is_empty() {
        SheetAction::Primary
    } else { SheetAction::Secondary };
    let mut e = sheet_action(p, key, title, emphasis, allowed);
    if allowed {
        e = e.on_press(move |state: &mut State| {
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
    let mut e = sheet_action(p, "cancel-auto-connect", "Cancel auto-connect", SheetAction::Secondary, allowed);
    if allowed {
        e = e.on_press(move |state: &mut State| {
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

/// The picker distinguishes a marketed model advertised over Bluetooth from
/// the protocol family verified by the active connection. Keep the name itself
/// clean; the evidence line is the authority. Never inherit verification from
/// another peripheral, a simulator, or a disconnected monitor.
fn picker_labels(s: &Snapshot, d: &ScannedDevice) -> (String, &'static str) {
    let current = !d.id.is_empty() && s.connection.device_id.as_deref() == Some(d.id.as_str());
    let connected = current && s.connection.status == ConnStatus::Connected;
    let support = d.candidate_support();
    let advertised = d.model_label.as_deref().filter(|model| !model.trim().is_empty());
    let discovery_model = || advertised.unwrap_or_else(|| match d.hint.as_str() {
        "carta" => "CARTA · model unknown",
        "legacy" => "Puffco · legacy protocol",
        _ if d.is_puffco => "Puffco · model unknown",
        _ => "Bluetooth device",
    }).to_owned();
    if current && let Some(carta) = s.carta.as_ref() {
        // A status-channel handshake is not marketed-model verification. A
        // conflicting/new advertisement must not label CARTA as Puffco.
        let model = if support == DeviceCandidateSupport::CartaMonitorCandidate {
            discovery_model()
        } else {
            "CARTA · model unknown".into()
        };
        let evidence = match (connected && carta.connected, support == DeviceCandidateSupport::CartaMonitorCandidate && advertised.is_some()) {
            (true, true) => "Monitor only; model advertised, not verified",
            (true, false) => "Monitor only; exact model unknown",
            (false, _) => "Monitor unavailable; model not verified",
        };
        return (model, evidence);
    }
    if connected && let Some(device) = s.device.as_ref() {
        let family = device.family.label();
        if device.is_demo { return (family.into(), "Simulator; no physical identity verified"); }
        // Firmware API establishes Peak or Proxy, never colorway or generation.
        // A matching model advertisement is useful but remains a hint.
        if let Some(model) = advertised {
            if model != family && model.strip_prefix(family).is_some_and(|tail| tail.starts_with(' ')) {
                return (model.into(), "Family verified (Lorax); variant advertised only");
            }
            if model != family {
                return (family.into(), "Family verified (Lorax); conflicting model ad ignored");
            }
        }
        return (family.into(), "Family verified (Lorax); exact model unknown");
    }
    let evidence = match (support, advertised.is_some()) {
        (DeviceCandidateSupport::LoraxCandidate, true) => "Model advertised; verify family on connect",
        (DeviceCandidateSupport::PuffcoCandidate, true) => "Model advertised; verify protocol on connect",
        (DeviceCandidateSupport::CartaMonitorCandidate, true) => "Model advertised; monitor only",
        (DeviceCandidateSupport::CartaMonitorCandidate, false) => "Monitor only; verify status channel on connect",
        (DeviceCandidateSupport::LegacyFirmware, true) => "Model advertised; official firmware update required",
        _ => support.description(),
    };
    (discovery_model(), evidence)
}

pub fn view(p: Palette, s: &Snapshot, mode: Option<SessionMode>, pending: usize,
    remember: &crate::device_picker_model::RememberFlow) -> Option<El> {
    if mode != Some(SessionMode::CallerOwnedStore) {
        return None;
    }
    let mut list = col().w_full().h((s.scan.devices.len() as f32 * 128.).clamp(54., 320.)).gap(5.).scroll(ScrollSpec::default());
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
                .w_full().min_w(0.).min_h(30.).center_y().gap(7.).px(4.).radius(6.)
                .child(el().size(17., 17.).radius(4.)
                    .border(1.0, ca(if checked { p.primary } else { p.tint }, 0.85))
                    .fill(ca(p.primary, if checked { 0.8 } else { 0.0 }))
                    .center().child(label(if checked { "✓" } else { "" }, 11., 700., if checked { 0x0c1105 } else { DIM })))
                .child(label("Remember on startup", 12., 500., if allowed { TEXT } else { DIM })
                    .grow(1.).shrink().min_w(0.).wrap());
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
        let right = if connected && s.carta.as_ref().is_some_and(|c| !c.connected) {
            pill("Unavailable", DIM)
        } else if connected && s.carta.is_some() {
            pill("Monitor only", p.primary)
        } else if connected {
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
        // Long untrusted advertisements must not dictate the flex base or
        // move the connect action beyond the viewport. Reserve its trailing
        // column first, then lay out wrapped identity lines in the remainder.
        list = list.child(sheet_list_row().key(format!("live-device-row-{}",d.id)).items_start()
            .child(col().grow(1.).flex_basis(0.).shrink().min_w(0.).gap(3.)
                .child(label(name, 14., 600., TEXT).w_full().wrap_anywhere().min_w(0.))
                .child(label(model, 12.5, 500., TEXT).w_full().wrap_anywhere().min_w(0.))
                .child(label(evidence, 11.5, 400., MUTED).w_full().wrap_anywhere().min_w(0.))
                .child(mono(format!("{} · {}",
                    d.address, d.rssi.map(|r| format!("{r} dBm"))
                        .unwrap_or_else(|| "RSSI unavailable".into())), 10.5, MUTED)
                    .w_full().wrap_anywhere().min_w(0.))
                .child(remember_choice))
            .child(right.w(104.)));

    }
    let mut card = col().w(530.).padding(20.).gap(12.)
        .child(sheet_title("Connect a device", "Puffco control or CARTA 2 / Sport read-only monitoring"))
        .child(sheet_separator())
        .child(
            row()
                .center_y()
                .child(label("Nearby Bluetooth devices", 13., 600., TEXT).key("live-device-heading")
                    .role("heading").grow(1.).min_w(0.).wrap())
                .gap(8.).flex_wrap()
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
        let mut actions = row().w_full().center_y().gap(8.).flex_wrap().child(action(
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
        card = card.child(sheet_separator()).child(actions).child(label(
            if s.carta.is_some() {
                "Monitor only. No heater, profile or light controls are available for CARTA."
            } else {
                "Remember this device to reconnect when Dewpoint starts."
            },
            11.5,
            400.0,
            MUTED,
        ).wrap());
    }
    if let Some(err) = &s.scan.error {
        card = card.child(label(err, 12.5, 500., 0xf87171).wrap_anywhere().role("status"));
    }
    if matches!(
        s.connection.status,
        ConnStatus::Connecting | ConnStatus::Error
    ) {
        card = card.child(label(&s.connection.detail, 12.5, 400.0, MUTED).wrap_anywhere().role("status"));
    }
    Some(card)
}
