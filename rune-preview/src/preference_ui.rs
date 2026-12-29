//! Explicit local preference UI and receipt tracking. No direct listener or mic calls.
use super::preference_model::{Catalog, Inputs, Preference};
use crate::{
    DIM, MUTED, State, TEXT, c, ca,
    core_bridge::{ActionEvidence, ActionId, ActionOutcome},
    engine_session::SessionMode,
    interactive_feedback, label as base_label,
    live_service_host_candidate::{HostReply, HostRequest},
    mono,
    palette::Palette,
    service_lifecycle::Phase,
};
use dewpoint_core::{snapshot::Snapshot, store::VoiceInput};
use dewpoint_voice::InputDevice;
use rune::{El, TextEdit, TextStyle, col, el, row};
fn label(value: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    base_label(value, size, weight, color)
        .wrap_anywhere()
        .min_w(0.0)
}
#[derive(Debug)]
struct Pending {
    id: ActionId,
    expected: Preference,
}
#[derive(Debug)]
pub struct PortDraft {
    pub base: u16,
    pub text: TextEdit,
    pub generation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreferenceLane {
    Port,
    Voice,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreferenceStatus {
    Pending,
    Confirmed,
    Denied,
    Unconfirmed,
}
fn preference_lane(p: &Preference) -> PreferenceLane {
    match p {
        Preference::Port { .. } => PreferenceLane::Port,
        Preference::Voice { .. } => PreferenceLane::Voice,
    }
}
#[derive(Debug, Default)]
pub struct PreferencesUi {
    pub inputs: Inputs,
    pub port: Option<PortDraft>,
    generation: u64,
    pending: Option<Pending>,
    pub note: Option<String>,
    feedback: Option<(PreferenceLane, PreferenceStatus)>,
}
impl PreferencesUi {
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn observe_service(&mut self, reply: &mut HostReply) {
        if matches!(self.inputs.catalog, Catalog::Pending) {
            let receipt = if reply.result.is_ok() && !reply.status.closing {
                reply.inputs.take()
            } else {
                None
            };
            self.inputs.complete(receipt);
        }
    }
    pub fn service_error(&mut self) {
        if matches!(self.inputs.catalog, Catalog::Pending) {
            self.inputs.complete(None);
        }
    }
    pub fn finish(&mut self, e: &ActionEvidence, now: &Snapshot) -> Option<String> {
        if self.pending.as_ref().is_none_or(|p| p.id != e.result.id) {
            return None;
        }
        let p = self.pending.take()?;
        let lane = preference_lane(&p.expected);
        let exact = matches!(e.result.outcome, Ok(ActionOutcome::EngineAccepted))
            && e.snapshot_after_ack
                .as_deref()
                .is_some_and(|after| p.expected.confirmed(after, now));
        let note = if exact {
            if matches!(p.expected, Preference::Port { .. }) {
                self.port = None;
            }
            "Preference confirmed. No service was started or restarted.".into()
        } else {
            match &e.result.outcome {
                Err(e) => {
                    format!("Preference not confirmed: {e}. Review saved state before retry.")
                }
                _ => "Preference not confirmed by exact readback; review saved state before retry."
                    .into(),
            }
        };
        self.feedback = Some((
            lane,
            if exact {
                PreferenceStatus::Confirmed
            } else if e.result.outcome.is_err() {
                PreferenceStatus::Denied
            } else {
                PreferenceStatus::Unconfirmed
            },
        ));
        self.note = Some(note.clone());
        Some(note)
    }
    fn begin_port(&mut self, base: u16) {
        if self.pending() {
            return;
        }
        let Some(next) = self.generation.checked_add(1) else {
            self.note = Some("Editor generation exhausted".into());
            self.feedback = Some((PreferenceLane::Port, PreferenceStatus::Denied));
            return;
        };
        self.generation = next;
        self.port = Some(PortDraft {
            base,
            text: TextEdit::new(base.to_string()),
            generation: next,
        });
        self.note = None;
        self.feedback = None;
    }
    fn feedback_view(&self, p: Palette, lane: PreferenceLane) -> Option<El> {
        let (actual, state) = self.feedback?;
        if lane != actual {
            return None;
        }
        let color = match state {
            PreferenceStatus::Pending | PreferenceStatus::Unconfirmed => 0xfbbf24,
            PreferenceStatus::Confirmed => p.primary,
            PreferenceStatus::Denied => 0xf87171,
        };
        Some(
            label(self.note.as_deref()?, 11., 550., color)
                .role("status")
                .key(format!("preference-feedback-{lane:?}")),
        )
    }
}
impl State {
    fn prefs_owner(&self) -> bool {
        !self.bridge.is_closed()
            && matches!(self.bridge.owned_mode(), Some(SessionMode::SimulatorOnly))
            || self.can_live_services()
    }
    fn prefs_ready(&self) -> bool {
        self.prefs_owner()
            && !self.bridge.service_pending()
            && self.bridge.pending_count() == 0
            && !self.service_ui.preferences.pending()
    }
    fn port_editable(&self, snap: &Snapshot) -> bool {
        self.prefs_ready()
            && !snap.api.running
            && (self.bridge.owned_mode() == Some(SessionMode::SimulatorOnly)
                || self
                    .service_ui
                    .status
                    .as_ref()
                    .is_some_and(|s| !s.closing && matches!(s.api, Phase::Off)))
    }
    fn mic_enumerable(&self) -> bool {
        // Reading endpoint names never opens or changes capture. In particular
        // an owned worker may report NoMic/Error while its phase is Running.
        // Do not disable discovery precisely when the user needs to recover.
        self.can_live_services()
            && !self.bridge.service_pending()
            && !self.service_ui.preferences.pending()
            && self.service_ui.status.as_ref().is_none_or(|s| !s.closing)
    }
    fn mic_selectable(&self) -> bool {
        !self.voice_auto_setup_pending() && self.prefs_ready()
            && self.can_live_services()
            && self
                .service_ui
                .status
                .as_ref()
                .is_some_and(|s| !s.closing && matches!(s.voice, Phase::Off))
    }
    fn enumerate_microphones(&mut self) {
        if !self.mic_enumerable() || !self.service_ui.preferences.inputs.begin() {
            return;
        }
        if let Err(e) = self.bridge.request_service(HostRequest::EnumerateInputs) {
            self.service_ui.preferences.service_error();
            self.service_ui.preferences.note = Some(e);
            self.service_ui.preferences.feedback =
                Some((PreferenceLane::Voice, PreferenceStatus::Denied));
        }
    }
    fn request_preference(&mut self, p: Preference) {
        if !self.prefs_ready() {
            return;
        }
        let lane = preference_lane(&p);
        let id = match self.bridge.dispatch(p.op()) {
            Ok(id) => id,
            Err(e) => {
                self.service_ui.preferences.note = Some(format!("Preference request denied: {e}"));
                self.service_ui.preferences.feedback = Some((lane, PreferenceStatus::Denied));
                return;
            }
        };
        self.service_ui.preferences.pending = Some(Pending { id, expected: p });
        self.service_ui.preferences.note = Some("Awaiting confirmed settings readback.".into());
        self.service_ui.preferences.feedback = Some((lane, PreferenceStatus::Pending));
        self.last_action = None;
        self.last_tracked = None;
        self.refresh();
    }
    fn choose_mic(
        &mut self,
        generation: u64,
        displayed: Option<InputDevice>,
        base: Option<VoiceInput>,
    ) {
        if !self.mic_selectable() {
            return;
        }
        let snap = self.bridge.snapshot();
        let Some(choice) = self
            .service_ui
            .preferences
            .inputs
            .choice(generation, displayed.as_ref())
        else {
            return;
        };
        let Some(p) = Preference::voice(&snap, &base, choice) else {
            return;
        };
        self.request_preference(p);
    }
    fn open_port_editor(&mut self, expected: u16) {
        let snap = self.bridge.snapshot();
        if self.port_editable(&snap) && snap.settings.api_port == expected {
            self.service_ui.preferences.begin_port(expected);
        }
    }
    fn access_port_text(&mut self, generation: u64) -> Option<&mut TextEdit> {
        let snap = self.bridge.snapshot();
        if !self.port_editable(&snap) {
            return None;
        }
        let d = self.service_ui.preferences.port.as_mut()?;
        (d.generation == generation && d.base == snap.settings.api_port).then_some(&mut d.text)
    }
    fn save_port(&mut self, generation: u64) {
        let snap = self.bridge.snapshot();
        if !self.port_editable(&snap) {
            return;
        }
        let Some(d) = &self.service_ui.preferences.port else {
            return;
        };
        if d.generation != generation {
            return;
        }
        let Some(p) = Preference::port(&snap, d.base, &d.text.text) else {
            return;
        };
        self.request_preference(p);
    }
    pub(crate) fn finish_service_preference(&mut self, e: &ActionEvidence, current: &Snapshot) {
        let _ = self.service_ui.preferences.finish(e, current);
        self.service_ui.toggle_feedback.finish(e, current);
    }
}
fn action(
    p: Palette,
    key: impl Into<String>,
    title: &str,
    enabled: bool,
    cb: impl Fn(&mut State) + 'static,
) -> El {
    let node = el()
        .key(key.into())
        .role("button")
        .label(title)
        .aria_disabled(!enabled)
        .disabled(!enabled)
        .focusable(enabled)
        .h(31.)
        .px(8.)
        .radius(7.)
        .center()
        .fill(ca(p.tint, 0.12))
        .child(label(title, 11.5, 550., if enabled { TEXT } else { DIM }));
    let node = interactive_feedback(
        node.border(1.0, ca(0xffffff, if enabled { 0.19 } else { 0.08 })),
        p.primary,
        enabled,
    );
    if enabled { node.on_press(cb) } else { node }
}
fn choice_action(
    p: Palette,
    key: impl Into<String>,
    title: &str,
    enabled: bool,
    selected: bool,
    cb: impl Fn(&mut State) + 'static,
) -> El {
    let indicator = el()
        .size(15.0, 15.0)
        .radius(7.5)
        .border(
            1.0,
            ca(
                if selected { p.primary } else { 0xffffff },
                if selected { 0.92 } else { 0.33 },
            ),
        )
        .center()
        .child(
            el().size(7.0, 7.0)
                .radius(3.5)
                .fill(ca(p.primary, if selected { 1.0 } else { 0.0 })),
        );
    let node = row()
        .w_full()
        .min_w(0.0)
        .gap(7.0)
        .px(9.0)
        .py(7.0)
        .radius(7.0)
        .center_y()
        .fill(if selected {
            ca(p.primary, 0.22)
        } else {
            ca(p.tint, 0.12)
        })
        .border(
            1.0,
            ca(
                if selected { p.primary } else { 0xffffff },
                if selected { 0.65 } else { 0.12 },
            ),
        )
        .child(indicator)
        .child(
            label(
                title,
                11.5,
                550.0,
                if selected {
                    p.primary
                } else if enabled {
                    TEXT
                } else {
                    DIM
                },
            )
            .grow(1.0),
        )
        .key(key.into())
        .role("radio")
        .label(title)
        .checked(selected)
        .disabled(!enabled)
        .aria_disabled(!enabled)
        .focusable(enabled);
    let node = interactive_feedback(node, p.primary, enabled);
    if enabled { node.on_press(cb) } else { node }
}
pub fn api_port_editor(p: Palette, s: &State, snapshot: &Snapshot) -> El {
    let mut body = col().w_full().gap(5.).child(label(
        format!("Saved port: {} (1024–65535)", snapshot.settings.api_port),
        11.5,
        500.,
        TEXT,
    ));
    let eligible = s.port_editable(snapshot);
    if s.can_live_services() && s.service_ui.status.is_none() {
        body = body.child(action(
            p,
            "service-check-status",
            "Check service status",
            !s.bridge.service_pending(),
            |s| s.request_live_service(HostRequest::Poll),
        ));
    }
    if let Some(d) = &s.service_ui.preferences.port {
        let g = d.generation;
        let stale = d.base != snapshot.settings.api_port;
        let valid = Preference::port(snapshot, d.base, &d.text.text).is_some();
        body = body
            .child(
                crate::text_fields::single_line(&d.text, TextStyle::new(12.0, 600.0))
                    .key("api-port-input")
                    .label("Saved API port")
                    .max_len(5)
                    .w_full()
                    .h(32.)
                    .px(8.)
                    .radius(7.)
                    .fill(ca(p.base, 0.42))
                    .color(c(TEXT))
                    .disabled(!eligible || stale)
                    .on_edit_opt(move |s: &mut State| s.access_port_text(g)),
            )
            .child(
                row()
                    .gap(5.)
                    .child(action(
                        p,
                        "api-port-apply",
                        "Apply saved port",
                        eligible && valid,
                        move |s| s.save_port(g),
                    ))
                    .child(action(
                        p,
                        "api-port-cancel",
                        "Cancel",
                        !s.service_ui.preferences.pending(),
                        |s| {
                            if !s.service_ui.preferences.pending() {
                                s.service_ui.preferences.port = None;
                            }
                        },
                    )),
            );
        if stale {
            body = body.child(label(
                "Saved port changed elsewhere. Cancel and edit the current port.",
                11.0,
                400.,
                DIM,
            ));
        }
    } else {
        let base = snapshot.settings.api_port;
        body = body.child(action(
            p,
            "api-port-edit",
            "Edit saved port",
            eligible,
            move |s| s.open_port_editor(base),
        ));
    }
    body=body.child(label(if eligible{"Saving changes the next explicit start only. No bind occurs."}else{"A confirmed stopped API and explicit owned settings are required. Preview never saves this preference."},10.5,400.,DIM));
    if let Some(feedback) = s
        .service_ui
        .preferences
        .feedback_view(p, PreferenceLane::Port)
    {
        body = body.child(feedback);
    }
    body
}
pub fn mic_picker(p: Palette, s: &State, snapshot: &Snapshot) -> El {
    let model = &s.service_ui.preferences.inputs;
    let g = model.generation();
    let eligible = s.mic_selectable();
    let base = snapshot.settings.voice_input.clone();
    let mut body = col().w_full().gap(5.).child(action(
        p,
        "service-mic-enumerate",
        if matches!(model.catalog, Catalog::Confirmed(_) | Catalog::Unavailable(_)) { "Refresh microphone choices" } else { "List microphone choices" },
        s.mic_enumerable(),
        |s| s.enumerate_microphones(),
    ));
    if base.is_none() {
        body=body.child(label("Auto selects an available microphone or a uniquely active input when voice is enabled. Speak during startup if multiple microphones are available; manual selection remains available.",11.,400.,MUTED));
    }
    match &model.catalog {
        Catalog::Idle => {}
        Catalog::Pending => {
            body = body.child(label("Enumerating input choices…", 11., 400., MUTED))
        }
        Catalog::Unavailable(e) => body = body.child(label(e, 11., 400., DIM)),
        Catalog::Confirmed(rows) => {
            if rows.is_empty() {
                body=body.child(label("No named input was enumerated; the OS query may be unavailable. Auto cannot select an unavailable endpoint.",11.,400.,DIM));
            }
            let before = base.clone();
            body = body.child(choice_action(
                p,
                "service-mic-default",
                if base.is_none() {
                    "Auto microphone (saved)"
                } else {
                    "Use Auto microphone"
                },
                eligible && base.is_some(),
                base.is_none(),
                move |s| s.choose_mic(g, None, before.clone()),
            ));
            for (i, d) in rows.iter().enumerate() {
                let chosen = base
                    .as_ref()
                    .is_some_and(|x| dewpoint_voice::same_input_endpoint(&x.id,&d.id));
                let title = format!(
                    "{}{}{}",
                    d.name,
                    if d.is_default {
                        " (current Windows default)"
                    } else {
                        ""
                    },
                    if chosen { " (saved)" } else { "" }
                );
                let displayed = d.clone();
                let before = base.clone();
                body = body.child(choice_action(
                    p,
                    format!("service-mic-choice-{i}"),
                    &title,
                    eligible && !chosen,
                    chosen,
                    move |s| s.choose_mic(g, Some(displayed.clone()), before.clone()),
                ));
                if rows.iter().filter(|r| r.name == d.name).count() > 1 {
                    body = body.child(mono(d.id.as_str(), 10., DIM));
                }
            }
        }
    }
    if let Some(feedback) = s
        .service_ui
        .preferences
        .feedback_view(p, PreferenceLane::Voice)
    {
        body = body.child(feedback);
    }
    if matches!(model.catalog,Catalog::Idle) {return body;}
    let selection_hint = if s.voice_auto_setup_pending() {
        "Cancel the current Whisper setup before changing the saved input."
    } else if s.service_ui.status.as_ref().is_some_and(|h| matches!(h.voice, Phase::Running { .. })) {
        "You can inspect this list now. Stop the microphone above before choosing another input."
    } else if s.service_ui.status.as_ref().is_some_and(|h| matches!(h.voice, Phase::Failed { .. } | Phase::Unconfirmed { .. })) {
        "Reset or verify microphone release above before changing the saved input."
    } else {
        "Choosing an input leaves the microphone off."
    };
    body.child(label(selection_hint,10.5,400.,DIM))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_service_host_candidate::HostStatus;
    use crate::service_lifecycle::InputReceipt;
    fn reply(inputs: Option<InputReceipt>, closing: bool) -> HostReply {
        HostReply {
            status: HostStatus {
                api: Phase::Off,
                voice: Phase::Off,
                voice_status: None,
                voice_prefs: Default::default(),
                closing,
                resources_verified_quiescent: true,
            },
            result: Ok(()),
            inputs,
            routes: vec![],
            api_publication_errors: vec![],
        }
    }
    #[test]
    fn fake_host_receipt_consumed_only_for_explicit_pending_catalogue() {
        let mut p = PreferencesUi::default();
        let d = InputDevice {
            id: "exact fake token".into(),
            name: "Fixture microphone".into(),
            is_default: true,
        };
        let mut r = reply(Some(InputReceipt::Confirmed(vec![d.clone()])), false);
        p.observe_service(&mut r);
        assert!(matches!(p.inputs.catalog, Catalog::Idle));
        assert!(p.inputs.begin());
        let g = p.inputs.generation();
        p.observe_service(&mut r);
        assert_eq!(
            p.inputs.choice(g, Some(&d)),
            Some(Some(VoiceInput {
                id: d.id.clone(),
                name: d.name.clone()
            }))
        );
        assert!(p.inputs.begin());
        let mut closing = reply(Some(InputReceipt::Confirmed(vec![d.clone()])), true);
        p.observe_service(&mut closing);
        assert!(p.inputs.choice(p.inputs.generation(), Some(&d)).is_none());
    }
    #[test]
    fn live_capture_failure_can_list_without_changing_input_or_stopping() {
        use crate::engine_session::{EngineSession,ServiceShutdown};
        use crate::service_lifecycle::{VoiceConfig,VoiceProvider};
        use std::time::{Duration,Instant};
        let (session,observed)=EngineSession::fake_service_fixture().unwrap();
        let (mut state,owner)=State::from_owned_session(session);
        state.live_launch=true;
        let wait=|s:&mut State| {
            let until=Instant::now()+Duration::from_secs(2);
            while s.bridge.service_pending() {
                s.poll_service_receipt();
                assert!(Instant::now()<until);
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        state.request_live_service(HostRequest::Poll);
        wait(&mut state);
        state.request_live_service(HostRequest::Voice(Some(VoiceConfig {
            input_id:None,online_dictation:false,provider:VoiceProvider::Windows,
        })));
        wait(&mut state);
        assert!(matches!(state.service_ui.status.as_ref().unwrap().voice,Phase::Running{..}));
        // Only the snapshot state changes; fake host never opens microphone.
        state.service_ui.status.as_mut().unwrap().voice_status.as_mut().unwrap().state=dewpoint_voice::VoiceState::NoMic;
        assert!(state.mic_enumerable());
        assert!(!state.mic_selectable());
        let before=state.bridge.snapshot().settings.voice_input.clone();
        state.enumerate_microphones();
        wait(&mut state);
        assert!(matches!(state.service_ui.preferences.inputs.catalog,Catalog::Confirmed(_)));
        assert_eq!(state.bridge.snapshot().settings.voice_input,before);
        assert_eq!(observed(),["voice-start","enumerate"]);
        assert!(!state.mic_selectable());
        state.request_live_service(HostRequest::Voice(None));
        wait(&mut state);
        assert!(state.mic_selectable());
        assert_eq!(observed(),["voice-start","enumerate","voice-stop"]);
        assert_eq!(owner.shutdown(Duration::from_secs(2)).unwrap().services,ServiceShutdown::Verified);
    }

    #[test]
    fn fake_receipt_cannot_admit_preview_mic_choice() {
        let mut s = State::default();
        s.page(6);
        let d = InputDevice {
            id: "fixture-only".into(),
            name: "Fixture mic".into(),
            is_default: false,
        };
        assert!(s.service_ui.preferences.inputs.begin());
        let mut r = reply(Some(InputReceipt::Confirmed(vec![d])), false);
        s.service_ui.preferences.observe_service(&mut r);
        s.service_ui.status = Some(r.status);
        let before = s.bridge.snapshot();
        let mut rt = rune::Runtime::new(s, crate::view, (1440., 1800.), rune::Env::new(true, 1.));
        rt.click("nav-voice");
        rt.click("service-mic-choice-0");
        assert_eq!(*rt.state.bridge.snapshot(), *before);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(rt.state.last_action.is_none());
        assert!(!rt.state.can_live_services());
    }
    #[test]
    fn temporary_owner_pointer_port_preference_no_bind() {
        use crate::engine_session::EngineSession;
        use std::time::{Duration, Instant};
        let (state, owner) =
            State::from_owned_session(EngineSession::temporary_in_memory().unwrap());
        let mut rt =
            rune::Runtime::new(state, crate::view, (1440., 1800.), rune::Env::new(true, 1.));
        rt.update(|s, _| s.page(6));
        let before = rt.state.bridge.snapshot();
        assert!(!before.api.running);
        rt.click("nav-api");
        rt.click("api-port-edit");
        fn replace(rt: &mut rune::Runtime<State>, value: &str) {
            rt.click("api-port-input");
            rt.key(rune::KeyEvent {
                key: rune::Key::Command('a'),
                mods: rune::Mods {
                    cmd: true,
                    ..Default::default()
                },
            });
            rt.key(rune::KeyEvent {
                key: rune::Key::Text(value.into()),
                mods: Default::default(),
            });
            rt.frame(0.0);
        }
        replace(&mut rt, "1023");
        rt.click("api-port-apply");
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert_eq!(
            rt.state.bridge.snapshot().settings.api_port,
            before.settings.api_port
        );
        let wanted = if before.settings.api_port == 8199 {
            8200
        } else {
            8199
        };
        replace(&mut rt, &wanted.to_string());
        rt.click("api-port-apply");
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            rt.update(|s, _| {
                s.refresh();
            });
            rt.frame(0.0);
            if rt.state.service_ui.preferences.port.is_none()
                && rt.state.bridge.pending_count() == 0
            {
                break;
            }
            assert!(
                Instant::now() < until,
                "port receipt pending: {:?}",
                rt.state.service_ui.preferences.note
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let after = rt.state.bridge.snapshot();
        assert_eq!(after.settings.api_port, wanted);
        assert!(!after.api.running);
        assert!(rt.state.service_ui.status.is_none());
        assert!(
            rt.state
                .service_ui
                .preferences
                .note
                .as_deref()
                .unwrap()
                .contains("No service was started")
        );
        assert!(after.device.is_none() && !after.live.heating);
        drop(rt);
        let _ = owner.shutdown(Duration::from_secs(3)).unwrap();
    }
}
