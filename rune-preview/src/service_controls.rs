//! Explicit native service controls. Runtime observations are separate from persisted preferences.
use crate::hud_native::{HudPlacement, HudPlacementAnchor};
use crate::live_service_host_candidate::{HostReply, HostRequest, HostStatus};
use crate::physical_control_render::{RenderControl, now_ms};
use crate::service_lifecycle::{LocalPage, Phase, VoiceConfig, VoiceRoute};
use crate::{
    DIM, MUTED, State, TEXT, ca, interactive_feedback, label as base_label, mono, palette::Palette,
    pill,
};
use dewpoint_core::engine::PhysicalDeviceScope;
use dewpoint_voice::{
    clamp_dab_duration, wake_word, VoicePrefs, VoiceState,
    MAX_PHRASE_WINDOW_MS, MIN_PHRASE_WINDOW_MS, PHRASE_WINDOW_STEP_MS,
};
use rune::{El, Tx, TextEdit, TextStyle, col, el, row, text_input};
use std::time::{Duration, Instant};

fn current_voice_prefs(s: &State) -> VoicePrefs {
    s.service_ui
        .status
        .as_ref()
        .map(|h| h.voice_prefs.clone())
        .unwrap_or_default()
}
fn carta_family(s: &State) -> bool { s.bridge.snapshot().device_family() == dewpoint_core::fields::DeviceFamily::Carta }
struct WakeEditor { carta: bool, edit: TextEdit }
impl std::fmt::Debug for WakeEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.debug_struct("WakeEditor").field("carta", &self.carta).finish_non_exhaustive() }
}
fn label(value: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    base_label(value, size, weight, color)
        .wrap_anywhere()
        .min_w(0.0)
}
#[path = "preference_model.rs"]
mod preference_model;
#[path = "preference_ui.rs"]
mod preference_ui;
pub use preference_ui::{api_port_editor, mic_picker};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceLane {
    Api,
    Voice,
}
#[derive(Debug)]
struct ServiceFeedback {
    label: String,
    state: FeedbackState,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FeedbackState {
    Pending,
    Confirmed,
    Denied,
    Unconfirmed,
}
fn action_lane(action: &HostRequest) -> Option<ServiceLane> {
    match action {
        HostRequest::Api(_) => Some(ServiceLane::Api),
        HostRequest::Voice(_)
        | HostRequest::Mute(_)
        | HostRequest::VoicePrefs(_)
        | HostRequest::RetryVoiceRelease => Some(ServiceLane::Voice),
        HostRequest::EnumerateInputs | HostRequest::Poll => None,
    }
}
fn pending_label(action: &HostRequest) -> &'static str {
    match action {
        HostRequest::Api(Some(_)) => "Starting local API...",
        HostRequest::Api(None) => "Stopping local API...",
        HostRequest::Voice(Some(_)) => "Starting microphone...",
        HostRequest::Voice(None) => "Stopping microphone...",
        HostRequest::Mute(true) => "Muting microphone...",
        HostRequest::Mute(false) => "Unmuting microphone...",
        HostRequest::VoicePrefs(_) => "Applying voice options...",
        HostRequest::RetryVoiceRelease => "Verifying microphone release...",
        HostRequest::EnumerateInputs | HostRequest::Poll => "Checking service...",
    }
}
fn service_receipt(action: &HostRequest, reply: &HostReply) -> ServiceFeedback {
    if let Err(error) = &reply.result {
        return ServiceFeedback {
            label: format!("Request denied: {error:?}"),
            state: FeedbackState::Denied,
        };
    }
    let status = &reply.status;
    let exact = !status.closing
        && match action {
            HostRequest::Api(Some(port)) => {
                matches!(&status.api, Phase::Running { config, .. } if config == port)
                    && reply.api_publication_errors.is_empty()
            }
            HostRequest::Api(None) => {
                matches!(status.api, Phase::Off) && reply.api_publication_errors.is_empty()
            }
            HostRequest::Voice(Some(wanted)) => {
                matches!(&status.voice, Phase::Running { config, .. } if config == wanted)
                    && status
                        .voice_status
                        .as_ref()
                        .is_some_and(|v| v.state == dewpoint_voice::VoiceState::Listening)
            }
            HostRequest::Voice(None) | HostRequest::RetryVoiceRelease => {
                matches!(status.voice, Phase::Off)
            }
            HostRequest::Mute(muted) => {
                matches!(status.voice, Phase::Running { .. })
                    && status.voice_status.as_ref().is_some_and(|v| {
                        if *muted {
                            v.state == dewpoint_voice::VoiceState::Muted
                        } else {
                            v.state == dewpoint_voice::VoiceState::Listening
                        }
                    })
            }
            HostRequest::VoicePrefs(wanted) => status.voice_prefs == *wanted,
            HostRequest::Poll | HostRequest::EnumerateInputs => false,
        };
    if exact {
        ServiceFeedback {
            label: "Last change confirmed by service".into(),
            state: FeedbackState::Confirmed,
        }
    } else {
        ServiceFeedback {
            label: "Request not confirmed; check reported service state".into(),
            state: FeedbackState::Unconfirmed,
        }
    }
}
fn feedback_view(p: Palette, key: &'static str, feedback: &ServiceFeedback) -> El {
    let color = match feedback.state {
        FeedbackState::Confirmed => p.primary,
        FeedbackState::Pending | FeedbackState::Unconfirmed => 0xfbbf24,
        FeedbackState::Denied => 0xf87171,
    };
    label(feedback.label.as_str(), 11.5, 550., color)
        .role("status")
        .key(key)
}
#[derive(Debug, Default)]
pub struct ServiceUi {
    pub status: Option<HostStatus>,
    pub(crate) toggle_feedback: crate::settings_view_model::ToggleFeedback,
    pending_control: Option<HostRequest>,
    api_feedback: Option<ServiceFeedback>,
    voice_feedback: Option<ServiceFeedback>,
    pub preferences: preference_ui::PreferencesUi,
    pub note: Option<String>,
    wake_editor: Option<WakeEditor>,
    last_poll: Option<Instant>,
    routes: Vec<VoiceRoute>,
}
impl ServiceUi {
    pub(crate) fn control_pending(&self) -> bool {
        self.pending_control.is_some()
    }
    fn put_feedback(&mut self, lane: ServiceLane, feedback: ServiceFeedback) {
        match lane {
            ServiceLane::Api => self.api_feedback = Some(feedback),
            ServiceLane::Voice => self.voice_feedback = Some(feedback),
        }
    }
}
impl State {
    pub(crate) fn can_live_services(&self) -> bool {
        self.live_launch && self.bridge.has_live_services() && !self.bridge.is_closed()
    }
    pub(crate) fn request_live_service(&mut self, action: HostRequest) {
        if matches!(&action, HostRequest::Voice(Some(_))) && self.ai.as_ref().is_some_and(|ai| ai.capture_pending()) {
            self.service_ui.note = Some("Local recording is still running. Cancel or finish it before enabling Windows voice recognition.".into());
            return;
        }
        if !self.can_live_services() || self.bridge.service_pending() {
            return;
        }
        let lane = action_lane(&action);
        match self.bridge.request_service(action.clone()) {
            Ok(()) => {
                if let Some(lane) = lane {
                    self.service_ui.put_feedback(
                        lane,
                        ServiceFeedback {
                            label: pending_label(&action).into(),
                            state: FeedbackState::Pending,
                        },
                    );
                    self.service_ui.pending_control = Some(action);
                }
                self.service_ui.note = Some("Service request pending...".into());
            }
            Err(e) => {
                if let Some(lane) = lane {
                    self.service_ui.put_feedback(
                        lane,
                        ServiceFeedback {
                            label: format!("Request failed: {e}"),
                            state: FeedbackState::Denied,
                        },
                    );
                }
                self.service_ui.note = Some(e);
            }
        }
    }
    pub(crate) fn poll_service_receipt(&mut self) -> bool {
        let Some(result) = self.bridge.poll_service() else {
            return false;
        };
        let action = self.service_ui.pending_control.take();
        match result {
            Ok(mut reply) => {
                if let Some(action) = &action {
                    if let Some(lane) = action_lane(action) {
                        self.service_ui
                            .put_feedback(lane, service_receipt(action, &reply));
                    }
                }
                self.service_ui.preferences.observe_service(&mut reply);
                let fresh_status = self.service_ui.status.is_none()
                    || matches!(action, Some(HostRequest::VoicePrefs(_)));
                if fresh_status {
                    self.hud_lifecycle
                        .set_placement(HudPlacement::from_prefs(&reply.status.voice_prefs));
                }
                self.service_ui.status = Some(reply.status);
                if let Err(e) = reply.result {
                    self.service_ui.note = Some(format!("Service request denied: {e:?}"));
                } else if !reply.api_publication_errors.is_empty() {
                    self.service_ui.note = Some(format!(
                        "API state publication failed: {:?}",
                        reply.api_publication_errors
                    ));
                } else {
                    self.service_ui.note = None;
                }
                self.service_ui.routes.extend(reply.routes);
            }
            Err(e) => {
                if let Some(lane) = action.as_ref().and_then(action_lane) {
                    self.service_ui.put_feedback(
                        lane,
                        ServiceFeedback {
                            label: format!("Service worker unavailable: {e:?}"),
                            state: FeedbackState::Denied,
                        },
                    );
                }
                self.service_ui.preferences.service_error();
                self.service_ui.note = Some(format!("Service worker unavailable: {e:?}"));
            }
        }
        true
    }
    pub(crate) fn poll_service_runtime(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        let now = Instant::now();
        self.hud_subtitle.observe_voice(
            self.service_ui
                .status
                .as_ref()
                .and_then(|h| h.voice_status.as_ref()),
            now,
        );
        let subtitle_after = self.hud_subtitle.current(now);
        let subtitle_live = subtitle_after.is_some();
        changed |= self.hud_lifecycle.poll_subtitle(now, subtitle_after);
        if subtitle_live || self.hud_lifecycle.wants_open() {
            tx.wake_after(Duration::from_millis(200));
        }
        if self.step_timed_dab() {
            changed = true;
        }
        if self.timed_dab.is_some() {
            tx.wake_after(Duration::from_millis(350));
        }
        for route in std::mem::take(&mut self.service_ui.routes) {
            match route {
                VoiceRoute::OpenPage(p) => {
                    self.page(match p {
                        LocalPage::Dashboard => 0,
                        LocalPage::Curves => 1,
                        LocalPage::Profiles => 2,
                        LocalPage::Lantern => 3,
                        LocalPage::History => 4,
                        LocalPage::Achievements => 5,
                        LocalPage::Settings => 6,
                    });
                    changed = true;
                }
                VoiceRoute::OpenHud if !self.hud_lifecycle.wants_open() => {
                    self.toggle_hud(tx);
                    changed = true;
                }
                VoiceRoute::CloseHud if self.hud_lifecycle.wants_open() => {
                    self.toggle_hud(tx);
                    changed = true;
                }
                VoiceRoute::ShowScores => {
                    self.page(4);
                    changed = true;
                }
                VoiceRoute::MoveHud(pos) => {
                    let msg = self.move_hud_to_anchor(HudPlacementAnchor::from_voice(pos), tx);
                    self.service_ui.note = Some(msg);
                    changed = true;
                }
                VoiceRoute::NudgeHud { dx, dy } => {
                    let msg = self.nudge_hud_pixels(dx, dy);
                    self.service_ui.note = Some(msg);
                    changed = true;
                }
                VoiceRoute::ResetHudPosition => {
                    let msg = self.reset_hud_position(tx);
                    self.service_ui.note = Some(msg);
                    changed = true;
                }
                VoiceRoute::StartDabTimed { duration_s } => {
                    let msg = self.start_dab_timed(duration_s);
                    self.service_ui.note = Some(msg);
                    changed = true;
                }
                VoiceRoute::OwnerReview(_) => {
                    self.service_ui.note = Some(
                        "Voice recognized an action that requires explicit manual confirmation."
                            .into(),
                    );
                    changed = true;
                }
                _ => {}
            }
        }
        let running = self.service_ui.status.as_ref().is_some_and(|s| {
            matches!(s.api, Phase::Running { .. }) || matches!(s.voice, Phase::Running { .. })
        });
        if self.can_live_services() && running {
            let interval = Duration::from_millis(350);
            let now = Instant::now();
            if !self.bridge.service_pending()
                && self
                    .service_ui
                    .last_poll
                    .is_none_or(|t| now.saturating_duration_since(t) >= interval)
            {
                let _ = self.bridge.request_service(HostRequest::Poll);
                self.service_ui.last_poll = Some(now);
            }
            tx.wake_after(interval);
        }
        changed
    }
    fn toggle_api_service(&mut self) {
        let stop = self
            .service_ui
            .status
            .as_ref()
            .is_some_and(|s| matches!(s.api, Phase::Running { .. }));
        if !stop && self.service_ui.preferences.pending() {
            return;
        }
        let port = self.bridge.snapshot().settings.api_port;
        self.request_live_service(HostRequest::Api(if stop { None } else { Some(port) }));
    }
    fn toggle_voice_service(&mut self) {
        let stop = self
            .service_ui
            .status
            .as_ref()
            .is_some_and(|s| matches!(s.voice, Phase::Running { .. }));
        if !stop && self.service_ui.preferences.pending() {
            return;
        }
        let mic = self
            .bridge
            .snapshot()
            .settings
            .voice_input
            .as_ref()
            .map(|v| v.id.clone());
        self.request_live_service(HostRequest::Voice(if stop {
            None
        } else {
            Some(VoiceConfig {
                input_id: mic,
                online_dictation: false,
            })
        }));
    }
}
fn phase<C>(p: Option<&Phase<C>>) -> &'static str {
    match p {
        None | Some(Phase::Off) => "Off",
        Some(Phase::Running { .. }) => "Running",
        Some(Phase::Starting { .. }) => "Starting",
        Some(Phase::Stopping { .. }) => "Stopping",
        Some(Phase::Failed { .. }) => "Failed",
        Some(Phase::Unconfirmed { .. }) => "Release unconfirmed",
    }
}
fn button(p: Palette, key: &'static str, title: &str, enabled: bool) -> El {
    interactive_feedback(
        el().key(key)
            .role("button")
            .disabled(!enabled)
            .focusable(enabled)
            .aria_disabled(!enabled)
            .h(34.)
            .px(11.)
            .center()
            .radius(8.)
            .fill(ca(p.tint, 0.16))
            .border(1.0, ca(0xffffff, if enabled { 0.19 } else { 0.08 }))
            .child(label(title, 12., 600., if enabled { TEXT } else { DIM })),
        p.primary,
        enabled,
    )
}
pub fn api_controls(p: Palette, s: &State) -> El {
    let phase_ref = s.service_ui.status.as_ref().map(|v| &v.api);
    let running = matches!(phase_ref, Some(Phase::Running { .. }));
    let enabled = s.can_live_services()
        && !s.bridge.service_pending()
        && (running || !s.service_ui.preferences.pending())
        && !matches!(
            phase_ref,
            Some(Phase::Unconfirmed { .. } | Phase::Starting { .. } | Phase::Stopping { .. })
        );
    let mut body = col().gap(6.)
        .child(pill(format!("Service: {}",phase(phase_ref)),if running{p.primary}else{DIM}))
        .child(label("Starting the local API allows localhost programs to send control commands. Off until explicitly started.",11.5,400.,MUTED))
        .child(button(p,"service-api-toggle",if running{"Stop local API"}else{"Start local API"},enabled).on_press(|s:&mut State|s.toggle_api_service()));
    if let Some(feedback) = &s.service_ui.api_feedback {
        body = body.child(feedback_view(p, "service-api-feedback", feedback));
    }
    body
}
pub fn voice_controls(p: Palette, s: &State) -> El {
    let prefs = current_voice_prefs(s);
    let carta = carta_family(s);
    let requested_wake = prefs.effective_wake(carta);
    let phase_ref = s.service_ui.status.as_ref().map(|v| &v.voice);
    let running = matches!(phase_ref, Some(Phase::Running { .. }));
    let unconfirmed = matches!(phase_ref, Some(Phase::Unconfirmed { .. }));
    let eligible = s.can_live_services() && !s.bridge.service_pending();
    let enabled = eligible
        && (running || !s.service_ui.preferences.pending())
        && !matches!(
            phase_ref,
            Some(Phase::Unconfirmed { .. } | Phase::Starting { .. } | Phase::Stopping { .. })
        );
    let status = s
        .service_ui
        .status
        .as_ref()
        .and_then(|v| v.voice_status.as_ref());
    let muted = status.is_some_and(|v| v.state == VoiceState::Muted);
    let input_state = status.map(|v| v.state);
    let (input_label, input_color) = match (running, input_state) {
        (true, Some(VoiceState::Listening)) => ("Listening", p.primary),
        (true, Some(VoiceState::Muted)) => ("Muted", 0xfbbf24),
        (true, Some(VoiceState::Starting)) => ("Starting", 0xfbbf24),
        (true, Some(VoiceState::NoMic)) => ("No microphone", 0xf87171),
        (true, Some(VoiceState::PermissionDenied)) => ("Permission denied", 0xf87171),
        (true, Some(VoiceState::Unsupported)) => ("Unsupported", 0xf87171),
        (true, Some(VoiceState::Error)) => ("Error", 0xf87171),
        (true, Some(VoiceState::Off) | None) => ("Worker running · capture unconfirmed", 0xfbbf24),
        (false, _) => (phase(phase_ref), DIM),
    };
    let mut body = col()
        .gap(6.)
        .child(pill(format!("Microphone: {input_label}"), input_color))
        .child(label(
            "Voice provider: Windows offline command grammar. Installed local AI is a separate text assistant, not the microphone recognizer. Hardware commands require manual confirmation.",
            11.5,
            400.,
            MUTED,
        ))
        .child(
            row()
                .gap(6.)
                .child(
                    button(
                        p,
                        "service-voice-toggle",
                        if running { "Stop microphone" } else { "Enable microphone" },
                        enabled,
                    )
                    .on_press(|s: &mut State| s.toggle_voice_service()),
                )
                .child(
                    button(
                        p,
                        "service-voice-mute",
                        if muted { "Unmute" } else { "Mute" },
                        eligible && running,
                    )
                    .on_press(move |s: &mut State| s.request_live_service(HostRequest::Mute(!muted))),
                ),
        );
    if unconfirmed {
        body = body.child(
            button(p, "service-voice-retry", "Verify microphone release", eligible)
                .on_press(|s: &mut State| s.request_live_service(HostRequest::RetryVoiceRelease)),
        );
    }
    // Wake-word status and what the engine last heard.
    let effective_wake = if running { status.map(|v| v.wake_word.as_str()).unwrap_or(&requested_wake) } else { &requested_wake };
    let wake_label = wake_word(effective_wake).map(|w| w.label).unwrap_or(effective_wake);
    let window_s = prefs.phrase_window_ms as f32 / 1000.;
    let (caption, caption_color) = if !prefs.wake_enabled {
        (
            "Wake word off: commands are accepted from any speech. Turn the wake word on to stop accidental actions.".to_string(),
            0xfbbf24,
        )
    } else if running && status.is_some_and(|v| v.wake_armed) {
        let remaining = status.map(|v| v.wake_armed_remaining_ms).unwrap_or(0) as f32 / 1000.;
        (
            format!("{wake_label} heard: say your command now ({remaining:.1} s left)."),
            p.primary,
        )
    } else if running {
        (
            format!("Say \"{wake_label}\", then your command. \"{wake_label}\" alone waits {window_s:.1} s for the next phrase."),
            TEXT,
        )
    } else {
        (
            format!("Wake word \"{wake_label}\" is required before a command. A wake word alone opens a {window_s:.1} s phrase window."),
            MUTED,
        )
    };
    body = body.child(
        label(caption, 11.5, 550., caption_color)
            .role("status")
            .key("service-voice-caption"),
    );
    if let Some(v) = status {
        if v.state == VoiceState::Listening {
            if let Some(partial) = &v.partial_phrase {
                body = body.child(
                    label(format!("Hearing: {partial}…"), 11.5, 500., TEXT)
                        .key("service-voice-hearing"),
                );
            }
            if let Some(phrase) = &v.last_phrase {
                body = body.child(
                    label(format!("Heard: \"{phrase}\""), 11.5, 450., MUTED)
                        .key("service-voice-heard"),
                );
            }
            if let Some(command) = &v.last_command {
                body = body.child(
                    label(format!("Last command: {command}"), 11.5, 550., p.primary)
                        .key("service-voice-last-command"),
                );
            }
        }
        let level = v.input_level.clamp(0.0, 1.0);
        body = body.child(
            row()
                .gap(8.)
                .center_y()
                .child(label("Input", 10.5, 500., MUTED))
                .child(
                    row()
                        .w(170.)
                        .h(5.)
                        .radius(2.5)
                        .fill(ca(p.tint, 0.18))
                        .child(
                            el()
                                .w((170. * level).max(1.5))
                                .h(5.)
                                .radius(2.5)
                                .fill(ca(p.primary, if level > 0.0 { 0.95 } else { 0.25 })),
                        ),
                )
                .child(label(format!("{:.0}%", level * 100.0), 10.5, 500., MUTED)),
        );
    }
    // Adjustable wake-word options: saved to voice.json and applied live to a running engine.
    body = body.child(label("Voice options (saved and applied live)", 11., 600., MUTED));
    body = body.child(
        row()
            .gap(6.)
            .center_y()
            .child(
                button(
                    p,
                    "service-voice-wake-toggle",
                    if prefs.wake_enabled { "Wake word: On" } else { "Wake word: Off" },
                    eligible,
                )
                .on_press(|s: &mut State| {
                    let mut next = current_voice_prefs(s);
                    next.wake_enabled = !next.wake_enabled;
                    s.request_live_service(HostRequest::VoicePrefs(next));
                }),
            )
            .child(label("Require the wake word before any command runs.", 11., 400., MUTED)),
    );
    let default_wake = VoicePrefs::family_default(carta);
    let default_label = if carta { "Carta" } else { "Puffco" };
    let default_key = if carta { "service-voice-wake-carta" } else { "service-voice-wake-puffco" };
    body = body.child(label(format!("Wake phrase: {} (saved for {})", requested_wake, default_label), 11.5, 600., TEXT));
    if running && effective_wake != requested_wake {
        body = body.child(label("Waiting for the recognizer to apply the selected wake phrase.", 11., 400., 0xfbbf24));
    }
    body = body.child(row().gap(6.).center_y()
        .child(choice_chip(p, default_key, default_label, eligible, requested_wake == default_wake, move |s: &mut State| {
            let mut next = current_voice_prefs(s);
            if next.set_family_wake(carta, default_wake) { s.request_live_service(HostRequest::VoicePrefs(next)); }
            s.service_ui.wake_editor = None;
        }))
        .child(button(p, "service-voice-wake-custom", "Custom phrase", eligible).on_press(move |s: &mut State| {
            s.service_ui.wake_editor = Some(WakeEditor { carta, edit: TextEdit::new(current_voice_prefs(s).effective_wake(carta)) });
        })));
    if let Some(editor) = s.service_ui.wake_editor.as_ref().filter(|editor| editor.carta == carta) {
        let mut validation = prefs.clone();
        let valid = validation.set_family_wake(carta, &editor.edit.text);
        body = body.child(text_input(&editor.edit, TextStyle::new(12., 500.))
            .key("service-voice-wake-input").label("Custom wake phrase").single_line().max_len(40).w_full().h(37.).px(10.).radius(8.)
            .fill(ca(p.base, 0.5)).border(1., ca(p.tint, 0.3)).focus_border(crate::c(p.primary)).color(crate::c(TEXT))
            .invalid(!valid).disabled(!eligible)
            .on_edit_opt(move |s: &mut State| s.service_ui.wake_editor.as_mut().filter(|e| e.carta == carta).map(|e| &mut e.edit)))
            .child(label("Use 1–4 English words (2–40 letters/spaces), not an existing command.", 11., 400., MUTED))
            .child(row().gap(6.)
                .child(button(p, "service-voice-wake-save", "Save phrase", eligible && valid).on_press(move |s: &mut State| {
                    if carta_family(s) != carta { return; }
                    let Some(editor) = s.service_ui.wake_editor.as_ref().filter(|e| e.carta == carta) else { return; };
                    let mut next = current_voice_prefs(s);
                    if next.set_family_wake(carta, &editor.edit.text) { s.request_live_service(HostRequest::VoicePrefs(next)); s.service_ui.wake_editor = None; }
                }))
                .child(button(p, "service-voice-wake-cancel", "Cancel", true).on_press(|s: &mut State| s.service_ui.wake_editor = None)));
    }
    let dec_enabled = eligible && prefs.phrase_window_ms > MIN_PHRASE_WINDOW_MS;
    let inc_enabled = eligible && prefs.phrase_window_ms < MAX_PHRASE_WINDOW_MS;
    body = body.child(
        row()
            .gap(6.)
            .center_y()
            .child(
                button(p, "service-voice-window-dec", "-0.5 s", dec_enabled).on_press(|s: &mut State| {
                    let mut next = current_voice_prefs(s);
                    next.phrase_window_ms = next
                        .phrase_window_ms
                        .saturating_sub(PHRASE_WINDOW_STEP_MS);
                    s.request_live_service(HostRequest::VoicePrefs(next));
                }),
            )
            .child(label(format!("Phrase window: {window_s:.1} s"), 11.5, 600., TEXT).key("service-voice-window"))
            .child(
                button(p, "service-voice-window-inc", "+0.5 s", inc_enabled).on_press(|s: &mut State| {
                    let mut next = current_voice_prefs(s);
                    next.phrase_window_ms = next
                        .phrase_window_ms
                        .saturating_add(PHRASE_WINDOW_STEP_MS);
                    s.request_live_service(HostRequest::VoicePrefs(next));
                }),
            )
            .child(label("Time to say the command after a wake-only phrase (1.5-10 s).", 11., 400., MUTED)),
    );
    if let Some(v) = status {
        body = body.child(mono(format!("{} | {}: {}", v.engine, v.state, v.detail), 11., MUTED).wrap_anywhere());
    }
    if let Some(feedback) = &s.service_ui.voice_feedback {
        body = body.child(feedback_view(p, "service-voice-feedback", feedback));
    }
    if let Some(note) = &s.service_ui.note {
        if s.service_ui.pending_control.is_none() && !note.starts_with("Service request") {
            body = body.child(label(note, 11.5, 400., MUTED).key("service-voice-note"));
        }
    }
    body
}
fn hud_delta_words(dx: i32, dy: i32) -> String {
    let mut parts = Vec::new();
    if dx != 0 {
        parts.push(format!("{} {} px", if dx < 0 { "left" } else { "right" }, dx.abs()));
    }
    if dy != 0 {
        parts.push(format!("{} {} px", if dy < 0 { "up" } else { "down" }, dy.abs()));
    }
    parts.join(", ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimedDabPhase {
    Starting,
    AwaitSession,
}

/// A voice-requested start awaiting verified same-device telemetry. The core applies
/// the temporary session-length override atomically with the scoped start.
#[derive(Debug)]
pub(crate) struct TimedDab {
    target_s: u32,
    requested_s: u32,
    device: PhysicalDeviceScope,
    slot: u8,
    observed_ms: u64,
    deadline: Instant,
    start_action: Option<crate::core_bridge::ActionId>,
    phase: TimedDabPhase,
}

fn voice_timed_profile(snap: &dewpoint_core::snapshot::Snapshot, target_s: u32) -> Result<u8, String> {
    if !(dewpoint_voice::DAB_MIN_DURATION_S..=dewpoint_voice::DAB_MAX_DURATION_S).contains(&target_s) {
        return Err(format!(
            "Timed dab duration must be between {} and {} seconds.",
            dewpoint_voice::DAB_MIN_DURATION_S, dewpoint_voice::DAB_MAX_DURATION_S
        ));
    }
    let slot = snap.active_slot.ok_or_else(|| "Active profile duration is unavailable.".to_owned())?;
    let mut profiles = snap.profiles.iter().filter(|profile| profile.slot == slot);
    let profile = profiles.next().ok_or_else(|| "Active profile duration is unavailable.".to_owned())?;
    if profiles.next().is_some() || !profile.duration_s.is_finite() || profile.duration_s <= 0.0 {
        return Err("Active profile duration is not verified.".into());
    }
    Ok(slot)
}

impl State {
    fn persist_hud_placement(&mut self, placement: HudPlacement) {
        self.hud_lifecycle.set_placement(placement);
        if self.service_ui.status.is_none() || !self.can_live_services() {
            return;
        }
        let mut prefs = current_voice_prefs(self);
        placement.write_prefs(&mut prefs);
        if prefs != current_voice_prefs(self) {
            self.request_live_service(HostRequest::VoicePrefs(prefs));
        }
    }

    /// Moves the HUD to an anchor preset (clears the pixel offset) and opens it if needed.
    pub(crate) fn move_hud_to_anchor(&mut self, anchor: HudPlacementAnchor, tx: &mut Tx) -> String {
        let placement = HudPlacement::at_anchor(anchor);
        self.hud_lifecycle.forget_geometry();
        self.hud_lifecycle.set_placement(placement);
        if self.hud_lifecycle.wants_open() {
            let _ = self.hud_lifecycle.apply_placement(placement);
        } else {
            self.toggle_hud(tx);
        }
        self.persist_hud_placement(placement);
        format!("HUD anchor requested: {}", anchor.label().to_lowercase())
    }

    /// Returns the HUD to its default anchor (top right) and clears any pixel offset.
    pub(crate) fn reset_hud_position(&mut self, _tx: &mut Tx) -> String {
        let placement = HudPlacement::default();
        self.hud_lifecycle.forget_geometry();
        if self.hud_lifecycle.wants_open() {
            let _ = self.hud_lifecycle.apply_placement(placement);
        }
        self.persist_hud_placement(placement);
        format!("HUD reset to {}", placement.anchor.label().to_lowercase())
    }

    /// Relative HUD move in physical pixels (right/down positive), clamped to the monitor work
    /// area. Clean entry point for semantic moves from the optional local-AI module: resolve a
    /// target anchor (`move_hud_to_anchor`) or pixel delta and call this.
    pub(crate) fn nudge_hud_pixels(&mut self, dx: i32, dy: i32) -> String {
        if dx == 0 && dy == 0 {
            return "HUD was not moved.".into();
        }
        let Some(actual) = self.hud_lifecycle.nudge_visible(dx, dy) else {
            return "HUD position unavailable; open HUD and wait for native coordinates.".into();
        };
        if actual == (0, 0) {
            return "HUD is already at the edge of the work area.".into();
        }
        // Native move already calculated the exact anchor-relative offset
        // from the clamped base coordinates, including queued rapid presses.
        let placement=self.hud_lifecycle.placement();
        self.persist_hud_placement(placement);
        let message = format!("HUD move requested {}", hud_delta_words(actual.0, actual.1));
        if actual != (dx, dy) {
            format!("{message} (clamped at the work-area edge)")
        } else {
            message
        }
    }

    /// Direct user-entered physical desktop coordinates; no recognition model,
    /// screenshot, or command parser involved.
    pub(crate) fn set_hud_absolute_pixels(&mut self,x:i32,y:i32)->String {
        let Some(receipt)=self.hud_lifecycle.set_absolute_visible(x,y) else {
            return "Open the HUD and wait for native position readback first.".into();
        };
        let placement=self.hud_lifecycle.placement();
        self.persist_hud_placement(placement);
        if receipt.applied==receipt.requested {
            format!("Position requested: X {} / Y {} px. Awaiting native readback.",receipt.applied.0,receipt.applied.1)
        } else {
            format!("Clamped to current monitor: X {} / Y {} px. Awaiting native readback.",receipt.applied.0,receipt.applied.1)
        }
    }

    /// Hook for the optional local-AI module: show a short plain-text reply in the open HUD,
    /// replacing the heard-phrase subtitle for a few seconds.
    pub(crate) fn set_ai_reply(&mut self, text: impl Into<String>) {
        self.hud_subtitle.set_ai_reply(text.into(), Instant::now());
    }

    /// Clears a previously shown local assistant response or explicit transcription.
    pub(crate) fn clear_ai_reply(&mut self) {
        self.hud_subtitle.clear_ai_reply();
    }
    /// Presentation-only handoff of an explicit local AI job result. The event
    /// is never fed into a parser, voice route, physical command, or service op.
    pub(crate) fn apply_ai_hud_caption(&mut self,event:crate::ai_controls::HudCaptionEvent) {
        use crate::ai_controls::HudCaptionEvent;
        match event {
            HudCaptionEvent::Reply(text)=>self.set_ai_reply(text),
            HudCaptionEvent::Transcript(text)=>self.hud_subtitle.set_ai_transcript(text,Instant::now()),
            HudCaptionEvent::Clear=>self.clear_ai_reply(),
        }
    }

    fn timed_dab_note(&self, target_s: u32, requested_s: u32, suffix: &str) -> String {
        let snap = self.bridge.snapshot();
        let temp = (snap.live.target_f.is_finite() && snap.live.target_f > 0.0)
            .then_some(snap.live.target_f);
        let clamp_note = if requested_s != target_s {
            format!(
                " (clamped from {requested_s} s to the {}-{} s device range)",
                dewpoint_voice::DAB_MIN_DURATION_S, dewpoint_voice::DAB_MAX_DURATION_S
            )
        } else {
            String::new()
        };
        match temp {
            Some(t) => format!("Device reports a {target_s} s session at {t:.0} °F{clamp_note}. {suffix}"),
            None => format!("Device reports a {target_s} s session{clamp_note}. {suffix}"),
        }
    }

    /// Voice-requested start through the guarded physical-control path. The core starts
    /// the active profile and applies the temporary session-length override in one scoped command.
    pub(crate) fn start_dab_timed(&mut self, requested_s: u32) -> String {
        if self.timed_dab.is_some() {
            return "A timed dab is already starting.".into();
        }
        let target_s = clamp_dab_duration(requested_s);
        let snap = self.bridge.snapshot();
        let Some(expected) = RenderControl::capture(
            self.bridge.owned_mode(),
            self.live_launch,
            self.bridge.is_closed(),
            &snap,
        ) else {
            let message = if snap.carta.is_some() {
                "Timed dab needs a connected Puffco; CARTA is read-only.".to_string()
            } else if snap.connection.status == dewpoint_core::snapshot::ConnStatus::Connected {
                "Timed dab needs a connected Puffco with verified identity (simulator and demo devices are excluded).".to_string()
            } else {
                "No Puffco connected; timed dab was not started.".to_string()
            };
            self.action_note = Some(message.clone());
            return message;
        };
        let slot = match voice_timed_profile(&snap, target_s) {
            Ok(slot) => slot,
            Err(message) => {
                self.action_note = Some(message.clone());
                return message;
            }
        };
        let Some(device) = PhysicalDeviceScope::from_snapshot(&snap) else {
            return "Timed start requires verified device identity.".into();
        };
        let plan = expected.plan(
            self.bridge.owned_mode(),
            self.live_launch,
            self.bridge.is_closed(),
            &snap,
            now_ms(),
            self.bridge.pending_count() != 0,
            crate::control_intents::ControlAction::StartTimed(target_s),
        );
        match plan {
            Ok((scope, op)) => match self.bridge.dispatch_control_scoped(scope, op) {
                Ok(id) => {
                    self.physical_pending.insert(id);
                    self.timed_dab = Some(TimedDab {
                        target_s,
                        requested_s,
                        device,
                        slot,
                        observed_ms: snap.live.updated_ms,
                        deadline: Instant::now() + Duration::from_secs(20),
                        start_action: Some(id),
                        phase: TimedDabPhase::Starting,
                    });
                    let message = format!(
                        "Starting dab for {target_s} s at the active profile temperature; waiting for the verified core response."
                    );
                    self.action_note = Some(message.clone());
                    self.refresh();
                    message
                }
                Err(e) => {
                    let message = format!("Timed dab was not started: {e}");
                    self.action_note = Some(message.clone());
                    message
                }
            },
            Err(denied) => {
                let message = format!("Timed dab not allowed now: {denied:?}");
                self.action_note = Some(message.clone());
                message
            }
        }
    }

    /// Called when a tracked physical-control action completes. Advances a pending timed dab.
    pub(crate) fn note_physical_result(
        &mut self,
        id: crate::core_bridge::ActionId,
        outcome: &Result<crate::core_bridge::ActionOutcome, String>,
    ) {
        let is_start = match self.timed_dab.as_ref() {
            Some(t) => t.start_action == Some(id),
            None => return,
        };
        if is_start {
            match outcome {
                Ok(crate::core_bridge::ActionOutcome::EngineAccepted) => {
                    if let Some(t) = self.timed_dab.as_mut() {
                        t.start_action = None;
                        t.phase = TimedDabPhase::AwaitSession;
                    }
                    self.action_note = Some("Start accepted; waiting for same-device session telemetry.".into());
                }
                Err(e) => {
                    self.timed_dab = None;
                    self.action_note = Some(format!("Timed dab not started: {e}"));
                }
                Ok(crate::core_bridge::ActionOutcome::PreviewRecorded) => {
                    self.timed_dab = None;
                    self.action_note = Some("Timed dab was not started; preview only.".into());
                }
            }
        }
    }

    /// Observes the accepted start only. Expiry and identity changes retire the request.
    pub(crate) fn step_timed_dab(&mut self) -> bool {
        let timed = match self.timed_dab.as_ref() {
            Some(t) => t,
            None => return false,
        };
        let snap = self.bridge.snapshot();
        if !timed.device.matches_snapshot(&snap) || snap.active_slot != Some(timed.slot) {
            self.timed_dab = None;
            self.action_note = Some("Timed start confirmation retired: device or active profile changed.".into());
            return true;
        }
        if Instant::now() >= timed.deadline {
            self.timed_dab = None;
            self.action_note = Some("Timed start confirmation expired; check device state before retrying.".into());
            return true;
        }
        if timed.phase != TimedDabPhase::AwaitSession
            || snap.live.stale || snap.live.updated_ms <= timed.observed_ms
            || now_ms().checked_sub(snap.live.updated_ms).is_none_or(|age| age > crate::control_intents::MAX_TELEMETRY_AGE_MS)
            || !snap.live.heating || !snap.live.planned_s.is_finite() || snap.live.planned_s <= 0.0 {
            return false;
        }
        let target_s = timed.target_s;
        let requested_s = timed.requested_s;
        self.timed_dab = None;
        self.action_note = Some(if (snap.live.planned_s - f64::from(target_s)).abs() < 0.5 {
            self.timed_dab_note(target_s, requested_s, "Confirmed from device telemetry.")
        } else {
            format!("Device reports a {:.0} s session instead of {target_s} s; check device state.", snap.live.planned_s)
        });
        true
    }
}

fn choice_chip(
    p: Palette,
    key: &'static str,
    title: &str,
    enabled: bool,
    selected: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let fg = if !enabled {
        DIM
    } else if selected {
        p.primary
    } else {
        TEXT
    };
    interactive_feedback(
        el().key(key)
            .role("button")
            .disabled(!enabled)
            .focusable(enabled)
            .aria_disabled(!enabled)
            .h(30.)
            .px(10.)
            .center()
            .radius(8.)
            .fill(ca(if selected { p.primary } else { p.tint }, if selected { 0.20 } else { 0.12 }))
            .border(
                1.,
                ca(
                    if selected { p.primary } else { 0xffffff },
                    if selected { 0.55 } else if enabled { 0.16 } else { 0.07 },
                ),
            )
            .child(label(title, 11.5, 600., fg)),
        p.primary,
        enabled,
    )
    .on_press(move |s: &mut State| on_press(s))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_service_host_candidate::HostError;
    #[test]
    fn voice_timed_start_accepts_in_bounds_duration_for_unique_active_profile() {
        let mut snap = dewpoint_core::snapshot::Snapshot::default();
        assert!(voice_timed_profile(&snap, 120).is_err());
        snap.active_slot = Some(0);
        snap.profiles[0].duration_s = 45.0;
        assert_eq!(voice_timed_profile(&snap, 120), Ok(0));
        assert_eq!(voice_timed_profile(&snap, 45), Ok(0));
        assert!(voice_timed_profile(&snap, 5).is_err());
        assert!(voice_timed_profile(&snap, 300).is_err());
        snap.profiles[0].duration_s = f64::NAN;
        assert!(voice_timed_profile(&snap, 45).is_err());
    }
    #[test]
    fn timed_observer_confirms_planned_duration_from_telemetry() {
        use dewpoint_core::{fields::Family, snapshot::{ConnStatus, DeviceInfo, Snapshot}};
        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.connection.device_id = Some("fixture-link".into());
        snap.device = Some(DeviceInfo { serial: "fixture-serial".into(), family: Family::Peak, is_demo: false, ..Default::default() });
        snap.live.temp_display_epoch = Some(1);
        snap.active_slot = Some(0);
        snap.profiles[0].duration_s = 45.0;
        let identity = PhysicalDeviceScope::from_snapshot(&snap).unwrap();
        snap.live.heating = true;
        let now = now_ms();
        snap.live.updated_ms = now.saturating_sub(10);
        snap.live.planned_s = 120.0;
        snap.live.total_s = 50.0;
        let mut state = crate::State::from_preview_snapshot(snap);
        state.timed_dab = Some(TimedDab { target_s: 120, requested_s: 120, device: identity, slot: 0, observed_ms: now.saturating_sub(20), deadline: Instant::now()+Duration::from_secs(20), start_action: None, phase: TimedDabPhase::AwaitSession });
        assert!(state.step_timed_dab());
        assert!(state.timed_dab.is_none());
        assert!(state.action_note.as_deref().is_some_and(|n| n.contains("Confirmed from device telemetry")));
    }
    #[test]
    fn timed_observer_retires_expired_or_reconnected_requests_without_dispatch() {
        use dewpoint_core::{fields::Family, snapshot::{ConnStatus, DeviceInfo, Snapshot}};
        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.connection.device_id = Some("fixture-link".into());
        snap.device = Some(DeviceInfo { serial: "fixture-serial".into(), family: Family::Peak, is_demo: false, ..Default::default() });
        snap.live.temp_display_epoch = Some(1);
        snap.active_slot = Some(0);
        let identity = PhysicalDeviceScope::from_snapshot(&snap).unwrap();
        let mut state = crate::State::from_preview_snapshot(snap.clone());
        state.timed_dab = Some(TimedDab { target_s: 45, requested_s: 45, device: identity.clone(), slot: 0, observed_ms: 0, deadline: Instant::now(), start_action: None, phase: TimedDabPhase::AwaitSession });
        assert!(state.step_timed_dab());
        assert!(state.timed_dab.is_none());
        assert_eq!(state.bridge.pending_count(), 0);
        snap.live.temp_display_epoch = Some(2);
        let mut reconnected = crate::State::from_preview_snapshot(snap);
        reconnected.timed_dab = Some(TimedDab { target_s: 45, requested_s: 45, device: identity, slot: 0, observed_ms: 0, deadline: Instant::now()+Duration::from_secs(20), start_action: None, phase: TimedDabPhase::AwaitSession });
        assert!(reconnected.step_timed_dab());
        assert!(reconnected.timed_dab.is_none());
        assert_eq!(reconnected.bridge.pending_count(), 0);
    }
    #[test]
    fn service_feedback_does_not_confirm_ok_without_matching_state_or_publication() {
        let mut reply = HostReply {
            status: HostStatus {
                api: Phase::Off,
                voice: Phase::Off,
                voice_status: None,
                voice_prefs: Default::default(),
                closing: false,
                resources_verified_quiescent: true,
            },
            result: Ok(()),
            inputs: None,
            routes: vec![],
            api_publication_errors: vec![],
        };
        assert_eq!(
            service_receipt(&HostRequest::Api(Some(8137)), &reply).state,
            FeedbackState::Unconfirmed
        );
        assert_eq!(
            service_receipt(&HostRequest::Api(None), &reply).state,
            FeedbackState::Confirmed
        );
        assert_eq!(
            service_receipt(&HostRequest::Voice(None), &reply).state,
            FeedbackState::Confirmed
        );
        reply
            .api_publication_errors
            .push("fixture publish failure".into());
        assert_eq!(
            service_receipt(&HostRequest::Api(None), &reply).state,
            FeedbackState::Unconfirmed
        );
        reply.result = Err(HostError::WorkerClosed);
        assert_eq!(
            service_receipt(&HostRequest::Voice(None), &reply).state,
            FeedbackState::Denied
        );
        assert_eq!(action_lane(&HostRequest::Poll), None);
        assert_eq!(
            pending_label(&HostRequest::Mute(false)),
            "Unmuting microphone..."
        );
    }
}
