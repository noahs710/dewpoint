#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod action_receipts;
mod action_feedback;
mod app_sound_events;
mod sound_settings;
mod ai_controls;
mod appearance_controls;
mod background;
mod bound_pages;
mod control_intents;
mod core_bridge;
mod connect_diagnostics;
mod curve_run_confirmation;
mod curve_run_overlay;
mod curve_run_state;
mod curve_text_input_candidate;
mod curve_transfer;
mod curve_view_model;
mod dashboard_view_model;
mod dynamic_island;
mod device_picker_model;
mod display_observer;
mod idle_refresh;
mod engine_session;
mod frontend_wake;
mod glass_surface_candidate;
mod glass_optics;
mod experience;
mod insights;
mod session_replay;
mod settings_nav;
mod optics;
#[cfg(test)]
mod usability_tests;
mod intelligence;
mod monitor;
mod studio;
mod unlockables;
mod challenges;
mod layout_editor;
mod flow;
mod updater;
#[cfg(test)]
mod history_actions;
mod history_backend_adapter;
mod history_export;
mod history_scoped_actions;
mod hud_native;
mod hud_view;
mod lantern_view_model;
mod live_control_state_candidate;
mod live_device_control_candidate;
mod live_device_picker_view;
mod live_service_host_candidate;
mod main_window_spec;
mod native_opacity_candidate;
mod navigation_model;
mod opacity_model;
mod overlays;
mod physical_control_render;
mod profile_text_input_candidate;
mod profile_view_model;
mod read_views;
mod result_overlay_model;
mod rune_gpu_policy;
mod scored_result_fixture;
mod service_controls;
mod service_lifecycle;
mod voice_lighting;
mod voice_settings;
mod settings_view_model;
mod simulator_picker;
mod simulator_picker_view;
mod simulator_state;
mod tray_lifecycle_candidate;
mod text_fields;
mod ui_backend;

mod palette;
use palette::{Palette, THEMES};
use rune::tok::Family;
use rune::{AppSpec, Color, Cx, El, ScrollSpec, Shape, TextStyle, col, el, row, text};

const BUILD_VERSION: &str = match option_env!("DEWPOINT_BUILD_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

const NAV: [(&str, &str, &str); 8] = [
    ("dashboard", "Control Deck", "\u{E628}"),
    ("curves", "Heat Curve Studio", "\u{E156}"),
    ("profiles", "Flash Profiles", "\u{E432}"),
    ("lights", "Mood Lights", "\u{E2DC}"),
    ("history", "Session History", "\u{E1A0}"),
    ("achievements", "Achievements", "\u{E67E}"),
    ("settings", "Settings", "\u{E272}"),
    ("appearance", "Appearance", "\u{E6C8}"),
];
#[derive(Debug)]
struct State {
    experience: experience::Experience,
    page: usize,
    theme: usize,
    glass: glass_surface_candidate::Glass,
    glass_file: Option<std::path::PathBuf>,
    glass_drag_start: Option<(usize, glass_surface_candidate::Glass)>,
    hud_glass: glass_surface_candidate::HudGlass,
    hud_glass_file: Option<std::path::PathBuf>,
    hud_glass_save_failed: bool,
    hud_glass_drag_start: Option<glass_surface_candidate::HudGlass>,
    hud_position_panel: appearance_controls::HudPositionPanel,
    glass_save_failed: bool,
    updater: Option<updater::Updater>,
    windows_startup: Option<Result<dewpoint_rune_preview::windows_startup::Status, String>>,
    ai: Option<ai_controls::AiService>,
    ai_loading: Option<std::sync::mpsc::Receiver<(dewpoint_ai::Status, rune::Waker)>>,
    ai_install_progress: Option<dewpoint_ai::InstallProgress>,
    ai_status: Option<dewpoint_ai::Status>,
    update_handoff: bool,
    bridge: ui_backend::UiBackend,
    live_launch: bool,
    remember_device_prompt: Option<dewpoint_core::engine::PhysicalDeviceScope>,
    remember_flow: device_picker_model::RememberFlow,
    native_alpha_preview: bool,
    setpoint_draft: Option<control_intents::SetpointDraft>,
    physical_pending: std::collections::BTreeSet<core_bridge::ActionId>,
    tray_lifecycle: tray_lifecycle_candidate::TrayLifecycle,
    primary_voice_window: main_window_spec::PrimaryVoiceWindow,
    navigation: navigation_model::Navigation,
    profile_model: profile_view_model::ProfileViewModel,
    profile_text: profile_text_input_candidate::ProfileTextEditor,
    lantern_model: lantern_view_model::LanternViewModel,
    lantern_editor: bound_pages::lantern::StudioEditor,
    curve_model: curve_view_model::CurveViewModel,
    curve_text: curve_text_input_candidate::CurveTextEditor,
    curve_transfer: curve_transfer::CurveTransfer,
    curve_run_confirmation: curve_run_confirmation::CurveRunConfirmation,
    curve_review_last_seconds: Option<u64>,
    curve_scope_pending: Option<core_bridge::ActionId>,
    service_ui: service_controls::ServiceUi,
    history_filter: read_views::SessionFilter,
    achievement_filter: read_views::AchievementFilter,
    achievement_tab: bound_pages::achievements::Tab,
    selected_session: Option<String>,
    selected_session_detail: Option<dewpoint_core::session::SessionRecord>,
    history_actions: history_scoped_actions::ScopedHistoryActions,
    history_pending: Option<(
        core_bridge::ActionId,
        history_scoped_actions::ConfirmationView,
    )>,
    last_snapshot: std::sync::Arc<dewpoint_core::snapshot::Snapshot>,
    display_observer: display_observer::DisplayObserver,
    connect_diagnostics: connect_diagnostics::DiagnosticsHistory,
    opacity_model: opacity_model::OpacityModel,
    hud_lifecycle: hud_native::HudLifecycle,
    /// HUD subtitle: voices heard in the last few seconds, or a short local-AI reply.
    hud_subtitle: hud_native::HudSubtitleState,
    /// Voice-requested timed dab in progress (active profile temperature, overridden length).
    timed_dab: Option<service_controls::TimedDab>,
    last_action: Option<core_bridge::ActionResult>,
    last_device_action: Option<(core_bridge::ActionId, core_bridge::PendingDevice, Option<u64>)>,
    pending_since: Option<f64>,
    action_tracker: action_receipts::ActionTracker,
    last_tracked: Option<action_receipts::Finished>,
    last_tracked_id: Option<core_bridge::ActionId>,
    action_feedback: action_feedback::Feedback,
    app_sound: dewpoint_rune_preview::app_sound::SoundEngine,
    app_sound_seen: app_sound_events::NoticeSound,
    native_sound_available: bool,
    action_note: Option<String>,
    error_popup: Option<ErrorPopup>,
    result_overlay: result_overlay_model::ResultOverlay,
    result_dismiss_pending: Option<(core_bridge::ActionId, String)>,
    unlock_queue: Vec<unlockables::Unlock>,
    unlocks_initialized: bool,
    hud_preview_owned: bool,
    routine_hud_owned: bool,
    profile_draft: unlockables::ProfileDraft,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ErrorPopupKind {
    Device,
    Blocked,
}
impl ErrorPopupKind {
    fn title(self) -> &'static str {
        match self {
            Self::Device => "Device error",
            Self::Blocked => "Action blocked",
        }
    }
    fn accent(self) -> u32 {
        match self {
            Self::Device => 0xff6b7d,
            Self::Blocked => 0xffbd71,
        }
    }
    fn guidance(self) -> &'static str {
        match self {
            Self::Device => "Request incomplete.",
            Self::Blocked => "Request blocked before sending.",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct ErrorPopup {
    kind: ErrorPopupKind,
    message: String,
    guidance: String,
}
fn error_guidance(kind: ErrorPopupKind, message: &str) -> String {
    let issue = message.to_ascii_lowercase();
    if kind != ErrorPopupKind::Device {
        return kind.guidance().into();
    }
    let steps: &[(&[&str], &str)] = &[
        (&["chamber", "atomizer", "contacts"], "Let the device cool completely. Check the chamber is seated and contacts are clean and dry. If the fault returns, stop use and follow the manufacturer's guide."),
        (&["battery", "charge", "low power"], "Connect a compatible charger while the device is cool. Wait for a fresh battery reading before retrying, and skip heating while charging if the device is warm."),
        (&["overheat", "too hot", "temperature", "thermal", "580", "hot"], "Stop heating and let the device cool in open air. Do not bypass the temperature limit. Retry only after a fresh reading is in range."),
        (&["stale", "disconnect", "connection", "bluetooth", "timeout", "link"], "Keep the device nearby and close other Bluetooth apps. If readings don’t resume, reconnect."),
        (&["firmware", "update"], "Keep the device connected and powered while retrying. If it fails again, restart Dewpoint and the device before changing firmware."),
        (&["profile", "curve", "boost", "duration", "bounds", "guard"], "Review the active profile and requested settings. Correct the highlighted value, wait for a fresh reading, then try again."),
    ];
    if let Some((_, help)) = steps.iter().find(|(keys, _)| keys.iter().any(|key| issue.contains(key))) {
        return (*help).into();
    }
    kind.guidance().into()
}
impl Default for State {
    fn default() -> Self {
        Self::from_preview_snapshot(dewpoint_core::snapshot::Snapshot::default())
    }
}
impl State {
    fn from_preview_snapshot(snapshot: dewpoint_core::snapshot::Snapshot) -> Self {
        // No store/client/runtime creation: supplied snapshot is an explicit inert fixture.
        let bridge = ui_backend::UiBackend::preview_with_snapshot(snapshot);
        Self::from_backend(bridge)
    }
    fn from_owned_session(
        session: engine_session::EngineSession,
    ) -> (Self, ui_backend::SessionOwner) {
        let (backend, owner) = ui_backend::UiBackend::owned(session);
        (Self::from_backend(backend), owner)
    }
    fn from_backend(bridge: ui_backend::UiBackend) -> Self {
        let snapshot = bridge.snapshot();
        let mut profile_model = profile_view_model::ProfileViewModel::default();
        profile_model.sync(&snapshot);
        let mut profile_text = profile_text_input_candidate::ProfileTextEditor::default();
        profile_text.sync(&profile_model, &snapshot);
        let mut curve_model = curve_view_model::CurveViewModel::default();
        curve_model.sync(&snapshot);
        let lantern_model = lantern_view_model::LanternViewModel::new(&snapshot);
        Self {
            page: 7,
            glass: glass_surface_candidate::Glass::DEFAULT,
            glass_drag_start: None,
            glass_file: None,
            hud_glass: glass_surface_candidate::HudGlass::DEFAULT,
            hud_glass_file: None,
            hud_glass_save_failed: false,
            hud_glass_drag_start: None,
            hud_position_panel:Default::default(),
            glass_save_failed: false,
            updater: None,
            windows_startup: None,
            ai: None,
            ai_loading: None,
            ai_install_progress: None,
            ai_status: None,
            update_handoff: false,
            theme: THEMES
                .iter()
                .position(|p| p.id == snapshot.settings.theme)
                .unwrap_or(0),
            bridge,
            live_launch: false,
            remember_device_prompt: None,
            remember_flow: Default::default(),
            native_alpha_preview: false,
            setpoint_draft: None,
            physical_pending: Default::default(),
            tray_lifecycle: tray_lifecycle_candidate::TrayLifecycle::default(),
            primary_voice_window:main_window_spec::PrimaryVoiceWindow::default(),
            navigation: navigation_model::Navigation {
                page: 7,
                ..Default::default()
            },
            profile_model,
            profile_text,
            lantern_model,
            lantern_editor: Default::default(),
            curve_model,
            curve_text: Default::default(),
            curve_transfer: Default::default(),
            curve_run_confirmation: Default::default(),
            curve_review_last_seconds: None,
            curve_scope_pending: None,
            service_ui: Default::default(),
            history_filter: Default::default(),
            achievement_filter: Default::default(),
            achievement_tab: bound_pages::achievements::Tab::Badges,
            selected_session: None,
            selected_session_detail: None,
            history_actions: Default::default(),
            history_pending: None,
            last_snapshot: snapshot.clone(),
            display_observer: Default::default(),
            connect_diagnostics: Default::default(),
            opacity_model: opacity_model::OpacityModel::new(&snapshot.settings),
            hud_lifecycle: Default::default(),
            hud_subtitle: Default::default(),
            timed_dab: None,
            last_action: None,
            last_device_action: None,
            pending_since: None,
            action_tracker: Default::default(),
            last_tracked: None,
            last_tracked_id: None,
            action_feedback: Default::default(),
            app_sound: Default::default(),
            app_sound_seen: Default::default(),
            native_sound_available: false,
            action_note: None,
            error_popup: None,
            experience: Default::default(),
            result_overlay: Default::default(),
            result_dismiss_pending: None,
            unlock_queue: Vec::new(),
            unlocks_initialized: false,
            hud_preview_owned: false,
            routine_hud_owned: false,
            profile_draft: unlockables::ProfileDraft::read(&experience::Experience::default()),
        }
    }
}
impl State {
    pub(crate) fn sound_preview_available(&self)->bool { self.native_sound_available }
    // Only explicitly interactive native launch paths admit audio, never a
    // headless fixture or scripted preview. Preview may explicitly audition,
    // but automatic cues belong to the live app.
    pub(crate) fn preview_sound(&mut self,cue:dewpoint_rune_preview::app_sound::Cue) {
        let prefs=self.experience.sound_prefs();
        if self.native_sound_available {
            self.app_sound.play(cue,prefs.enabled,prefs.volume);
        }
    }
    pub(crate) fn reconfigure_sound(&mut self) { self.app_sound.cancel(); }
    fn play_app_sound(&mut self,cue:dewpoint_rune_preview::app_sound::Cue) {
        use dewpoint_rune_preview::app_sound::Cue;
        if !self.live_launch || !self.native_sound_available || self.bridge.is_closed() { return; }
        let prefs=self.experience.sound_prefs();
        let allowed=match cue {
            Cue::Saved=>prefs.success,
            Cue::Connected|Cue::Disconnected=>prefs.connection,
            Cue::Warning=>prefs.warnings,
        };
        if allowed {self.app_sound.play(cue,prefs.enabled,prefs.volume);}
    }
    fn submit_preview_or_attached(
        &mut self,
        op: dewpoint_core::engine::Op,
    ) -> Result<core_bridge::ActionId, ui_backend::UiDispatchError> {
        let id = self.bridge.dispatch(op)?;
        self.action_note = None;
        self.last_tracked = None;
        self.refresh();
        Ok(id)
    }
    fn show_error_popup(&mut self, kind: ErrorPopupKind, message: impl Into<String>) {
        let message = message.into();
        let message = message.trim();
        if message.is_empty() {
            return;
        }
        self.action_feedback.dismiss();
        let guidance = error_guidance(kind, message);
        let popup=ErrorPopup { kind, message: message.to_owned(), guidance };
        if self.error_popup.as_ref()!=Some(&popup) {
            self.play_app_sound(dewpoint_rune_preview::app_sound::Cue::Warning);
        }
        self.error_popup = Some(popup);
    }
    fn show_device_error(&mut self, message: impl Into<String>) {
        let mut message=message.into();
        if message.to_ascii_lowercase().contains("chamber") {
            message.push_str(" Let the device cool completely. Check that the chamber is seated and the contacts are clean and dry. If the fault persists, stop use and check the manufacturer's guidance.");
        }
        let issue = message.to_ascii_lowercase();
        if issue.contains("battery") {
            message.push_str(" Check charge level. Let the device cool before charging and wait for a fresh reading.");
        } else if issue.contains("stale") || issue.contains("disconnect") {
            message.push_str(" Keep the device nearby. Close other Bluetooth controllers and wait for fresh readings before retrying.");
        } else if issue.contains("overheat") || issue.contains("too hot") {
            message.push_str(" Stop use and let the device cool completely. Follow the manufacturer’s safety instructions.");
        }
        self.show_error_popup(ErrorPopupKind::Device, message);
    }
    fn show_action_blocked(&mut self, message: impl Into<String>) {
        self.show_error_popup(ErrorPopupKind::Blocked, message);
    }
    fn show_control_denied(&mut self, denied: &crate::control_intents::Denied) {
        if matches!(denied, crate::control_intents::Denied::Unchanged) {
            return;
        }
        if denied.device_issue() {
            self.show_device_error(denied.reason());
        } else {
            self.show_action_blocked(denied.reason());
        }
    }
    fn dismiss_error_popup(&mut self) {
        self.error_popup = None;
        self.action_feedback.dismiss();
    }
    fn can_curve_persist(&self) -> bool {
        // Save/Delete are local Store operations, not physical-device commands.
        !self.bridge.is_closed()
            && match self.bridge.owned_mode() {
                Some(engine_session::SessionMode::SimulatorOnly) => true,
                Some(engine_session::SessionMode::CallerOwnedStore) => self.live_launch,
                None => false,
            }
    }
    fn request_curve_persistence(&mut self, save: bool) {
        if !self.can_curve_persist() || self.bridge.pending_count() != 0 {
            return;
        }
        if save && !self.curve_text.permit_save(&self.curve_model) {
            self.action_note = Some("Curve text or draft has not passed validation.".into());
            return;
        }
        let snap = self.bridge.snapshot();
        let request = if save {
            self.curve_model.request_save(&snap)
        } else {
            self.curve_model.request_delete(&snap)
        };
        let (token, op) = match request {
            Ok(req) => req,
            Err(e) => {
                self.action_note = Some(format!("Curve operation unavailable: {e:?}"));
                return;
            }
        };
        let id = match self.bridge.dispatch(op.clone()) {
            Ok(id) => id,
            Err(e) => {
                let _ = self.curve_model.finish(token, Err(e.to_string()), &snap);
                self.action_note = Some(e.to_string());
                return;
            }
        };
        if let Err(e) = self.action_tracker.curve(id, token, &op) {
            // The admitted operation may still complete, but never claim success without tracking.
            let _ = self.curve_model.finish(
                token,
                Err(format!("Untracked curve action: {e:?}")),
                &snap,
            );
            self.action_note =
                Some("Curve operation admitted but receipt tracking failed; verify state.".into());
            return;
        }
        self.action_note = None;
        self.last_tracked = None;
        self.last_action = None;
        self.refresh();
    }
    fn result_choose(&mut self, id: &str, choice: result_overlay_model::ResultChoice) {
        let current = self.bridge.snapshot();
        let previous = self.result_overlay.clone();
        let attached = self.bridge.mode() == core_bridge::BridgeMode::Attached;
        let Some(intent) = self.result_overlay.choose(&current, id, choice, attached) else {
            return;
        };
        if let Some(op) = intent.operation {
            match self.bridge.dispatch(op) {
                Ok(action) => {
                    self.result_dismiss_pending = Some((action, id.to_owned()));
                    self.last_action = None;
                    self.last_tracked = None;
                    self.action_note = None;
                    self.refresh();
                }
                Err(e) => {
                    self.result_overlay = previous;
                    self.action_note = Some(format!("Result dismissal not admitted: {e}"));
                    return;
                }
            }
        }
        if let Some(page) = intent.page {
            self.page(page);
        }
    }
    fn request_live_device(&mut self, choice: device_picker_model::DeviceChoice) {
        use device_picker_model::DeviceChoice;
        if !self.live_launch
            || !matches!(&choice, DeviceChoice::Scan | DeviceChoice::Connect { .. })
        {
            self.action_note =
                Some("Live existing-device controls require serialized identity admission.".into());
            return;
        }
        let snapshot = self.bridge.snapshot();
        let connect_id = match &choice {
            DeviceChoice::Connect { scanned_id } => Some(scanned_id.clone()),
            _ => None,
        };
        match device_picker_model::intent(
            self.bridge.owned_mode(),
            &snapshot,
            self.bridge.pending_count(),
            choice,
        ) {
            Ok(op) => {
                match self.bridge.dispatch(op) {
                    Ok(action) => {
                        if let Some(id) = connect_id.as_deref() {
                            self.remember_flow.begin_connect(id, action);
                        } else {
                            self.remember_flow.clear_prechoice();
                        }
                        self.action_note = None;
                        self.last_tracked = None;
                        self.refresh();
                    }
                    Err(e) => {
                        self.remember_flow.clear_prechoice();
                        self.action_note = Some(format!("Device action not admitted: {e}"));
                    }
                }
            }
            Err(e) => {
                self.remember_flow.clear_prechoice();
                self.action_note = Some(format!("Device action unavailable: {e:?}"));
            }
        }
    }
    fn request_live_device_scoped(
        &mut self,
        expected: &dewpoint_core::engine::PhysicalDeviceScope,
        choice: device_picker_model::DeviceChoice,
    ) {
        if !self.live_launch || self.bridge.is_closed() {
            return;
        }
        let snapshot = self.bridge.snapshot();
        match device_picker_model::recheck_current_device(
            expected,
            self.bridge.owned_mode(),
            &snapshot,
            self.bridge.pending_count(),
            choice,
        ) {
            Ok(op) => match self.bridge.dispatch_scoped(expected.clone(), op) {
                Ok(_) => {
                    self.action_note = None;
                    self.last_action = None;
                    self.last_tracked = None;
                    self.refresh();
                }
                Err(e) => self.action_note = Some(format!("Device action not admitted: {e}")),
            },
            Err(e) => self.action_note = Some(format!("Current device scope changed: {e:?}")),
        }
    }
    pub(crate) fn render_physical_control(
        &self,
        snapshot: &dewpoint_core::snapshot::Snapshot,
    ) -> Option<physical_control_render::RenderControl> {
        physical_control_render::RenderControl::capture(
            self.bridge.owned_mode(),
            self.live_launch,
            self.bridge.is_closed(),
            snapshot,
        )
    }
    pub(crate) fn request_physical_control(
        &mut self,
        expected: physical_control_render::RenderControl,
        intent: control_intents::ControlAction,
    ) {
        self.cancel_pending_voice_start("A manual physical control was selected.");
        let snapshot = self.bridge.snapshot();
        let result = expected.plan(
            self.bridge.owned_mode(),
            self.live_launch,
            self.bridge.is_closed(),
            &snapshot,
            physical_control_render::now_ms(),
            self.bridge.pending_count() != 0,
            intent,
        );
        match result {
            Ok((scope, op)) => match self.bridge.dispatch_control_scoped(scope, op) {
                Ok(id) => {
                    self.physical_pending.insert(id);
                    self.action_note = None;
                    self.last_action = None;
                    self.setpoint_draft = None;
                    self.refresh();
                }
                Err(e) => {
                    let message = e.to_string();
                    self.action_note = Some(message.clone());
                    self.show_action_blocked(message);
                }
            },
            Err(e) => {
                self.action_note = Some(e.reason());
                self.show_control_denied(&e);
            }
        }
    }
    pub(crate) fn edit_physical_target(
        &mut self,
        expected: physical_control_render::RenderControl,
        edit: physical_control_render::TargetEdit,
    ) {
        self.cancel_pending_voice_start("A manual target edit was selected.");
        let snap = self.bridge.snapshot();
        match expected.edit_target(
            self.bridge.owned_mode(),
            self.live_launch,
            self.bridge.is_closed(),
            &snap,
            physical_control_render::now_ms(),
            self.bridge.pending_count() != 0,
            self.setpoint_draft.as_ref(),
            edit,
        ) {
            Ok(d) => {
                self.setpoint_draft = Some(d);
                self.action_note = None;
            }
            Err(e) => {
                self.setpoint_draft = None;
                self.action_note = Some(e.reason());
            }
        }
    }
    fn select_theme(&mut self, theme: usize) {
        let Some(p) = THEMES.get(theme) else {
            return;
        };
        if self.bridge.mode() == core_bridge::BridgeMode::Preview {
            self.theme = theme;
            return;
        }
        let snap = self.bridge.snapshot();
        let ids = THEMES.map(|t| t.id);
        if let Some(op) =
            settings_view_model::SettingsView::from_snapshot(&snap).set_theme(p.id, &ids)
        {
            if let Err(e) = self.submit_preview_or_attached(op) {
                self.action_note = Some(e.to_string());
            }
        }
    }
    fn request_opacity(&mut self, window: bool, value: f32) {
        if self.bridge.owned_mode().is_none() {
            return;
        }
        let snapshot = self.bridge.snapshot();
        if let Some(op) =
            settings_view_model::SettingsView::from_snapshot(&snapshot).set_opacity(window, value)
        {
            if let Err(e) = self.submit_preview_or_attached(op) {
                self.action_note = Some(format!("Opacity setting not admitted: {e}"));
            }
        }
    }
    pub(crate) fn voice_surface_visible(&self)->bool {
        self.live_launch && (self.primary_voice_window.visible() || self.hud_lifecycle.voice_surface_visible())
    }
    pub(crate) fn voice_primary_focused(&self)->bool {
        self.live_launch && self.primary_voice_window.focused()
    }
    pub(crate) fn voice_open_primary(&self)->bool {
        self.live_launch && !self.tray_lifecycle.quitting() && self.primary_voice_window.request_open()
    }
    fn toggle_hud(&mut self, tx: &mut rune::Tx) {
        // An explicit open or close transfers ownership to the user.
        self.routine_hud_owned = false;
        if self.action_note.as_ref().is_some_and(|note| note.starts_with("HUD could not open:")) {
            self.action_note = None;
        }
        if self.hud_lifecycle.wants_open() {
            self.hud_preview_owned = false;
        }
        self.hud_lifecycle.toggle::<State>(tx, hud_window_view);
        self.navigation.hud_open = self.hud_lifecycle.wants_open();
    }
    /// While HUD appearance settings are being tweaked, make sure the HUD is
    /// visible as a live preview (opened by us, so manual closes stay manual).
    pub(crate) fn hud_edit_preview(&mut self, tx: &mut rune::Tx) {
        if !self.hud_lifecycle.wants_open() {
            self.hud_preview_owned = true;
            self.toggle_hud(tx);
            self.hud_preview_owned = self.hud_lifecycle.wants_open();
        }
    }
    fn evaluate_popups(&mut self) -> bool {
        let snap = self.bridge.snapshot();
        let previous_unlock_count = self.unlock_queue.len();
        let fresh = crate::unlockables::evaluate(self, &snap);
        if self.unlocks_initialized {
            if snap.settings.notify_unlocks {self.unlock_queue.extend(fresh);}
        } else {
            self.unlocks_initialized = !snap.achievements.is_empty() || !fresh.is_empty();
        }
        let mut opened = self.navigation.overlay == navigation_model::Overlay::Unlock && self.unlock_queue.len() != previous_unlock_count;
        if self.navigation.overlay == navigation_model::Overlay::None
            && !self.action_feedback.checking_session() && self.experience.layout.is_none()
            && self.error_popup.is_none() && self.result_overlay.visible(&snap).is_none() {
            if !self.unlock_queue.is_empty() {
                self.navigation.open(navigation_model::Overlay::Unlock);
                opened = true;
            } else if crate::flow::cleaning_popup_due(&snap, &self.experience) {
                self.navigation.open(navigation_model::Overlay::Cleaning);
                opened = true;
            }
        }
        opened
    }
    pub(crate) fn start_updater(&mut self, waker: rune::Waker) {
        if self.live_launch && cfg!(windows) {
            self.updater = updater::start(waker);
        }
    }
    pub(crate) fn start_ai(&mut self, waker: rune::Waker) {
        if self.live_launch && cfg!(windows) {
            let (send, receive) = std::sync::mpsc::channel();
            let wake = waker.clone();
            let fallback = waker.clone();
            if std::thread::Builder::new().name("component-inventory".into()).spawn(move || {
                let _ = send.send((dewpoint_ai::status(), waker));
                wake();
            }).is_ok() {
                self.ai_loading = Some(receive);
            } else {
                self.ai = Some(ai_controls::AiService::new(dewpoint_ai::status(), Some(fallback)));
            }
        }
    }
    pub(crate) fn request_ai_cancel(&mut self) {
        if self.voice_auto_setup_pending() { self.cancel_default_voice_setup(); return; }
        if let Some(ai) = &mut self.ai { ai.cancel_install(); }
    }
    pub(crate) fn request_ai_uninstall(&mut self) {
        if self.local_whisper_voice_owned() { return; }
        if let Some(ai) = &mut self.ai { ai.request_uninstall(); }
    }
    pub(crate) fn toggle_ai_enabled(&mut self) {
        if self.local_whisper_voice_owned() { return; }
        if let Some(ai) = &mut self.ai { ai.toggle_enabled(); }
    }
    pub(crate) fn ai_service(&mut self) -> Option<&mut ai_controls::AiService> {
        if self.local_whisper_voice_owned() { return None; }
        self.ai.as_mut()
    }
    pub(crate) fn request_update_check(&mut self) {
        if let Some(updater) = &mut self.updater {
            updater.service.check();
        }
    }
    fn update_local_work_pending(&self) -> bool {
        !self.physical_pending.is_empty()
            || self.service_ui.control_pending()
            || self.experience.backups.busy()
            || self.experience.card_export.is_some()
            || self.ai_loading.is_some()
            || self.ai.as_ref().is_some_and(ai_controls::AiService::busy)
            || self.voice_auto_setup_pending()
    }
    pub(crate) fn request_update_install(&mut self) {
        let pending = self.update_local_work_pending();
        if let Some(updater) = &mut self.updater {
            if let Err(reason) = updater.request_install(&self.bridge, pending) {
                self.action_note = Some(reason);
            }
        }
    }
    fn refresh(&mut self) -> bool {
        let update_changed = if self.updater.is_some() {
            let pending = self.update_local_work_pending();
            let outcome = self.updater.as_mut().unwrap().poll_update(&mut self.bridge, pending);
            self.update_handoff |= outcome.quit;
            if self.bridge.is_closed() {
                // The update owner has been consumed. Do not allow new local
                // capture, backup or live controls while the helper is pending.
                self.live_launch = false;
            }
            if let Some(note) = outcome.note {
                self.action_note = Some(note);
            }
            outcome.changed
        } else { false };
        if let Some(receive) = &self.ai_loading {
            match receive.try_recv() {
                Ok((status, wake)) => {
                    self.ai_loading = None;
                    self.ai = Some(ai_controls::AiService::new(status, Some(wake)));
                    self.ai_status = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.ai_loading = None;
                    self.action_note = Some("Could not read local component status.".into());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let ai_ready = self.ai.is_some() && self.ai_status.is_none();
        let (ai_changed,ai_caption)=if let Some(ai)=&mut self.ai {
            if (self.page!=6 && !self.experience.ptt) || !self.live_launch || self.bridge.is_closed() {
                ai.cancel_recording();
                ai.discard_hud_caption();
            }
            let changed=ai.poll();
            if !ai.capture_pending(){self.experience.ptt=false;}
            if changed || self.ai_status.is_none() {
                self.ai_install_progress=ai.install_progress();
                self.ai_status=Some(ai.status());
            }
            (changed,ai.take_hud_caption())
        } else { (false,None) };
        let ai_caption_changed=ai_caption.is_some();
        if let Some(event)=ai_caption { self.apply_ai_hud_caption(event); }
        let service_changed = self.poll_service_receipt();
        let evidence = self.bridge.poll_evidence();
        let next = self.bridge.snapshot();
        self.connect_diagnostics.observe(&next, self.live_launch && self.bridge.owned_mode() == Some(engine_session::SessionMode::CallerOwnedStore) && !self.bridge.is_closed());
        let picker_was_open = self.navigation.overlay == navigation_model::Overlay::DevicePicker;
        let old_connected = self.last_snapshot.connection.status
            == dewpoint_core::snapshot::ConnStatus::Connected;
        let old_hud = self.hud_lifecycle.phase();
        self.hud_lifecycle.reconcile();
        let report_hud_failure = self.hud_lifecycle.phase() == hud_native::HudPhase::Failed
            && self.action_note.is_none();
        if report_hud_failure {
            self.action_note = Some(format!(
                "HUD could not open: {}",
                self.hud_lifecycle.failure().unwrap_or("Native window creation failed")
            ));
        }
        self.navigation.hud_open = self.hud_lifecycle.wants_open();
        let previous_display = self.display_observer.current();
        let display_changed = self.display_observer.update(
            &next,
            &self.bridge.temperature_display(),
            std::time::Instant::now(),
        );
        let hidden_idle_temperature = self.page != 0 && !self.hud_lifecycle.wants_open()
            && next.live.state == dewpoint_core::fields::OpState::Idle && next.curve_run.is_none()
            && previous_display.zip(self.display_observer.current()).is_some_and(|(old, new)|
                old.epoch == new.epoch && old.state == new.state && new.state == next.live.state);
        let mut changed = update_changed || ai_ready || ai_changed || ai_caption_changed || service_changed
            || (display_changed && !hidden_idle_temperature)
            || old_hud != self.hud_lifecycle.phase()
            || report_hud_failure;
        for item in evidence {
            self.connect_diagnostics.observe_command_ack(&item, &next, self.live_launch && self.bridge.owned_mode() == Some(engine_session::SessionMode::CallerOwnedStore) && !self.bridge.is_closed());
            self.remember_flow.finish(&item, &next);
            let result = self.action_tracker.finish(
                &item.result,
                item.snapshot_after_ack.as_deref(),
                &next,
                &mut self.profile_model,
                &mut self.curve_model,
            );
            if result != action_receipts::Finished::Ignored {
                if matches!(result, action_receipts::Finished::Curve(_)) {
                    self.curve_text.sync(&self.curve_model);
                }
                if matches!(result, action_receipts::Finished::Profile(_)) {
                    self.profile_text.sync(&self.profile_model, &next);
                }
                self.last_tracked = Some(result);
                self.last_tracked_id = Some(item.result.id);
            }
            if self
                .result_dismiss_pending
                .as_ref()
                .is_some_and(|(id, _)| *id == item.result.id)
            {
                let (_, record) = self.result_dismiss_pending.take().unwrap();
                if item.result.outcome.is_err()
                    && next.last_result.as_ref().is_some_and(|r| r.id == record)
                {
                    self.result_overlay = Default::default();
                }
            }
            if let Some(id) = self.curve_transfer.finish(&item, &next) {
                self.curve_model.sync(&next);
                let _ = self.curve_model.select(&next, &id);
                if self.navigation.overlay == navigation_model::Overlay::CurveImport {
                    self.navigation.open(navigation_model::Overlay::None);
                }
            }
            if self
                .history_pending
                .as_ref()
                .is_some_and(|(id, _)| *id == item.result.id)
            {
                self.experience.lab = Default::default();
                let (_, confirmation) = self.history_pending.take().unwrap();
                self.action_note = Some(match &item.result.outcome {
                    Ok(core_bridge::ActionOutcome::EngineAccepted) => {
                        let verified = item.snapshot_after_ack.as_deref().is_some_and(|post| {
                            match &confirmation {
                                history_scoped_actions::ConfirmationView::Record { id, .. } => {
                                    !post.sessions.iter().any(|r| &r.id == id)
                                }
                                history_scoped_actions::ConfirmationView::Clear { .. } => {
                                    post.sessions.is_empty() && post.stats.total_sessions == 0
                                }
                            }
                        });
                        if verified {
                            "Scoped history change confirmed.".into()
                        } else {
                            "History change accepted; current readback differs or is incomplete."
                                .into()
                        }
                    }
                    Err(e) => format!("History not changed: {e}"),
                    _ => "No history change was confirmed.".into(),
                });
                if self
                    .selected_session
                    .as_ref()
                    .is_some_and(|id| !next.sessions.iter().any(|r| &r.id == id))
                {
                    self.selected_session = None;
                    self.selected_session_detail = None;
                }
            }
            if self.physical_pending.remove(&item.result.id) {
                if let Err(error) = &item.result.outcome {
                    self.show_device_error(error.clone());
                }
                self.action_note = None;
                // Voice timed start: observe only the accepted start against the same device.
                self.note_physical_result(item.result.id, &item.result.outcome);
            }
            if let Some(note) = self
                .lantern_editor
                .finish(&item, &next, &mut self.lantern_model)
            {
                self.action_note = Some(note);
            }
            self.curve_scope_receipt(&item);
            self.finish_service_preference(&item, &next);
            if matches!(item.result.outcome, Ok(core_bridge::ActionOutcome::EngineAccepted)) {
                if let Some(observation) = item.session_observation {
                    self.action_feedback.accepted_session(item.result.id, observation);
                }
            }
            self.last_device_action = item.device_action.map(|(action, _)|
                (item.result.id, action, action_feedback::selected_slot_epoch(&item, &next)));
            self.last_action = Some(item.result);
            changed = true;
        }
        if let Some((scope, enabled)) = self.remember_flow.ready(self.bridge.owned_mode(), &next, self.bridge.pending_count()) {
            self.submit_remember(scope, enabled);
            changed = true;
        }
        let prompt = if self.live_launch
            && self.bridge.pending_count() == 0
            && !self.remember_flow.holds_prompt(&next)
            && crate::device_picker_model::remember_prompt_condition(&next)
        { dewpoint_core::engine::PhysicalDeviceScope::from_snapshot(&next) } else { None };
        changed |= prompt != self.remember_device_prompt;
        self.remember_device_prompt = prompt;
        if !std::sync::Arc::ptr_eq(&self.last_snapshot, &next) {
            self.profile_model.sync(&next);
            self.profile_text.sync(&self.profile_model, &next);
            if self.setpoint_draft.as_ref().is_some_and(|draft|
                !draft.matches_snapshot(control_intents::ControlMode::CallerOwnedStore, &next))
            {
                self.setpoint_draft = None;
            }
            if self.bridge.mode() == core_bridge::BridgeMode::Attached {
                self.theme = THEMES
                    .iter()
                    .position(|p| p.id == next.settings.theme)
                    .unwrap_or(0);
            }
            self.lantern_model.sync(&next);
            self.curve_model.sync(&next);
            self.result_overlay.synchronize(&next);
            self.opacity_model.sync(&next.settings);
            if picker_was_open
                && !old_connected
                && next.connection.status == dewpoint_core::snapshot::ConnStatus::Connected
            {
                self.navigation.open(navigation_model::Overlay::None);
            }
            if let Some(cue)=app_sound_events::connection(&self.last_snapshot,&next) {
                self.play_app_sound(cue);
            }
            changed |= !self.idle_reading_only(&next);
            self.last_snapshot = next;
        }
        changed
    }

    fn poll_action_feedback(&mut self, now: f64, tx: &mut rune::Tx) -> bool {
        let pending_live = self.bridge.pending_count() != 0 || self.service_ui.control_pending();
        if pending_live {
            self.pending_since.get_or_insert(now);
        } else {
            self.pending_since = None;
        }
        let device = self.bridge.pending_device();
        let pending_visible = pending_live && (device.is_some() || self.pending_since.is_some_and(|started| now - started >= 0.45));
        let pending = if pending_visible {
            self.bridge.pending_count().max(usize::from(self.service_ui.control_pending()))
        } else {
            0
        };
        let service_pending = pending_visible && device.is_none() && self.service_ui.control_pending();
        let tracked = self.last_action.as_ref()
            .filter(|r| self.last_tracked_id == Some(r.id))
            .and(self.last_tracked.as_ref());
        let completed_device = self.last_device_action.and_then(|(id, action, verified_epoch)|
            self.last_action.as_ref().filter(|receipt| receipt.id == id).map(|_| {
                // This is an already-verified historical receipt, not a claim
                // about the presently selected slot. Later device activity
                // must not mutate or revive the previous toast.
                let verified_selection = matches!(action, core_bridge::PendingDevice::SelectSlot(_))
                    && verified_epoch.is_some();
                action_feedback::DeviceReceipt { command: action, verified_selection }
            }));
        let mut next = action_feedback::candidate_for_device(
            pending, service_pending,
            self.last_action.as_ref(), tracked, self.action_note.as_deref(), completed_device,
        );
        if pending_visible {
            if let Some((id, action)) = device {
                if let Some(notice) = next.as_mut().filter(|n| n.kind == action_feedback::Kind::Pending) {
                    notice.message = action.caption();
                    notice.receipt = Some(id);
                }
            }
        }
        self.action_feedback.session_progress(&mut next, &self.last_snapshot, &self.bridge.temperature_display(), now, tx);
        if let Some(cue)=self.app_sound_seen.observe(next.as_ref()) {
            if self.error_popup.is_none(){self.play_app_sound(cue);}
        }
        let (changed, wake) = self.action_feedback.observe_with_duration(next, now, self.experience.active_toast_options().duration);
        if let Some(delay) = wake { tx.wake_after(delay); }
        else if pending_live && !pending_visible { tx.wake_after(std::time::Duration::from_millis(150)); }
        self.evaluate_popups() || changed
    }
    fn page(&mut self, i: usize) {
        self.experience.sample.pause();
        self.cancel_pending_voice_start("The current page changed.");
        if i!=6 {
            if let Some(ai)=&mut self.ai { ai.cancel_recording(); ai.discard_hud_caption(); }
            self.clear_ai_reply();
        }
        self.curve_run_confirmation.dismiss();
        self.curve_review_last_seconds = None;
        self.history_actions.cancel();
        if self.page != i {
            self.remember_hands_free_location();
        }
        self.page = i;
        if i==5{self.achievement_tab=bound_pages::achievements::Tab::Badges;}
        self.navigation.page = i;
        self.overlay(navigation_model::Overlay::None);
        if i == 6 && self.live_launch && cfg!(windows) { self.refresh_windows_startup(); }
    }
    fn refresh_windows_startup(&mut self) {
        if !self.live_launch || !cfg!(windows) { return; }
        self.windows_startup = Some(std::env::current_exe().and_then(|path| dewpoint_rune_preview::windows_startup::status(&path)).map_err(|e| format!("Could not check Windows startup: {e}")));
    }
    fn set_windows_startup(&mut self, enabled: bool) {
        if !self.live_launch || !cfg!(windows) { return; }
        self.windows_startup = Some(std::env::current_exe().and_then(|path| dewpoint_rune_preview::windows_startup::set(&path, enabled)).map_err(|e| format!("Could not change Windows startup: {e}")));
    }
    fn remember_device_choice(&mut self, expected: &dewpoint_core::engine::PhysicalDeviceScope, enabled: bool) {
        if self.remember_device_prompt.as_ref() == Some(expected) {
            let snap = self.bridge.snapshot();
            // Not now is honored locally against the exact rendered identity,
            // even if the connection disappears before the scoped disk save.
            // Never treat this as permission to touch a new connection.
            let declined = !enabled && (
                self.remember_flow.record_decline(expected, &self.last_snapshot)
                || self.remember_flow.record_decline(expected, &snap)
            );
            if declined { self.remember_device_prompt = None; }
            let Some(id) = snap.connection.device_id.clone() else {
                if declined {
                    self.action_note = Some("Not now honored for this run. The device disconnected before the preference could be saved.".into());
                }
                return;
            };
            let choice = crate::device_picker_model::DeviceChoice::Remember {
                current_id: id,
                enabled,
            };
            match crate::device_picker_model::recheck_current_device(
                expected, self.bridge.owned_mode(), &snap, self.bridge.pending_count(), choice)
            {
                Ok(_) => self.submit_remember(expected.clone(), enabled),
                Err(e) => self.action_note = Some(if declined {
                    format!("Not now honored for this run; preference not saved: {e:?}")
                } else {
                    format!("Remember decision not applied: {e:?}")
                }),
            }
        }
    }
    fn submit_remember(&mut self, scope: dewpoint_core::engine::PhysicalDeviceScope, enabled: bool) {
        if !self.live_launch || self.bridge.is_closed() { return; }
        match self.bridge.dispatch_scoped(scope.clone(), dewpoint_core::engine::Op::RememberDevice(enabled)) {
            Ok(action) => {
                self.remember_flow.begin_write(action, scope);
                self.remember_device_prompt = None;
                self.action_note = None;
                self.last_tracked = None;
            }
            Err(e) => {
                self.remember_flow.clear_pending();
                self.action_note = Some(if !enabled && self.remember_flow.holds_prompt(&self.bridge.snapshot()) {
                    format!("Not now honored for this run; preference not saved: {e}")
                } else {
                    format!("Remember decision not applied: {e}")
                });
            }
        }
    }
    fn overlay(&mut self, overlay: navigation_model::Overlay) {
        if self.navigation.overlay == navigation_model::Overlay::Unlock && overlay == navigation_model::Overlay::None && !self.unlock_queue.is_empty() {
            self.unlock_queue.clear();
        }
        if self.navigation.overlay == navigation_model::Overlay::Cleaning && overlay == navigation_model::Overlay::None {
            let snap = self.bridge.snapshot();
            crate::flow::mark_cleaning_notified(&mut self.experience, &snap, self.live_launch);
        }
        if overlay == navigation_model::Overlay::Profile {
            self.profile_draft = unlockables::ProfileDraft::read(&self.experience);
        }
        if overlay != navigation_model::Overlay::CurveRunConfirm {
            self.curve_run_confirmation.dismiss();
            self.curve_review_last_seconds = None;
        }
        if overlay != navigation_model::Overlay::HistoryConfirm {
            self.history_actions.cancel();
        }
        self.navigation.open(overlay);
        if overlay == navigation_model::Overlay::DevicePicker && self.live_launch {
            let snap = self.bridge.snapshot();
            if crate::device_picker_model::should_auto_scan(
                self.bridge.owned_mode(),
                &snap,
                self.bridge.pending_count(),
            ) {
                self.request_live_device(crate::device_picker_model::DeviceChoice::Scan);
            }
        }
    }
}
fn on_key(s: &mut State, event: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    use navigation_model::{Key, Modifiers, Outcome, Overlay};
    use rune::Key as R;
    // Standard browser-style recovery even if a zoomed modal or tiny logical
    // viewport obscures normal controls. A draft remains a draft until Save.
    if event.mods.cmd && !event.mods.alt && !event.mods.shift
        && matches!(&event.key, R::Command('0')) {
        if !tx.key_repeat() {
            s.experience.reset_workspace_scale(s.live_launch);
            tx.instant();
        }
        return true;
    }
    // An explicit microphone shortcut remains reachable even with a text field
    // or modal focused. It never enables capture from the setup state and
    // doesn't silently dismiss a pending modal just to navigate to settings.
    if event.mods.cmd && event.mods.shift && !event.mods.alt && matches!(event.key, R::Command('m' | 'M')) {
        if !tx.key_repeat() {
            match voice_header(s, false).action {
                VoiceHeaderAction::Setup if s.error_popup.is_none() && s.navigation.overlay == Overlay::None => s.open_hands_free(tx),
                VoiceHeaderAction::Setup => {},
                VoiceHeaderAction::Mute(mute) => s.request_live_service(live_service_host_candidate::HostRequest::Mute(mute)),
                VoiceHeaderAction::Busy => {},
            }
        }
        return true;
    }
    if s.error_popup.is_some() {
        if matches!(&event.key, R::Escape) {
            s.dismiss_error_popup();
        }
        return true;
    }
    if matches!(event.key,R::Escape) && matches!(s.navigation.overlay,Overlay::Unlock|Overlay::Cleaning|Overlay::Profile) {
        s.overlay(Overlay::None);
        return true;
    }
    if s.navigation.overlay == Overlay::None && !tx.text_focused() {
        if event.mods.cmd && !event.mods.alt && matches!(event.key, R::Command('e' | 'E')) {
            if !tx.key_repeat() && s.experience.layout.is_none() { s.experience.begin_layout(); }
            return true;
        }
        if s.experience.layout.is_some() && matches!(event.key, R::Escape) {
            s.experience.finish_layout(false, false);
            return true;
        }
    }
    s.navigation.page = s.page;
    if s.navigation.overlay == Overlay::None
        && !tx.text_focused()
        && event.mods.cmd
        && event.mods.alt
        && !event.mods.shift
        && matches!(event.key, R::Command('h' | 'H'))
    {
        if !tx.key_repeat() {
            s.toggle_hud(tx);
        }
        return true;
    }
    // Palette text is purely local, without backend commands or synthetic input.
    if s.navigation.overlay == Overlay::Palette && !event.mods.cmd && !event.mods.alt {
        match &event.key {
            R::Text(t) if !t.is_empty() => {
                let mut q = s.navigation.query.clone();
                q.push_str(t);
                s.navigation.set_query(q);
                return true;
            }
            R::Backspace => {
                let mut q = s.navigation.query.clone();
                q.pop();
                s.navigation.set_query(q);
                return true;
            }
            _ => {}
        }
    }
    let k = match &event.key {
        R::Command('k' | 'K') => Key::K,
        R::Command('h' | 'H') => Key::H,
        R::Command(c) if ('1'..='8').contains(c) => Key::Digit(c.to_digit(10).unwrap() as u8),
        R::Text(t) if t == "?" => Key::Question,
        R::Escape => Key::Escape,
        R::Up => Key::Up,
        R::Down => Key::Down,
        R::Enter => Key::Enter,
        _ => Key::Other,
    };
    let list = navigation_model::filtered_commands(&s.navigation.query);
    let outcome = s.navigation.key(
        k,
        Modifiers {
            command: event.mods.cmd,
            alt: event.mods.alt,
            shift: event.mods.shift,
        },
        tx.text_focused(),
        list.len(),
    );
    if let Outcome::ActivateSelection(i) = outcome {
        if let Some(entry) = list.get(i) {
            if entry.command == navigation_model::UiCommand::ToggleHud {
                s.navigation.open(Overlay::None);
                s.toggle_hud(tx);
            } else {
                s.navigation.apply_local_command(entry.command);
            }
        }
    }
    if s.navigation.overlay != Overlay::CurveRunConfirm {
        s.curve_run_confirmation.dismiss();
        s.curve_review_last_seconds = None;
    }
    if s.navigation.overlay != Overlay::HistoryConfirm {
        s.history_actions.cancel();
    }
    let prior = s.page;
    if prior != s.navigation.page {
        s.cancel_pending_voice_start("The current page changed.");
        s.remember_hands_free_location();
    }
    s.page = s.navigation.page;
    if s.page!=6 {
        if let Some(ai)=&mut s.ai { ai.cancel_recording(); ai.discard_hud_caption(); }
        s.clear_ai_reply();
    }
    if prior != 6 && s.page == 6 && s.live_launch && cfg!(windows) { s.refresh_windows_startup(); }
    outcome != Outcome::Pass
}

// Explicit sRGB decode, not linearized hex values masquerading as linear channels.
fn c(v: u32) -> Color {
    let ch = |n| rune::color::srgb_decode(((v >> n) & 255u32) as f32 / 255.0);
    Color {
        r: ch(16),
        g: ch(8),
        b: ch(0),
        a: 1.0,
    }
}
fn ca(v: u32, opacity: f32) -> Color {
    c(v).alpha(opacity)
}
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |n| {
        ((((a >> n) & 255u32) as f32 * (1.0 - t) + ((b >> n) & 255u32) as f32 * t).round() as u32)
            << n
    };
    ch(16) | ch(8) | ch(0)
}
// Semantic text tiers against the dark functional/content materials. Do not
// encode urgency, availability or selected state through color alone.
const TEXT: u32 = 0xf4f5f7;
const MUTED: u32 = 0xe8ebf2;
const DIM: u32 = 0xdde1e9;
fn label(txt: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    text(txt.into())
        .font(TextStyle::new(size, weight))
        .color(c(color))
}
fn mono(txt: impl Into<String>, size: f32, color: u32) -> El {
    text(txt.into())
        .font(TextStyle::new(size, 700.0).mono())
        .color(c(color))
}
fn panel(p: Palette) -> El {
    glass_surface_candidate::panel(p)
}
fn pill(txt: impl Into<String>, color: u32) -> El {
    el().h(24.0)
        .radius(7.0)
        .px(9.0)
        .center()
        .fill(ca(0xffffff, 0.045)).border(1.,ca(0xffffff,0.12))
        .child(label(txt, 11.0, 550.0, color))
}
/// Paint-only interaction affordances for real enabled controls. Keep the caller's
/// rest/selected fill, border width, radius, layout and handlers intact. A disabled
/// control must look and behave disabled; don't add an interactive cursor or highlights.
pub(crate) fn interactive_feedback(node: El, _accent: u32, enabled: bool) -> El {
    if !enabled {
        return node;
    }
    // Neutral illumination only. Keep opaque action fills (including their
    // authored semantic accent) when keyboard focus is acquired.
    let highlight = 0xffffff;
    let neutral_body = 0x808080;
    let focus = if node.vis.fill.a >= 0.90 {node.vis.fill} else {ca(neutral_body, 0.12)};
    node.cursor(rune::Cursor::Pointer)
        .hover(ca(neutral_body, 0.14))
        .press(ca(neutral_body, 0.29))
        .hover_border(ca(highlight, 0.35))
        .press_border(ca(highlight, 0.57))
        .focus_fill(focus)
        .focus_ring(2.0, 1.0, ca(highlight, 0.95))
}
fn icon(glyph: &str, size: f32, color: u32, filled: bool) -> El {
    text(glyph)
        .font(TextStyle::new(size, 400.0).family(Family::Named(if filled {
            "Phosphor-Fill"
        } else {
            "Phosphor"
        })))
        .color(c(color))
}
fn tile(glyph: &str, color: u32, size: f32) -> El {
    el().size(size, size)
        .radius(11.0)
        .center()
        .fill(ca(0xffffff, 0.055)).border(1.,ca(0xffffff,0.12))
        .child(
            if glyph
                .chars()
                .next()
                .is_some_and(|ch| (0xe000..=0xf8ff).contains(&(ch as u32)))
            {
                icon(glyph, size * 0.48, color, false)
            } else {
                label(glyph, size * 0.48, 600.0, color)
            },
        )
}
fn side(s: &State, p: Palette, height: f32, window_width: f32) -> El {
    let snap = s.bridge.snapshot();
    use dewpoint_core::snapshot::ConnStatus;
    let compact = height < 760.0;
    let short = height < 580.;
    let narrow = is_narrow_window(window_width);
    let simulator = s.is_simulator_owner();
    let live = s.live_launch && s.bridge.owned_mode() == Some(engine_session::SessionMode::CallerOwnedStore) && !s.bridge.is_closed();
    let connected = snap.carta.as_ref().map_or(snap.connection.status == ConnStatus::Connected, |c| c.connected);
    let device_action = if snap.carta.as_ref().is_some_and(|v| v.connected) {
        "CARTA monitor"
    } else if connected && snap.device.is_some() {
        "Manage Puffco"
    } else {
        "Connect device"
    };
    let family = snap.device_family();
    let (device_title, device_detail): (String, String) = if let Some(carta) = &snap.carta {
        ((if carta.name.is_empty() { "CARTA".to_string() } else { carta.name.clone() }),
         String::from(if !live { "CARTA monitor-only preview" } else if !carta.connected { "CARTA monitor disconnected" } else if carta.stale { "Monitor only; status paused" } else if carta.sample.is_none() { "Monitor only; waiting for data" } else { "Read-only BLE telemetry" }))
    } else if let Some(device) = &snap.device {
        ((if device.name.is_empty() { device.family.label().to_string() } else { device.name.clone() }),
         String::from(if simulator && device.is_demo && connected { "Connected simulator" } else if live && connected { "Connected via Bluetooth LE" } else if live && snap.connection.status == ConnStatus::Connecting { "Connecting via Bluetooth LE" } else if live { "Device disconnected" } else { "Read-only device snapshot" }))
    } else {
        ((match snap.connection.status { ConnStatus::Connecting => format!("Connecting {}", family.label()), ConnStatus::Error => "Connection failed".into(), _ => format!("No {} connected", family.label()) }),
         String::from(if simulator { "Choose a virtual device" } else if live { "Find a Bluetooth device" } else { "Device preview" }))
    };
    let xp_fraction = if snap.level.xp_needed == 0 {
        0.0
    } else {
        (snap.level.xp_into_level as f32 / snap.level.xp_needed as f32).clamp(0.0, 1.0)
    };
    let mut nav = col().gap(if short { 2. } else { 3. }).w_full();
    for (i, (id, name, glyph)) in NAV.iter().enumerate() {
        if i == 6 && !compact {
            nav = nav.child(el().w_full().h(1.).fill(ca(p.tint, 0.10)));
        }
        let active = s.page == i && (i != 5 || s.achievement_tab != bound_pages::achievements::Tab::Challenges || s.experience.layout.is_some());
        let mut entry = row()
            .key(format!("nav-{id}"))
            .role("button")
            .label(*name)
            .help(format!("{name}  ·  Ctrl {}", i + 1))
            .checked(active)
            .focusable(true)
            .w_full()
            .h(if short { 30. } else if compact { 38. } else { 42. })
            .radius(if narrow { 10. } else { 9. })
            .px(if narrow { 0. } else { 13. })
            .gap(if narrow { 0. } else { 10. })
            .center_y();
        if narrow { entry = entry.justify_center(); }
        let entry = if active {
            glass_surface_candidate::lens(entry, p)
        } else {
            entry.fill(Color::TRANSPARENT)
        };
        let mut item = interactive_feedback(entry, p.primary, true)
            .on_press(move |state: &mut State| state.page(i))
            .child(icon(glyph, 19., if active { p.primary } else { MUTED }, active));
        if !narrow {
            item = item.child(label(*name, 13., if active { 650. } else { 500. }, if active { TEXT } else { MUTED }));
        }
        nav = nav.child(item);
    }
    if s.experience.layout.is_some() {
        return layout_editor::inspector(s, p, nav);
    }
    let logo = el().size(36.0, 36.0)
        .radius(12.0)
        .center()
        .fill(c(mix(p.primary, p.secondary, 0.30)))
        .border(1.0, ca(0xffffff, 0.38))
        .child(el().absolute(3.0, 2.0).size(30.0, 15.0).radius(11.0).fill(ca(0xffffff, 0.26)))
        .child(icon("\u{E624}", 22.0, 0x0c1105, true));
    let mut brand = row().gap(8.0).center_y().h(38.0).child(logo);
    if narrow {
        brand = brand.w_full().justify_center();
    } else {
        brand = brand.child(
            label("Dewpoint", 20., 650., TEXT)
        );
    }
    let mut sidebar = glass_surface_candidate::chrome(p)
        .key("sidebar")
        .radius(if narrow { 16.0 } else { 20.0 })
        .w(if narrow { 72.0 } else { 220.0 })
        .h_full()
        .padding(if narrow { 8.0 } else { 12.0 })
        .gap(if short { 4.0 } else if compact { 8.0 } else { 12.0 })
        .child(brand);
    if narrow {
        sidebar = sidebar.child(interactive_feedback(el().w_full().h(30.).radius(10.).center()
            .key("edit-layout").role("button").label("Edit layout").help("Edit layout · Ctrl E")
            .focusable(true).child(icon("\u{E432}", 17., MUTED, false)),p.primary,true)
            .on_press(|s: &mut State| s.experience.begin_layout()));
    } else {
        sidebar = sidebar.child(row().w_full().center_y().justify_between()
            .child(label("Workspace", 11., 600., DIM).pl(8.))
            .child(layout_editor::enter(p, "edit-layout")));
    }
    let show_bottom = !narrow && height >= 680.;
    sidebar = sidebar.child(nav).child(el().grow(1.));
    let open = s.navigation.overlay == navigation_model::Overlay::DevicePicker;
    let mut device_button = interactive_feedback(row()
        .center_y().w_full().gap(8.)
        .px(if narrow { 0. } else { 10. })
        .h(if show_bottom { 62. } else { 36. })
        .radius(11.).fill(ca(if open {0x808080} else {0xffffff}, if open {0.17} else {0.035}))
        .border(1.,ca(p.tint,0.11))
        .child(icon("\u{E0DA}", 20., if connected {p.primary} else {MUTED}, false))
        .key("open-device-picker").role("button").label(device_action)
        .help(format!("{device_title} · {device_detail}")).checked(open).focusable(true), p.primary, true)
        .on_press(|s: &mut State| s.overlay(navigation_model::Overlay::DevicePicker));
    if narrow {
        device_button = device_button.justify_center();
    } else if show_bottom {
        let detail = if connected || snap.connection.status == ConnStatus::Error || snap.connection.status == ConnStatus::Connecting { device_title } else {device_detail};
        device_button = device_button.child(col().grow(1.).min_w(0.).gap(4.)
            .child(label(device_action,13.,600.,TEXT))
            .child(label(detail,11.,450.,MUTED).truncate()))
            .child(label("›",18.,500.,DIM));
    } else {
        device_button = device_button.child(label(device_action, 13., 500., MUTED));
    }
    let pairing_here = s.page == 0 && !connected;
    if !pairing_here { sidebar = sidebar.child(device_button); }
    let challenge_active = s.page == 5 && s.achievement_tab == bound_pages::achievements::Tab::Challenges;
    let mut challenges = row().key("sidebar-challenges").role("button").label("Challenges")
        .checked(challenge_active).focusable(true).center_y().gap(9.).w_full().h(if compact {32.} else {38.}).radius(10.)
        .child(icon("\u{E108}",17.,if challenge_active {p.primary} else {MUTED},challenge_active));
    if challenge_active { challenges = glass_surface_candidate::lens(challenges, p); }
    if narrow {
        challenges = challenges.justify_center();
    } else {
        challenges = challenges.px(12.).child(label("Challenges",13.,if challenge_active {650.} else {500.},if challenge_active {TEXT}else{MUTED}));
    }
    sidebar = sidebar.child(interactive_feedback(challenges,p.primary,true)
        .on_press(|s:&mut State| {
            s.page(5);
            s.achievement_tab=bound_pages::achievements::Tab::Challenges;
        }));
    if show_bottom {
        // The footer is part of the sidebar's glass, not a second painted slab.
        // Only the profile controls are interactive; the build label is static.
        let profile_button = col().key("sidebar-profile").role("button").label("View profile")
                .help("View your profile, unlocks and pinned achievement")
                .focusable(true).radius(9.).gap(8.0).px(1.0).py(5.0)
                .cursor(rune::Cursor::Pointer)
                .hover(ca(0xffffff, 0.025)).press(ca(0xffffff, 0.06))
                .focus_ring(2., 1., ca(0xffffff, 0.75))
                .child(row().center_y().gap(8.0)
                    .child(unlockables::avatar_view(p, s, 30.))
                    .child(col().grow(1.).min_w(0.).gap(1.)
                        .child(label(format!("Level {} - {}", snap.level.level, snap.level.title), 11.0, 600.0, TEXT))
                        .child(mono(format!("{} XP", snap.level.xp_total), 10.0, DIM))))
                .child(el().w_full().h(6.0).radius(3.0).fill(ca(0xffffff, 0.08)).border(1.0, ca(0xffffff, 0.14))
                    .child(el().w(192.0 * xp_fraction).h(6.0).radius(3.0).fill(c(p.primary))))
            .on_press(|state: &mut State| state.overlay(navigation_model::Overlay::Profile));
        sidebar = sidebar.child(col().gap(3.)
            .child(profile_button)
            .child(label(format!("Dewpoint v{BUILD_VERSION}"), 10.5, 400.0, DIM)
                .key("sidebar-build-version").pl(1.)));
    } else {
        let mut profile = row().key("sidebar-profile").role("button").label("View profile")
            .help("Edit profile and view your collection").focusable(true).w_full().h(32.).radius(9.).gap(8.).center_y()
            .child(unlockables::avatar_view(p, s, 26.));
        profile = if narrow {profile.justify_center()} else {profile.px(10.).child(label("Profile",13.,500.,MUTED))};
        sidebar = sidebar.child(interactive_feedback(profile,p.primary,true)
            .on_press(|state:&mut State|state.overlay(navigation_model::Overlay::Profile)));
    }
    sidebar
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VoiceHeaderAction {
    Setup,
    Mute(bool),
    Busy,
}
#[derive(Clone, Copy)]
struct VoiceHeader {
    action: VoiceHeaderAction,
    glyph: &'static str,
    title: &'static str,
    help: &'static str,
    color: u32,
    active: bool,
}
fn voice_header(s: &State, _compact: bool) -> VoiceHeader {
    use dewpoint_voice::VoiceState;
    use service_lifecycle::Phase;
    const OFF: &str = "\u{E328}";
    const ON: &str = "\u{E326}";
    let setup = |help| VoiceHeader {
        action: VoiceHeaderAction::Setup,
        glyph: OFF,
        title: "Hands-Free",
        help,
        color: DIM,
        active: false,
    };
    let busy = || VoiceHeader {
        action: VoiceHeaderAction::Busy,
        glyph: OFF,
        title: "Hands-Free",
        help: "Hands-Free request in progress; wait for the current microphone state.",
        color: 0xffd36e,
        active: false,
    };
    if !s.can_live_services() {
        return setup("Hands-Free: open Settings. Microphone is unavailable in this preview or simulator.");
    }
    if s.service_ui.control_pending() {
        return busy();
    }
    let Some(host) = s.service_ui.status.as_ref() else {
        return setup("Hands-Free: open Settings to choose and explicitly enable the microphone.");
    };
    if host.closing || matches!(host.voice, Phase::Starting { .. } | Phase::Stopping { .. }) {
        return busy();
    }
    if !matches!(host.voice, Phase::Running { .. }) {
        return setup("Hands-Free: open Settings to configure or verify the microphone.");
    }
    match host.voice_status.as_ref().map(|status| status.state) {
        Some(VoiceState::Listening) => VoiceHeader {
            action: VoiceHeaderAction::Mute(true),
            glyph: ON,
            title: if s.service_ui.navigator.paused { "Paused" } else { "Mute" },
            help: if s.service_ui.navigator.paused {
                "Hands-Free paused. Microphone on. Say resume hands free, or press to mute."
            } else {
                "Hands-Free is listening. Press to mute the microphone or use Ctrl Shift M."
            },
            color: 0x6ee7a0,
            active: true,
        },
        Some(VoiceState::Muted) => VoiceHeader {
            action: VoiceHeaderAction::Mute(false),
            glyph: OFF,
            title: "Unmute",
            help: "Hands-Free is muted. Click to listen again.",
            color: MUTED,
            active: false,
        },
        Some(VoiceState::Starting) => busy(),
        _ => setup("Hands-Free is unavailable or unconfirmed. Open Settings to review its status."),
    }
}
// Toolbar controls use consistent desktop hit sizes, neutral inactive surfaces,
// explicit accessibility labels and a distinct selected state.
pub(crate) fn topbar_action(key: &'static str, glyph: &'static str, title: &'static str,
                 help: &'static str, color: u32, active: bool, enabled: bool) -> El {
    let mut button = row().key(key)
        .role("button")
        .label(help)
        .help(help)
        .focusable(enabled)
        .aria_disabled(!enabled)
        .disabled(!enabled)
        .no_window_drag()
        .h(34.0)
        .min_w(34.0)
        .px(if title.is_empty() {8.} else {10.})
        .gap(if title.is_empty() {0.} else {6.})
        .center_y()
        .justify_center()
        .radius(9.0)
        .fill(ca(if active {0x808080} else {0xffffff}, if active {0.15} else {0.035}))
        .border(1.0, ca(if active {color} else {0xffffff}, if active {0.27} else {0.09}))
        .child(icon(glyph, 15.0, color, false));
    if !title.is_empty() {button=button.child(label(title, 11.5, 550.0, color));}
    interactive_feedback(button,color,enabled)
}
fn battery_indicator(p: Palette, snap: &dewpoint_core::snapshot::Snapshot, tight: bool) -> El {
    let pct = snap.live.battery_pct;
    let known = pct.is_finite() && (0.0..=100.0).contains(&pct) && !snap.live.stale && snap.live.updated_ms > 0;
    let charging = known && snap.live.charging();
    let (label_text, frac, color) = if !known {
        ("--%".to_string(), 0.0f32, MUTED)
    } else if pct <= 20.0 {
        (format!("{pct:.0}%"), (pct / 100.) as f32, 0xff6b7d)
    } else {
        (format!("{pct:.0}%"), (pct / 100.) as f32, if charging { p.secondary } else { MUTED })
    };
    let help = if known {
        format!("Battery {label_text} · {}", snap.live.charge_label())
    } else {
        "Battery unavailable".to_string()
    };
    let mut bar = row().key("topbar-battery").role("img").label(help.clone()).help(help)
        .no_window_drag().h(34.).min_w(34.).px(9.).gap(7.).center().center_y()
        .radius(9.).fill(ca(0xffffff, 0.05)).border(1., ca(p.tint, 0.10));
    bar = bar.child(
        el().size(24., 12.).radius(3.5).border(1., ca(color, 0.55))
            .child(row().w_full().h_full()
                .child(el().grow(frac.max(0.001)).h_full().radius(2.).fill(ca(color, 0.85)))
                .child(el().grow((1. - frac).max(0.001)).h_full())),
    );
    if charging {
        bar = bar.child(label("+", 12., 700., p.secondary));
    }
    if !tight {
        bar = bar.child(mono(label_text, 11., color));
    }
    bar
}
fn header(s: &State, p: Palette, cx: &mut Cx<State>, island:Option<&dynamic_island::Island>, toast_options:action_feedback::ToastOptions, canvas_width:f32, header_width:f32, viewport_width:f32) -> (El,bool) {
    let snap = s.bridge.snapshot();
    let (_, title, glyph) = NAV[s.page];
    let monitor_only = snap.device_family() == dewpoint_core::fields::DeviceFamily::Carta
        && matches!(s.page, 0..=3 | 6);
    // A navigation reply remains accessible on the main app even if the HUD
    // is closed. Reuse the freshness/owner-scoped HUD subtitle state rather
    // than adding a second caption timer or permanent layout element.
    let voice_result = if s.experience.setting("a11y_captions") == 0 {
        s.hud_subtitle.current(std::time::Instant::now()).filter(|line| line.kind == crate::hud_native::HudSubtitleKind::VoiceResult)
    } else { None };
    let storage_warning = snap.activity.iter().any(|entry| entry.kind == "storage");
    let available = if s.experience.layout.is_some(){(cx.window_size().0-262.).max(1.)}else{content_width(cx.window_size().0)};
    let icon_only = available < 560.;
    let tight = available < 780.;
    let compact = available < 1100.;
    let display_title=if icon_only && s.experience.layout.is_some(){match s.page{1=>"Heat Curves",2=>"Profiles",4=>"History",_=>title}}else{title};
    use navigation_model::Overlay;
    let action = |key: &str, title: &str, glyph: &str, help: &str, overlay: Overlay| {
        let active = s.navigation.overlay == overlay;
        let tint = if active { p.primary } else { MUTED };
        let mut b = row().key(key.to_owned()).role("button").label(help).help(help).checked(active)
            .focusable(true).no_window_drag().h(34.).min_w(34.).radius(9.).px(9.).gap(6.).center()
            .fill(ca(if active {0x808080} else {0xffffff}, if active {0.18} else {0.035}))
            .border(1.,ca(p.tint,0.10));
        if !glyph.is_empty() {b=b.child(icon(glyph,16.,tint,false));}
        if !title.is_empty() {b=b.child(label(title,12.,600.,tint));}
        interactive_feedback(b,p.primary,true).on_press(move |s: &mut State| s.overlay(overlay))
    };
    // The controls retain their measured intrinsic width. The island is part
    // of the title lane, never painted across voice/HUD/update/window controls.
    let island = island.filter(|_|s.experience.layout.is_none() && header_width >= 510.);
    let hide_battery = island.is_some_and(|i|i.shows_battery()) && header_width<950.;
    let mut controls = row().key("topbar-controls").no_window_drag().gap(if tight {5.}else{8.}).center_y();
    // Layout editing already previews the device cards. Reserve the narrow
    // toolbar for its title and actionable controls instead of a duplicate battery.
    if !(icon_only && s.experience.layout.is_some()) && !hide_battery {
        controls=controls.child(battery_indicator(p,&snap,tight));
    }
    controls=controls.child(action("open-shortcuts", "?", "", "Keyboard shortcuts", Overlay::Shortcuts));
    let hud_open = s.hud_lifecycle.wants_open();
    let hud = topbar_action(
        "open-native-hud", "\u{E64C}", if icon_only {""} else {"HUD"},
        if hud_open { "Close floating HUD overlay" } else { "Open floating HUD overlay" },
        if hud_open { p.secondary } else { MUTED }, hud_open, true,
    ).checked(hud_open).on_press(|s: &mut State, tx: &mut rune::Tx| s.toggle_hud(tx));
    let voice = voice_header(s, compact);
    let voice_title = if icon_only {""} else if tight && matches!(voice.action, VoiceHeaderAction::Setup | VoiceHeaderAction::Busy) { "Voice" } else { voice.title };
    let voice_button = topbar_action(
        "header-voice-control", voice.glyph, voice_title, voice.help,
        voice.color, voice.active, voice.action != VoiceHeaderAction::Busy,
    ).checked(voice.active).on_press(move |s: &mut State, tx: &mut rune::Tx| {
        // Revalidate after the click against the current owned service and confirmed
        // state. Never invert a stale visual status into an unintended unmute.
        let current = voice_header(s, compact).action;
        if current != voice.action { return; }
        match current {
            VoiceHeaderAction::Setup => s.open_hands_free(tx),
            VoiceHeaderAction::Mute(muted) => s.request_live_service(live_service_host_candidate::HostRequest::Mute(muted)),
            VoiceHeaderAction::Busy => {}
        }
    });
    controls = controls.child(hud).child(voice_button);
    if snap.api.running && !compact {
        controls = controls.child(pill(format!("API :{} online",snap.api.port),0xffd36e));
    }
    controls = controls.child(if s.is_simulator_owner() {
            pill(if compact { "SIM" } else { "SIMULATOR MEMORY" }, p.primary)
        } else if s.bridge.owned_mode() == Some(engine_session::SessionMode::CallerOwnedStore) {
            crate::updater::topbar_button(p, s)
        } else {
            pill("PREVIEW", p.primary)
        })
        .child(main_window_spec::caption_controls::<State>(
            cx.is_maximized(),
            cx.is_full_screen(),
        ));
    let padding=if tight {8.}else{11.};
    let title_group = |fixed:Option<f32>| { let group=row().min_w(0.).center_y().gap(if tight {0.}else{12.}); let group=if let Some(w)=fixed {group.w(w).min_w(w).clip_rounded(0.)}else{group.grow(1.)}; group
        .child(if tight {el().w(0.)}else{icon(glyph,23.,MUTED,false)})
        .child(col().grow(1.).min_w(0.).gap(3.)
            .child(label(display_title,if icon_only {15.}else if tight {17.}else{23.},650.,TEXT).key("workspace-title").truncate())
            .child(if storage_warning {
                label("Storage warning - see Settings",12.,550.,0xffbd71).key("storage-warning-header").role("status").truncate()
            } else if let Some(line)=voice_result.clone() {
                label(line.text.clone(),12.,550.,p.secondary).key("workspace-voice-result").label(line.text).role("status").truncate()
            } else if !tight && monitor_only {label("CARTA \u{b7} Monitor only",12.,500.,MUTED)} else {el().h(0.)})) };
    let inner_width=(header_width-2.*padding).max(1.);
    // The first frame uses a conservative estimate. Thereafter observe only
    // the control group's size, not its position; this is a one-shot layout
    // dependency and does not wake an otherwise idle window.
    let fallback_controls=if icon_only {365.}else if tight {455.}else{610.};
    let controls_width=if island.is_some(){cx.layout_size("topbar-controls").map_or(fallback_controls,|size|size[0])}else{fallback_controls};
    let lane=(inner_width-controls_width-12.).max(0.);
    let mut used=false;
    let mut body=row().w_full().center_y().gap(12.);
    if let Some(island)=island.filter(|_|lane>=80.) {
        let desired=island.preferred_width(toast_options);
        let header_left=canvas_width-header_width-12.;
        let wanted_center=viewport_width*0.5-header_left-padding;
        // At large widths place the capsule at the actual window centre,
        // with explicit title space and a flexible remainder before controls.
        // With less room, assign the island a legal flex slot instead.
        let exact_width=desired.min(2.*(wanted_center-172.).min(lane-wanted_center));
        let centered_width=if exact_width>=180. {exact_width}else{desired.min(lane-172.)};
        let center=if centered_width>=160. {
            wanted_center.clamp(172.+centered_width*0.5,lane-centered_width*0.5)
        } else {wanted_center};
        if centered_width>=160. && !storage_warning {
            let left=center-centered_width*0.5-12.;
            let (capsule,handled)=island.render_inline(s,p,centered_width,centered_width<200.,toast_options);
            body=body.child(title_group(Some(left))).child(capsule).child(el().grow(1.).min_w(0.));
            used=handled;
        } else if lane>=250. || storage_warning {
            let width=desired.min((lane-if storage_warning {150.}else{100.}).max(80.));
            let (capsule,handled)=island.render_inline(s,p,width,width<200.,toast_options);
            body=body.child(title_group(None).shrink()).child(capsule);
            used=handled;
        } else {
            // Compact: use the title lane itself. Page identity remains in the
            // selected sidebar and the capsule's accessible page navigation.
            let (capsule,handled)=island.render_inline(s,p,lane,true,toast_options);
            body=body.child(col().grow(1.).min_w(0.).child(capsule.w_full()));
            used=handled;
        }
    } else {body=body.child(title_group(None));}
    body=body.child(controls);
    (main_window_spec::caption_band(
        glass_surface_candidate::chrome(p).key("topbar")
            .radius(17.).h(72.).w_full().padding(padding).justify_center().child(body)),used)
}
fn arc_shape(t: Palette) -> Shape {
    let arc = |part: f32| -> Vec<[f32; 2]> {
        (0..=32)
            .map(|i| {
                let a = std::f32::consts::PI * (0.75 + 1.5 * part * i as f32 / 32.0);
                [30.5 + 27.0 * a.cos(), 30.5 + 27.0 * a.sin()]
            })
            .collect()
    };
    Shape::new()
        .stroke(arc(1.0), 4.0, ca(t.tint, 0.19))
        .stroke(arc(0.73), 4.0, c(t.primary))
        .view_box(61.0, 61.0)
}
fn preview(t: Palette, selected: bool, width: f32) -> El {
    let mut bars = col().w(98.0).gap(7.0);
    for (color, width) in [(t.primary, 86.0), (t.secondary, 70.0), (t.iris, 51.0)] {
        bars = bars.child(
            el().w_full()
                .h(6.0)
                .radius(3.0)
                .fill(ca(t.tint, 0.14))
                .child(el().size(width, 6.0).radius(3.0).fill(c(color))),
        );
    }
    let mut body = row()
        .w_full()
        .h(92.0)
        .padding(12.0)
        .center_y()
        .justify_between()
        .radius(12.0)
        .linear_gradient(
            2.356,
            [
                (0.0, c(mix(t.base, t.blooms[0], 0.36))),
                (0.5, c(mix(t.base, t.blooms[2], 0.25))),
                (1.0, c(mix(t.bottom, t.blooms[1], 0.26))),
            ],
        )
        .border(1.0, ca(t.tint, 0.24))
        .child(
            el().size(72.0, 72.0)
                .ml(34.0)
                .radius(36.0)
                .fill(ca(t.tint, 0.09))
                .child(el().absolute(0.0, 0.0).size(72.0, 72.0).shape(arc_shape(t)))
                .center()
                .child(mono("—°", 16.0, TEXT)),
        )
        .child(bars);
    if selected {
        body = body.child(
            el().absolute((width - 20.0 - 20.0).max(3.0), 3.0)
                .size(15.0, 15.0)
                .radius(8.0)
                .center()
                .fill(c(t.primary))
                .child(icon("\u{E182}", 11.0, 0x0c1105, false)),
        );
    }
    body
}
fn theme_tile(i: usize, current: usize, p: Palette, width: f32) -> El {
    let t = THEMES[i];
    let selected = i == current;
    interactive_feedback(col()
        .radius(18.0)
        .key(format!("theme-{}", t.id))
        .role("button")
        .label(t.name)
        .help(t.detail)
        .checked(selected)
        .focusable(true)
        .w(width)
        .min_w(0.0)
        .h(140.0)
        .padding(10.0)
        .gap(4.0)
        .fill(if selected {
            ca(0xffffff, 0.055)
        } else {
            p.inset_surface()
        })
        .border(
            if selected { 1.8 } else { 1.0 },
            if selected {
                ca(t.primary, 0.88)
            } else {
                ca(p.tint, 0.19)
            },
        ), t.primary, true)
        .on_press(move |state: &mut State| state.select_theme(i))
        .child(preview(t, selected, width))
        .child(label(t.name, 13.5, 600.0, TEXT).pl(2.0))
}
fn appearance(s: &State, p: Palette, width: f32) -> El {
    use appearance_controls::Tab;
    let width = width.min(1152.);
    let mut body = col().w_full().min_w(0.).gap(12.);
    match s.experience.appearance_tab {
        Tab::Themes => {
            let columns = catalogue_columns(width).min([4,2,1][p.arrangement.min(2)]);
            let card_w = ((width - 10. * (columns - 1) as f32) / columns as f32).floor().max(1.);
            body = body.child(row().w_full().min_w(0.).center_y().gap(8.).flex_wrap()
                .child(label(p.name,18.,650.,TEXT).key("theme-catalogue-heading").grow(1.).min_w(0.).truncate())
                .child(experience::chip(p,"Custom colors").key("appearance-colors")
                    .on_press(|_:&mut State,tx:&mut rune::Tx| tx.scroll_center_in_instant("appearance-page","custom-accent")))
                .child(experience::chip(p,"Reset theme and glass").key("reset-theme")
                    .on_press(appearance_controls::reset_theme)));
            let visible_themes: Vec<usize> = (0..THEMES.len())
                .filter(|&i| unlockables::theme_unlocked(&s.experience, i))
                .collect();
            for chunk in visible_themes.chunks(columns) {
                let mut line = row().w_full().gap(10.);
                for &i in chunk {
                    line=line.child(theme_tile(i,s.theme,p,card_w));
                }
                body=body.child(line);
            }
            body=body.child(experience::theme_preferences(p,s,&s.bridge.snapshot()));
        }
        Tab::Glass => {
            let split=width>=760.;
            let w=if split {(width-12.)*0.5} else {width};
            let panes=if split {row().items_start()} else {col()};
            body=body.child(panes.w_full().gap(12.)
                .child(appearance_controls::material(s,p).w(w))
                .child(appearance_controls::view(p,&s.opacity_model,w,s.native_alpha_preview).w(w)));
        }
        Tab::Workspace => {
            body=body.child(appearance_controls::workspace(s,p))
                .child(appearance_controls::toast_style(s,p))
                .child(crate::layout_editor::enter(p,"settings-edit-layout"));
        }
        Tab::Hud => {
            body=body.child(experience::hud_preferences(p,s,&s.bridge.snapshot()))
                .child(appearance_controls::hud_material(s,p,width))
                .child(appearance_controls::hud_position(s,p));
        }
    }
    col().w_full().grow(1.).min_h(0.).gap(10.).items_center()
        .child(appearance_controls::tabs(s,p).max_w(width))
        .child(col().key("appearance-page").grow(1.).min_h(0.).w_full().max_w(width)
            .scroll(ScrollSpec::default()).py(4.)
            .child(body.key(format!("appearance-{:?}",s.experience.appearance_tab)).mount_whole().transition(rune::Transition::none())))
}
fn unported(s: &State, p: Palette) -> El {
    panel(p)
        .w_full()
        .grow(1.0)
        .center()
        .gap(10.0)
        .child(label(NAV[s.page].1, 24.0, 600.0, TEXT))
        .child(label(
            "This view has not been ported. No live device or control access.",
            13.0,
            400.0,
            MUTED,
        ))
}
// Shared shell measurements, in Rune logical points. Keep the width computation and
// shell geometry in lockstep so pages cannot expand the header/window via intrinsic width.
fn is_narrow_window(window_width: f32) -> bool { window_width < 900.0 }
fn sidebar_width(window_width: f32) -> f32 { if is_narrow_window(window_width) { 72.0 } else { 220.0 } }
fn content_width(window_width: f32) -> f32 {
    let narrow = is_narrow_window(window_width);
    (window_width - 24.0 - if narrow { 10.0 } else { 18.0 } - sidebar_width(window_width)).max(1.0)
}
fn view(s: &State, cx: &mut Cx<State>) -> El {
    let viewport = cx.window_size();
    let toast_options = s.experience.active_toast_options();
    let snapshot = s.bridge.snapshot();
    let island = (toast_options.placement == action_feedback::ToastPlacement::DynamicIsland)
        .then(|| dynamic_island::Island::from_state(s,&snapshot,toast_options));

    let zoom = s.experience.zoom();
    // Browser-style zoom reduces the logical viewport. Keep a usable minimum
    // canvas above 100%, with overflow reachable by scrolling; never squeeze
    // the entire shell into an unreadable sliver at 250% on a small desktop.
    let canvas = if zoom > 1.0 {
        (viewport.0.max(720.0), viewport.1.max(520.0))
    } else {
        viewport
    };
    let scroll_workspace = canvas != viewport;
    let window_width = canvas.0;
    let narrow = is_narrow_window(window_width);
    let default_gap = if narrow { 10.0 } else { 18.0 };
    // Translate the existing density preference to the shell's smaller spacing
    // scale; do not change the stored preference or page-level card spacing.
    let gutter = if narrow && s.experience.setting("spacing") == 0 {
        default_gap
    } else {
        s.experience.gutter()
    };
    let p = s.experience.palette(
        Palette {
            arrangement: layout_editor::arrangement(&s.experience, s.page),
            glass: s.glass,
            high_contrast: s.experience.setting("a11y_contrast") == 1,
            ambient_wash: s.experience.setting("ambient") == 1 && s.experience.setting("a11y_motion") != 1,
            ..THEMES[s.theme]
        },
        &s.bridge.snapshot(),
    ).with_readable_accents();
    cx.zoom(zoom);
    cx.reduced_motion(cx.system_reduced_motion() || s.experience.setting("a11y_motion") == 1);
    let editor_extra = if narrow && s.experience.layout.is_some() { 220. - sidebar_width(window_width) } else { 0. };
    let width = (content_width(window_width) + default_gap - gutter - editor_extra).max(1.0);
    // Shell: 12pt top/bottom inset, 72pt header and 12pt inter-row gap.
    // Supply the actual logical viewport, not the physical monitor size.
    let page_size = (width, (canvas.1 - 108.0).max(1.0));
    let base_root = col().w_full().h_full();
    let base_root = if s.native_alpha_preview {
        base_root.fill(rune::Color::TRANSPARENT)
    } else {
        base_root.gradient(c(p.base), c(p.bottom))
    };
    let workspace = if scroll_workspace {
        row().w(canvas.0).h(canvas.1).min_w(canvas.0).min_h(canvas.1)

    } else {
        row().w_full().h_full()
    };
    let island_for_header=island.as_ref().filter(|_| s.navigation.overlay==navigation_model::Overlay::None
        && s.error_popup.is_none() && s.remember_device_prompt.is_none() && s.result_overlay.visible(&snapshot).is_none());
    let (topbar,island_used)=header(s,p,cx,island_for_header,toast_options,window_width,width,viewport.0);
    let workspace = workspace
                .padding(12.0)
                .pr(12.0)
                .gap(gutter)
                .child(side(s, p, canvas.1, window_width))
                .child(
                    col()
                        .key("main-content")
                        .w(width)
                        .min_w(0.0)
                        .h_full()
                        .gap(12.0)
                        .child(topbar)
                        .child(if s.page == 7 {
                            appearance(s, p, width)
                        } else if s.page == 0 {
                            let deck = dashboard_view_model::DeckView::from_snapshot_with_display(
                                &snapshot,
                                &s.bridge.temperature_display(),
                                std::time::Instant::now(),
                                Some(&s.display_observer),
                            );
                            let controls = bound_pages::dashboard::DashboardControls::capture(
                                s.bridge.owned_mode(),
                                s.live_launch,
                                s.bridge.is_closed(),
                                &snapshot,
                                s.bridge.pending_count() != 0,
                                s.setpoint_draft.as_ref(),
                            ).map(|controls| controls.with_pending_device(s.bridge.pending_device().map(|(_, action)| action).or_else(|| s.action_feedback.checking_start().then_some(core_bridge::PendingDevice::Start))));
                            let page=bound_pages::dashboard::view(p,&snapshot,&deck,controls.as_ref(),page_size,&s.experience,cx.is_reduced_motion()).key("dashboard-page");
                            if let Some(confirmation)=service_controls::voice_start_confirmation_card(p,s) {
                                col().grow(1.).min_h(0.).w_full().gap(6.).child(confirmation).child(page)
                            } else {page}
                        } else if s.page == 1 {
                            bound_pages::curves::view(
                                p,
                                &snapshot,
                                &s.curve_model,
                                &s.curve_text,
                                s.can_curve_persist(),
                                curve_run_confirmation::can_request(
                                    s.bridge.owned_mode(),
                                    s.live_launch,
                                    s.bridge.is_closed(),
                                    s.bridge.pending_count(),
                                    &snapshot,
                                ) && s.curve_review().is_none(),
                                s.render_physical_control(&snapshot).as_ref(),
                                page_size,
                            )
                            .key("curves-page")
                        } else if s.page == 2 {
                            bound_pages::profiles::view(
                                p,
                                &snapshot,
                                &s.profile_model,
                                s.can_simulator_device_control(),
                                &s.profile_text,
                                s.live_device_control_key(&snapshot).as_ref(),
                                width,
                                s.bridge.pending_device().map(|(_, action)| action),
                            )
                        } else if s.page == 3 {
                            bound_pages::lantern::view(
                                p,
                                &snapshot,
                                &s.lantern_model,
                                s.can_simulator_device_control(),
                                s.live_device_control_key(&snapshot).as_ref(),
                                &s.lantern_editor,
                                width,
                                s.bridge.pending_device().map(|(_, action)| action),
                            )
                        } else if s.page == 4 {
                            let tabs = intelligence::navigation(p, s);
                            let body = if s.experience.lab.tab != intelligence::Tab::Recent {
                                intelligence::view_lab(p, s, width)
                            } else {
                            let history = read_views::history_for_device(
                                &snapshot,
                                s.history_filter,
                                s.selected_session.as_deref(),
                                s.selected_session_detail.as_ref(),
                                s.experience.profile()["history_device"].as_str().unwrap_or(""),
                            );
                            bound_pages::history::view(
                                p,
                                &history,
                                &snapshot.sessions,
                                &s.experience,
                                s.can_curve_persist(),
                                s.can_curve_persist(),
                                width,
                            )
                            };
                            col().w_full().min_h(0.).grow(1.).gap(8.).child(tabs).child(body)
                        } else if s.page == 5 {
                            let achievements = read_views::achievements(&snapshot, s.achievement_filter);
                            bound_pages::achievements::view(p, &achievements, width, s, &snapshot)
                        } else if s.page == 6 {
                            let settings = settings_view_model::SettingsView::from_snapshot(&snapshot);
                            bound_pages::settings::view(
                                p,
                                &snapshot,
                                &settings,
                                s.can_curve_persist(),
                                s.can_curve_persist(),
                                s,
                                width,
                            )
                            .key("settings-shell")
                        } else {
                            unported(s, p)
                        }.mount_whole().transition(rune::Transition::none())),
                );
    let workspace = if scroll_workspace {
        col().key("workspace-scroll").w_full().h_full().min_h(0.).min_w(0.)
            .scroll_xy().child(workspace)
    } else {
        workspace
    };
    let mut root = base_root.child(experience::ambient(p,s,&snapshot)).child(workspace);
    use navigation_model::Overlay;
    let result_visible =
        s.navigation.overlay == Overlay::None && s.result_overlay.visible(&snapshot).is_some();
    root = root.child(main_window_spec::resize_layer(
        cx.window_size(),
        cx.is_maximized(),
        cx.is_full_screen(),
        s.navigation.overlay != Overlay::None || result_visible,
    ));
    let content = match s.navigation.overlay {
        Overlay::None => None,
        Overlay::Profile => Some(unlockables::profile_view(p, s, &snapshot)),
        Overlay::Unlock => Some(unlockables::popup_view(p, s)),
        Overlay::Cleaning => Some(flow::cleaning_popup_view(p, s, &snapshot)),
        Overlay::Shortcuts => Some(overlays::shortcuts(p)),
        Overlay::CurveImport => Some(curve_transfer::import_view(p, s)),
        Overlay::CurveRunConfirm => s
            .curve_review()
            .as_ref()
            .map(|review| curve_run_overlay::confirmation_view(p, review)),
        Overlay::HistoryConfirm => Some(history_export::confirmation_view(p, s)),
        Overlay::Palette => Some(overlays::command_palette(p, &s.navigation)),
        Overlay::DevicePicker => {
            let limit = (cx.window_size().1 - 88.).max(1.);
            if let Some(simulator) = simulator_picker_view::view(
                p,
                &snapshot,
                s.bridge.owned_mode(),
                s.bridge.pending_count(),
            ) {
                Some(simulator.w(586.).max_h(limit))
            } else if let Some(live) = live_device_picker_view::view(
                p,
                &snapshot,
                if s.live_launch {
                    s.bridge.owned_mode()
                } else {
                    None
                },
                s.bridge.pending_count(),
                &s.remember_flow,
            ) {
                Some(live.max_h(limit))
            } else {
                Some(overlays::device_picker(p, &snapshot).max_h(limit))
            }
        }
    };
    if let Some(content) = content {
        let actions = match s.navigation.overlay {
            Overlay::Profile => unlockables::profile_actions(p,s),
            Overlay::Cleaning => flow::cleaning_actions(p,s,&snapshot),
            overlay => {
                let close_label=if s.live_launch || overlay==Overlay::Unlock {"Done"}else{"Close dialog"};
                let mut actions=row().gap(8.).center_y().flex_wrap().justify_end()
                    .child(overlays::sheet_action(p,"close-shell-modal",close_label,overlays::SheetAction::Secondary,true)
                        .on_press(|s:&mut State|s.overlay(Overlay::None)));
                if overlay==Overlay::Unlock {actions=actions.child(unlockables::popup_action(p,s));}
                actions
            }
        };
        root = root.child(
            el().key("shell-modal")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .center()
                .fill(ca(0, 0.60))
                .child(
                    // One regular material for the entire dialog. The content
                    // body can scroll independently, while the footer remains
                    // within the same sheet and reachable at minimum height.
                    overlays::sheet_panel(p).key("shell-modal-sheet")
                        .max_w((cx.window_size().0 - 32.).max(1.))
                        .max_h((cx.window_size().1 - 32.).max(1.))
                        .gap(0.)
                        .modal(true, |s: &mut State| s.overlay(Overlay::None))
                        .child(content.max_w((cx.window_size().0 - 32.).max(1.)).max_h((cx.window_size().1 - 100.).max(1.)).scroll(rune::ScrollSpec::default()))
                        .child(overlays::sheet_separator())
                        .child(actions.key("shell-modal-footer").w_full().px(20.).py(12.)),
                ),
        );
    }
    if result_visible {
        if let Some(content) = overlays::session_result(
            p,
            &snapshot,
            if s.experience.summary.is_some(){s.experience.reveal}else{1.},
            (window_width - 32.0).clamp(360.0, 648.0),
            (cx.window_size().1 - 32.0).clamp(240.0, 900.0),
        ) {
            root = root.child(
                el().key("session-result-modal")
                    .absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .center()
                    .fill(ca(0, 0.62))
                    .child(
                        col()
                            .modal(true, |s: &mut State| {
                                let snap = s.bridge.snapshot();
                                if let Some(r) = &snap.last_result {
                                    s.result_choose(
                                        &r.id,
                                        result_overlay_model::ResultChoice::Close,
                                    );
                                }
                            })
                            .child(content),
                    ),
            );
        }
    }
    if let Some(scope) = &s.remember_device_prompt {
        let dismiss_scope = scope.clone();
        let yes_scope = scope.clone();
        let no_scope = scope.clone();
        root = root.child(
            el().key("remember-device-modal")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .center()
                .fill(ca(0, 0.60))
                .child(
                    col()
                        .gap(8.0)
                        .modal(true, move |s: &mut State| {
                            s.remember_device_choice(&dismiss_scope, false);
                        })
                        .child(
                            overlays::sheet_panel(p)
                                .w(420.0).max_w((cx.window_size().0 - 32.).max(1.))
                                .padding(20.0).gap(12.0)
                                .child(overlays::sheet_title("Remember this device?", "Auto-connect to it when Dewpoint opens."))
                                .child(row().w_full().gap(8.).flex_wrap().justify_end()
                                    .child(overlays::sheet_action(p, "remember-no", "Not now", overlays::SheetAction::Secondary, true)
                                        .on_press(move |s: &mut State| s.remember_device_choice(&no_scope, false)))
                                    .child(overlays::sheet_action(p, "remember-yes", "Remember", overlays::SheetAction::Primary, true)
                                        .on_press(move |s: &mut State| s.remember_device_choice(&yes_scope, true)))),
                        ),
                ),
        );
    }
    if let Some(popup) = &s.error_popup {
        let accent = popup.kind.accent();
        root = root.child(
            el().key("error-popup-backdrop")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .center()
                .fill(ca(0, 0.68))
                .child(
                    col()
                        .modal(true, |s: &mut State| s.dismiss_error_popup())
                        .child(
                            overlays::sheet_panel(p)
                                .key("error-popup")
                                .w(440.0).max_w((cx.window_size().0 - 32.).max(1.))
                                .max_h((cx.window_size().1 - 32.).max(1.)).scroll(rune::ScrollSpec::default())
                                .padding(20.0)
                                .gap(12.0)
                                .radius(16.0)
                                .border(1.0, ca(p.pearl(), 0.18))
                                .shadow(18.0, 32.0, ca(0, 0.45))
                                .child(
                                    row()
                                        .center_y()
                                        .gap(12.0)
                                        .child(
                                            el().size(36.0, 36.0)
                                                .radius(12.0)
                                                .center()
                                                .fill(ca(accent, 0.18))
                                                .border(1.0, ca(accent, 0.45))
                                                .child(label("!", 18.0, 700.0, accent)),
                                        )
                                        .child(
                                            label(popup.kind.title(), 18.0, 600.0, TEXT)
                                                .key("error-popup-title")
                                                .grow(1.0)
                                                .min_w(0.0),
                                        ),
                                )
                                .child(
                                    label(&popup.message, 13.0, 500.0, TEXT)
                                        .key("error-popup-message")
                                        .wrap_anywhere()
                                        .min_w(0.0),
                                )
                                .child(
                                    label(&popup.guidance, 11.5, 400.0, MUTED)
                                        .key("error-popup-guidance")
                                        .wrap_anywhere()
                                        .min_w(0.0),
                                )
                                .child(
                                    row()
                                        .w_full()
                                        .center_y()
                                        .child(el().grow(1.0))
                                        .child(
                                            overlays::sheet_action(p, "error-popup-dismiss", "Dismiss", overlays::SheetAction::Primary, true)
                                                .label("Dismiss error popup")
                                                .on_press(|s: &mut State| s.dismiss_error_popup()),
                                        ),
                                ),
                        ),
                ),
        );
    }
    if s.error_popup.is_none() && !island_used {
        // A modal, layout edit or genuinely tiny title lane cannot safely host
        // an interactive island. Preserve the notice in a regular bottom-centre
        // toast instead of occluding caption buttons or changing grid height.
        let mut options=toast_options;
        if options.placement==action_feedback::ToastPlacement::DynamicIsland {
            options.placement=action_feedback::ToastPlacement::BottomCenter;
        }
        if let Some(toast)=action_feedback::toast(p,&s.action_feedback,viewport.0,viewport.1,options,s.page) {
            root=root.child(toast);
        }
    }
    if s.native_alpha_preview {
        if s.bridge.owned_mode().is_none() {
            root = root.child(
            el().key("native-alpha-preview-notice")
                .absolute(320., 22.)
                .px(8.)
                .py(4.)
                .fill(p.inset_surface())
                .child(label(
                    "Native transparency requested / unverified",
                    11.,
                    500.,
                    0xffd36e,
                )),
            );
        }
        native_opacity_candidate::apply_main_paint(root, s.opacity_model.value(true))
    } else {
        root
    }
}
fn care_fixture(s:&mut State,total:u32){
                use dewpoint_core::{fields::Family, snapshot::{ConnStatus, DeviceInfo, Snapshot}};
                let mut snap = Snapshot::default();
                snap.connection.status = ConnStatus::Connected;
                snap.device = Some(DeviceInfo {
                    name: "Synthetic Peak".into(),
                    serial: "SYNTHETIC-CARE".into(),
                    family: Family::Peak,
                    is_demo: false,
                    dabs_total: total,
                    ..Default::default()
                });
                snap.live.updated_ms = 1;
                snap.live.battery_pct = 64.0;
                *s = State::from_preview_snapshot(snap);
                s.experience.key = "device:SYNTHETIC-CARE".into();
                s.experience.prefs["device:SYNTHETIC-CARE"]["service"] = serde_json::json!(10);
                s.page(0);
}

fn idle_glass_fixture(s: &mut State) {
    let mut snap=synthetic_fixture();
    snap.carta=None;
    snap.device=Some(dewpoint_core::snapshot::DeviceInfo{name:"Peak Pro".into(),..Default::default()});
    snap.live.updated_ms=physical_control_render::now_ms();
    snap.live.state=dewpoint_core::fields::OpState::Idle;
    snap.live.heating=false;
    snap.live.stale=false;
    snap.active_slot=Some(3);
    snap.live.temp_f=73.;
    snap.live.temp_display_epoch=Some(1);
    *s=State::from_preview_snapshot(snap);
    s.glass=glass_surface_candidate::Glass::DEFAULT.with_value(1,0);
    s.page(0);
}

/// Synthetic fixture explicitly named and never copied from user settings/history/hardware.
fn synthetic_fixture() -> dewpoint_core::snapshot::Snapshot {
    use dewpoint_core::{
        achievements::level_for,
        curve::Curve,
        snapshot::{CartaPreviewInfo, CartaStatusView, Snapshot},
    };
    let mut snap = Snapshot::default();
    snap.connection.status = dewpoint_core::snapshot::ConnStatus::Connected;
    snap.carta = Some(CartaPreviewInfo {
        name: "CARTA SYNTHETIC FIXTURE".into(),
        model_hint: Some("CARTA 2".into()),
        connected: true,
        stale: false,
        sample: Some(CartaStatusView {
            current_temp_f: Some(77.0),
            reported_setting_f: Some(480.),
            battery_percent: Some(73),
            charging: Some(false),
            atomizer_present: true,
            remaining_s: 0,
            preset: Some(1),
            selection: dewpoint_core::snapshot::CartaSelection::Preset,
            age_ms: 0,
        }),
    });
    snap.stats.total_xp = 1323;
    snap.level = level_for(1323);
    snap.stats.total_sessions = 7;
    snap.daily.title = "Synthetic daily fixture".into();
    snap.daily.id = "synthetic-daily".into();
    snap.daily.date = "2000-01-01".into();
    snap.daily.description = "Synthetic data only".into();
    snap.daily.progress = 1.0;
    snap.daily.goal = 1.0;
    snap.daily.completed = true;
    snap.daily.can_reroll = true;
    snap.daily.round = 1;
    snap.daily.reward_xp = 53;
    snap.daily.earned_xp_today = 53;
    let mut curve = Curve::builtin_presets()[0].clone();
    curve.id = "synthetic-curve".into();
    curve.name = "Synthetic curve fixture".into();
    curve.builtin = false;
    snap.curves.push(curve);
    snap.settings.auto_record = false;
    snap
}
impl hud_native::HudOwner for State {
    fn hud_lifecycle(&self) -> &hud_native::HudLifecycle {
        &self.hud_lifecycle
    }
    fn hud_lifecycle_mut(&mut self) -> &mut hud_native::HudLifecycle {
        &mut self.hud_lifecycle
    }
}
fn hud_window_view(s: &State, cx: &mut Cx<State>) -> El {
    cx.reduced_motion(cx.system_reduced_motion() || s.experience.setting("a11y_motion") == 1);
    let mut snapshot = (*s.bridge.snapshot()).clone();
    snapshot.settings.hud_opacity = s.opacity_model.value(false);
    // HUD glass opacity is independent of the native window composition.
    let gate = hud_view::HudControls::capture(
        s.bridge.owned_mode(),
        s.live_launch,
        s.bridge.is_closed(),
        &snapshot,
        physical_control_render::now_ms(),
        s.bridge.pending_count() != 0 || s.action_feedback.checking_start(),
    );
    let now = std::time::Instant::now();
    let subtitle = s.hud_subtitle.current(now);
    hud_view::configured(
        Some(&s.experience),
        s.experience.palette(Palette { glass: s.glass, ..THEMES[s.theme] },&snapshot).with_readable_accents(),
        &snapshot,
        &s.bridge.temperature_display(),
        cx.window_size(),
        now,
        gate.as_ref(),
        subtitle.as_ref(),
        s.hud_glass,
        s.hud_lifecycle.subtitle_reserve(),
        Some(&s.display_observer),
    ).on_middle_press(close_floating_hud)
}

fn close_floating_hud(_: &mut State, tx: &mut rune::Tx) {
    tx.request_user_close();
}
/// Caller must independently register actual tray integration and update
/// keep_running_configured to the same value. Do not opt in to keep_running unless
/// a real tray reopen/quit pathway will be installed. Failure falls back to Quit.
fn configure_main<S: main_window_spec::MainWindowOwner + 'static>(
    app: rune::App<S>,
    alpha: main_window_spec::WindowAlpha,
    permit_tray: bool,
) -> rune::App<S> {
    let app = crate::rune_gpu_policy::configure_app(app)
        .compositor(crate::glass_optics::GlassCompositor::default())
        .window_options(main_window_spec::main_options(alpha))
        .on_close_request(main_window_spec::user_close_request::<S>);
    if permit_tray { app.keep_running() } else { app }
}

impl main_window_spec::MainWindowOwner for State {
    fn close_inputs(&self) -> main_window_spec::CloseInputs {
        main_window_spec::CloseInputs {
            minimize_to_tray: self.bridge.snapshot().settings.minimize_to_tray,
            tray_host_shown: self.tray_lifecycle.shown(),
            keep_running_configured: self.tray_lifecycle.configured(),
            quitting: self.tray_lifecycle.quitting(),
            scripted_capture: false,
        }
    }
}
/// Explicit development capture harness: actual in-process virtual device readings only.
/// Never called for a normal Preview/owned native app or for any physical device.
fn prepare_hud_simulator_capture() -> Result<(State, ui_backend::SessionOwner), String> {
    use std::time::{Duration, Instant};
    let (mut state, owner) = State::from_owned_session(
        engine_session::EngineSession::temporary_in_memory().map_err(|e| e.to_string())?,
    );
    state.request_connect_simulator(dewpoint_core::fields::Family::Peak);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        state.refresh();
        let current = state.bridge.snapshot();
        if current.device.as_ref().is_some_and(|d| d.is_demo)
            && state.bridge.pending_count() == 0
            && state.display_observer.current().is_some()
        {
            return Ok((state, owner));
        }
        if Instant::now() >= until {
            drop(state);
            let _ = owner.shutdown(Duration::from_secs(2));
            return Err("No accepted simulator temperature sample; capture refused".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn main() {
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some("--speech-worker") {
        std::process::exit(if dewpoint_rune_preview::speech_worker::worker().is_ok() { 0 } else { 1 });
    }
    // Rune's Windows updater spawns this exe as an out-of-process --apply-update helper that
    // waits for us to exit, swaps the install folder, and relaunches. Must run before any
    // argument handling, child-process policy, or window creation so the helper never boots the UI.
    rune_update::windows::run_if_asked_with(|| rune_update::windows::supervisor::SupervisorConfig {
        before_publish: Some(std::sync::Arc::new(updater::admit_publish)),
        on_post_publish_refresh: Some(std::sync::Arc::new(
            dewpoint_rune_preview::update_shell_icons::refresh_published_icons,
        )),
        ..Default::default()
    });
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("Dewpoint {BUILD_VERSION} (stable)");
        return;
    }
    if let Some(code) = rune_gpu_policy::start_child_if_needed() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    let mut spec = AppSpec::<State> {
        fonts: &[
            include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
            include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
            include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
            include_bytes!("../../assets/fonts/SpaceGrotesk-Medium.ttf"),
            include_bytes!("../../assets/fonts/SpaceGrotesk-Bold.ttf"),
            include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf"),
            include_bytes!("../assets/phosphor/Phosphor.ttf"),
            include_bytes!("../assets/phosphor/Phosphor-Fill.ttf"),
        ],
        families: ("Inter", "JetBrains Mono"),
        min_size: Some(main_window_spec::MIN_SIZE),
        on_key: Some(on_key),
        setup: Some(|s, wake| { s.bridge.install_wake(wake.clone()); s.start_updater(wake.clone()); dewpoint_rune_preview::local_tts::install_wake(wake.clone()); s.start_ai(wake); }),
        poll: Some(|s, now, tx| {
            let changed = s.refresh();
            if std::mem::take(&mut s.update_handoff) { tx.quit(); }
            // Only a short UI-only easing interval asks for more redraws. The
            // watch still wakes immediately on each real sample, no BLE polls added.
            if (s.page==0 || s.hud_lifecycle.wants_open()) &&
                s.display_observer.is_animating(std::time::Instant::now()) {
                tx.wake_after(display_observer::EASE_WAKE);
            }
            bound_pages::first_look::tick(s, tx) | crate::intelligence::tick(s,tx) | crate::session_replay::tick(s,tx) | s.poll_experience(tx) | crate::flow::poll(s,tx) | s.poll_service_runtime(tx) | s.poll_curve_review(tx) | s.poll_action_feedback(now, tx) | dewpoint_rune_preview::local_tts::take_update() | changed
        }),
        scenes: &[
            ("rose", |s| s.theme = 9),
            ("nord", |s| s.theme = 1),
            ("tokyo-night", |s| s.theme = 2),
            ("dashboard", |s| s.page = 0),
            ("curves", |s| s.page = 1),
            ("profiles", |s| s.page = 2),
            ("lantern", |s| s.page = 3),
            ("history", |s| s.page = 4),
            ("achievements", |s| s.page = 5),
            ("settings", |s| s.page = 6),
            ("graphite-switches", |s| {
                let mut snap = dewpoint_core::snapshot::Snapshot::default();
                snap.settings.live_scoring = false;
                snap.settings.auto_record = false;
                *s = State::from_preview_snapshot(snap);
                s.theme = THEMES.iter().position(|t| t.id == "graphite").unwrap_or(0);
                s.page(6);
            }),
            ("graphite-settings", |s| {
                s.theme = THEMES.iter().position(|t| t.id == "graphite").unwrap_or(0);
                s.page(6);
            }),
            ("graphite-dashboard", |s| {
                s.theme = THEMES.iter().position(|t| t.id == "graphite").unwrap_or(0);
                s.page(0);
            }),
            ("fixture-editor", |s| {
                *s = State::from_preview_snapshot(synthetic_fixture());
                s.page(0);
                s.experience.begin_layout();
            }),
            ("fixture-dashboard", |s| {
                *s = State::from_preview_snapshot(synthetic_fixture());
                s.page(0);
            }),
            ("fixture-dashboard-frost", |s| {
                *s = State::from_preview_snapshot(synthetic_fixture());
                s.glass = s.glass.with_value(0, 12);
                s.page(0);
            }),
            #[cfg(feature = "devtools")]
            ("fixture-profile-rest", |s| bound_pages::dashboard::profile_hover_fixture(s, false)),
            #[cfg(feature = "devtools")]
            ("fixture-profile-hover", |s| bound_pages::dashboard::profile_hover_fixture(s, true)),
            ("fixture-achievements", |s| {
                let mut snap=synthetic_fixture();
                snap.achievements=dewpoint_core::achievements::views(&Default::default(),&Default::default());
                *s=State::from_preview_snapshot(snap);
                s.page(5);
            }),
            ("fixture-curves", |s| {
                *s = State::from_preview_snapshot(synthetic_fixture());
                s.page(1);
            }),
            ("fixture-result", |s| {
                let mut snap = synthetic_fixture();
                snap.last_result = Some(dewpoint_core::session::SessionRecord::new(
                    "synthetic-result",
                    "2000-01-01T01:00:00Z",
                    "2000-01-01T01:01:00Z",
                ));
                *s = State::from_preview_snapshot(snap);
                s.page(0);
            }),
            ("fixture-result-scored", |s| {
                *s = State::from_preview_snapshot(scored_result_fixture::scored_result_fixture(
                    synthetic_fixture(),
                ));
                s.page(0);
            }),
            ("fixture-result-measured", |s| {
                use dewpoint_core::scoring::{MeasuredSessionQuality, ThermalGrade, ThermalLetterGrade};
                let mut snap = scored_result_fixture::scored_result_fixture(synthetic_fixture());
                let record = snap.last_result.as_mut().expect("synthetic result");
                record.profile_name = "Synthetic thermal report".into();
                let score = record.score.as_mut().expect("synthetic score");
                score.scoring_version = 3; score.grade = "-".into(); score.total = 0.; score.xp = 0; score.tags.clear();
                score.measurement = Some(MeasuredSessionQuality {
                    target_tracking_pct: Some(92.), coverage_pct: Some(100.), stability_f: Some(12.4),
                    mean_abs_error_f: Some(8.7), observed_elapsed_s: Some(79.6), planned_s: Some(80.),
                    overshoot_f: Some(1.4), avg_temp_f: Some(519.6), valid_samples: 181,
                    thermal_grade: Some(ThermalGrade { total: 95., grade: ThermalLetterGrade::S }),
                    ..Default::default()
                });
                snap.celebrations.clear();
                *s = State::from_preview_snapshot(snap);
                s.page(0);
            }),
            ("fixture-data-updates", |s| {
                *s = State::from_preview_snapshot(synthetic_fixture());
                s.page(6); s.experience.section = Some(5);
                s.experience.settings_expanded.insert("data-tools");
            }),
            ("fixture-profiles", |s| {
                use dewpoint_core::{
                    fields::Family,
                    profile::ProfileLightingFormat,
                    snapshot::{ConnStatus, DeviceInfo, Snapshot},
                };
                let mut snap = Snapshot::default();
                snap.connection.status = ConnStatus::Connected;
                snap.device = Some(DeviceInfo {
                    serial: "SYNTHETIC-PROFILE-FIXTURE".into(),
                    family: Family::Peak,
                    is_demo: true,
                    ..Default::default()
                });
                snap.live.temp_display_epoch = Some(1);
                snap.profiles[0].lighting_format = ProfileLightingFormat::CborMood;
                snap.profiles[0].name = "Synthetic mood example".into();
                snap.profiles[0].lighting = dewpoint_core::profile::ProfileLighting::Mood {
                    kind: dewpoint_core::lantern::LanternKind::Aurora,
                    params: dewpoint_core::lantern::LedParams::default(),
                };
                *s = State::from_preview_snapshot(snap);
                s.page(2);
            }),
            ("fixture-hud-simulator", |_| {}), // data supplied only by the explicit headless harness
            ("fixture-hud", |s| {
                *s = State::from_preview_snapshot(synthetic_fixture());
                s.page(0);
            }),
            ("fixture-compare", |s| intelligence::fixture(s,intelligence::Tab::Compare)),
            ("fixture-library", |s| intelligence::fixture(s,intelligence::Tab::Library)),
            ("fixture-report", |s| intelligence::fixture(s,intelligence::Tab::Reports)),
            ("fixture-still",|s|{
                s.page(0);
                s.experience.pairing_help=true;
            }),
            ("fixture-discovery", |s| {
                let mut snap = dewpoint_core::snapshot::Snapshot::default();
                snap.scan.scanning = true;
                *s = State::from_preview_snapshot(snap);
                s.page(0);
            }),
            #[cfg(feature = "devtools")]
            ("fixture-start", |s| {
                let mut snap = synthetic_fixture();
                snap.carta = None;
                snap.connection.status = dewpoint_core::snapshot::ConnStatus::Connected;
                snap.live.temp_display_epoch = Some(1);
                snap.device = Some(dewpoint_core::snapshot::DeviceInfo {
                    family: dewpoint_core::fields::Family::Peak, is_demo: true, name: "Peak Pro".into(), ..Default::default()
                });
                *s = State::from_preview_snapshot(snap);
                s.page(0);
                let id = core_bridge::ActionId(42);
                s.last_action = Some(core_bridge::ActionResult {id, outcome: Ok(core_bridge::ActionOutcome::EngineAccepted)});
                s.action_feedback.accepted_session(id, core_bridge::SessionObservation {
                    command: core_bridge::PendingDevice::Start, epoch: Some(1), sequence: 0,
                });
                s.action_feedback.observe(Some(action_feedback::Notice {
                    kind: action_feedback::Kind::Pending, message: "Starting session".into(), receipt: Some(id),
                }), 0.);
            }),
            ("fixture-toast",|s|{
                s.page(6);
                s.last_tracked=Some(action_receipts::Finished::Profile(profile_view_model::Receipt::Confirmed));
                s.last_tracked_id=Some(core_bridge::ActionId(40));
                s.last_action=Some(core_bridge::ActionResult{id:core_bridge::ActionId(40),outcome:Ok(core_bridge::ActionOutcome::EngineAccepted)});
                let n=action_feedback::candidate(0,false,s.last_action.as_ref(),s.last_tracked.as_ref(),None);
                s.action_feedback.observe(n,0.);
            }),
            ("fixture-toast-advanced",|s|{
                s.page(6);
                s.experience.prefs["default"]["toast_advanced"]=serde_json::json!(true);
                s.experience.prefs["default"]["toast_style"]=serde_json::json!(1);
                s.experience.prefs["default"]["toast_width"]=serde_json::json!(65);
                s.last_action=Some(core_bridge::ActionResult{id:core_bridge::ActionId(42),outcome:Err("The connection changed. Reconnect your device and try again.".into())});
                let n=action_feedback::candidate(0,false,s.last_action.as_ref(),None,None);
                s.action_feedback.observe(n,0.);
            }),
            ("fixture-toast-controls",|s|{
                s.page(7);
                s.experience.appearance_tab=appearance_controls::Tab::Workspace;
                s.experience.prefs["default"]["toast_advanced"]=serde_json::json!(true);
                s.experience.prefs["default"]["toast_style"]=serde_json::json!(1);
            }),
            ("fixture-warning",|s|{
                s.page(0);
                s.last_action=Some(core_bridge::ActionResult{id:core_bridge::ActionId(41),outcome:Err("The connection changed. Reconnect your device and try again.".into())});
                let n=action_feedback::candidate(0,false,s.last_action.as_ref(),None,None);
                s.action_feedback.observe(n,0.);
            }),
            ("fixture-island-idle",|s|{
                idle_glass_fixture(s);
                s.experience.prefs["default"]["toast_placement"]=serde_json::json!(6);
            }),
            ("fixture-island-heating",|s|{
                use dewpoint_core::{fields::OpState,snapshot::{ConnStatus,DeviceInfo}};
                let mut snap=synthetic_fixture();
                snap.carta=None;
                snap.device=Some(DeviceInfo{name:"Peak Pro".into(),..Default::default()});
                snap.connection.status=ConnStatus::Connected;
                snap.live.updated_ms=physical_control_render::now_ms();
                snap.live.state=OpState::Active;
                snap.live.heating=true;
                snap.live.stale=false;
                snap.live.battery_pct=76.;
                snap.live.session_target_f=530.;
                snap.live.temp_f=510.;
                snap.session.active=true;
                snap.session.remaining_s=42.;
                *s=State::from_preview_snapshot(snap);
                s.experience.prefs["default"]["toast_placement"]=serde_json::json!(6);
                s.page(0);
            }),
            ("fixture-island-notification",|s|{
                idle_glass_fixture(s);
                s.experience.prefs["default"]["toast_placement"]=serde_json::json!(6);
                s.experience.prefs["default"]["island_advanced"]=serde_json::json!(true);
                s.last_action=Some(core_bridge::ActionResult{id:core_bridge::ActionId(42),outcome:Err("Connection changed. Reconnect your device and try again.".into())});
                s.action_feedback.observe(action_feedback::candidate(0,false,s.last_action.as_ref(),None,None),0.);
            }),
            ("fixture-island-controls",|s|{
                s.page(7);
                s.experience.appearance_tab=appearance_controls::Tab::Workspace;
                s.experience.prefs["default"]["toast_placement"]=serde_json::json!(6);
                s.experience.prefs["default"]["island_advanced"]=serde_json::json!(true);
            }),
            ("fixture-idle",idle_glass_fixture),
            ("fixture-idle-hover",|s|{
                idle_glass_fixture(s);
                rune::scene_hover("sidebar-profile");
            }),
            ("fixture-idle-focused",|s|{
                idle_glass_fixture(s);
                rune::scene_focus("sidebar-profile",true);
            }),
            ("fixture-peak",|s|{
                let mut snap=synthetic_fixture();
                snap.carta=None;
                snap.device=Some(dewpoint_core::snapshot::DeviceInfo{name:"Peak Pro".into(),..Default::default()});
                *s=State::from_preview_snapshot(snap);
                s.page(0);
            }),
            #[cfg(feature = "devtools")]
            ("fixture-returning", |s| {
                intelligence::fixture(s, intelligence::Tab::Recent);
                s.page(0);
            }),
            #[cfg(feature = "devtools")]
            ("prefs-general", |s| {
                s.page(6);
                s.experience.section = None;
            }),
            #[cfg(feature = "devtools")]
            ("prefs-voice", |s| {
                s.page(6);
                s.experience.section = Some(6);
            }),
            #[cfg(feature = "devtools")]
            ("prefs-guide", |s| {
                s.page(6);
                s.experience.section = Some(6);
                s.experience.voice_panel = 3;
            }),
            #[cfg(feature = "devtools")]
            ("prefs-replies", |s| {
                s.page(6);
                s.experience.section = Some(6);
                s.experience.voice_panel = 1;
            }),
            #[cfg(feature = "devtools")]
            ("prefs-ai", |s| {
                s.page(6);
                s.experience.section = Some(6);
                s.experience.voice_panel = 2;
            }),
            #[cfg(feature = "devtools")]
            ("prefs-coach", |s| {
                s.page(6);
                s.experience.section = Some(0);
            }),
            #[cfg(feature = "devtools")]
            ("prefs-hud", |s| {
                s.experience.appearance_tab=appearance_controls::Tab::Hud;
                s.page(7);
            }),
            #[cfg(feature = "devtools")]
            ("prefs-themes", |s| {
                s.page(7);
            }),
            #[cfg(feature = "devtools")]
            ("prefs-cards", |s| {
                let mut record=dewpoint_core::session::SessionRecord::new("test","2026-12-16T11:15:00Z","2026-12-16T11:16:00Z");
                record.profile_name="Valley".into();
                record.trace=(0..60).map(|i|dewpoint_core::scoring::TracePoint{t:i as f64,target_f:490.,actual_f:80.+(i as f64*28.).min(410.)+10.*(i as f64*0.5).sin()}).collect();
                let mut snap=dewpoint_core::snapshot::Snapshot::default();
                snap.sessions.push((&record).into());
                *s=State::from_preview_snapshot(snap);
                s.selected_session=Some(record.id.clone());
                s.selected_session_detail=Some(record);
                s.page(6);
                s.experience.section = Some(1);
            }),
            #[cfg(feature = "devtools")]
            ("prefs-progress", |s| {
                s.page(5);
                s.achievement_tab=bound_pages::achievements::Tab::Progress;
            }),
            #[cfg(feature = "devtools")]
            ("prefs-care", |s| {
                s.page(6);
                s.experience.section = Some(4);
            }),
            #[cfg(feature = "devtools")]
            ("prefs-data", |s| {
                s.page(6);
                s.experience.section = Some(5);
            }),
            #[cfg(feature = "devtools")]
            ("prefs-api", |s| {
                s.page(6);
                s.experience.section = Some(7);
            }),
            #[cfg(feature = "devtools")]
            ("prefs-diagnostics", |s| {
                s.page(6);
                s.experience.section = Some(9);
            }),
            ("fixture-recent", |s| intelligence::fixture(s,intelligence::Tab::Recent)),
            ("fixture-voice", |s| {s.page(6);s.experience.section=Some(settings_nav::VOICE);}),
            ("fixture-sounds", |s| {s.page(6);s.experience.section=Some(settings_nav::SOUNDS);}),
            ("fixture-sounds-enabled", |s| {s.page(6);s.experience.section=Some(settings_nav::SOUNDS);s.experience.prefs["default"]["sounds_enabled"]=serde_json::json!(true);}),
            ("fixture-appearance", |s| { *s = State::default(); s.page(7); }),
            ("fixture-glass", |s| { *s=State::default(); s.experience.appearance_tab=appearance_controls::Tab::Glass; s.page(7); }),
            ("fixture-workspace", |s| { *s=State::default(); s.experience.appearance_tab=appearance_controls::Tab::Workspace; s.page(7); }),
            ("fixture-appearance-clear", |s| { *s = State::default(); s.glass=s.glass.with_level(1,0); s.page(7); }),
            ("fixture-appearance-dark", |s| { *s = State::default(); s.glass=s.glass.with_level(1,2); s.page(7); }),
            #[cfg(feature = "devtools")]
            ("fixture-local-ai", |s| {
                *s = State::default(); s.page(6); s.experience.section=Some(settings_nav::VOICE); s.experience.voice_panel=2;
                // Snapshot-only synthetic status. Never read a model directory, load an
                // inference runtime, schedule an AI job or change stored preferences.
                if std::env::args().any(|arg| arg == "--snap") {
                    use dewpoint_ai::{Status, InstallState, catalog::{SpeechModel, VisionModel, VisionBackend}, store::{ComponentStatus, SpeechAcceleration}};
                    let model = SpeechModel::SmallAccuracy;
                    let components: Vec<_> = dewpoint_ai::catalog::COMPONENTS.iter().map(|c| ComponentStatus {
                        id: c.id, label: c.label, ok: model.required_ids().contains(&c.id), detail: "Synthetic UI sample".into(), download_bytes: c.size,
                    }).collect();
                    let installed_bytes = components.iter().filter(|c|c.ok).map(|c| c.download_bytes).sum();
                    let missing_bytes = components.iter().filter(|c|!c.ok).map(|c| c.download_bytes).sum();
                    let ok_count = components.iter().filter(|c|c.ok).count();
                    s.ai = Some(ai_controls::AiService::new(Status {
                        dir: std::path::PathBuf::from("synthetic-ai-snapshot-only"), state: InstallState::Partial,
                        enabled: false, speech_enabled: true, vision_enabled: false,
                        speech_model: model, speech_acceleration: SpeechAcceleration::Auto,
                        vision_model: VisionModel::CompactExperimental, vision_backend: VisionBackend::Cpu,
                        components, installed_bytes, missing_bytes, download_bytes_total: installed_bytes + missing_bytes, ok_count,
                    }, None));
                }
            }),
            ("fixture-spoken-replies", |s| { *s = State::default(); s.page(6); s.experience.section=Some(settings_nav::VOICE); s.experience.voice_panel=1; }),
            ("fixture-progress", |s| { *s = State::from_preview_snapshot(synthetic_fixture()); s.page(5); s.achievement_tab=bound_pages::achievements::Tab::Progress; }),
            ("fixture-challenges", |s| { *s = State::default(); s.page(5); s.achievement_tab = bound_pages::achievements::Tab::Challenges; }),
            ("fixture-five-across", |s| {
                let mut snap = synthetic_fixture();
                snap.achievements=dewpoint_core::achievements::views(&Default::default(),&Default::default());
                for badge in &mut snap.achievements {badge.unlocked=true;}
                *s = State::from_preview_snapshot(snap);
                s.page(5);
                s.experience.key="default".into();
                s.experience.begin_layout();
                s.experience.preview_layout("award_layout",serde_json::json!(4));
            }),
            ("fixture-tiled", |s| { *s=State::default(); s.page(2); s.experience.key="default".into(); s.experience.set("profile_layout",serde_json::json!(2),false); }),
            ("fixture-profile", |s| {
                *s = State::from_preview_snapshot(synthetic_fixture());
                s.page(0);
                unlockables::set_default(s, "profile_name", serde_json::json!("Alex"));
                unlockables::set_default(s, "unlocks", serde_json::json!(["frame-1", "theme-16"]));
                unlockables::set_default(s, "avatar_frame", serde_json::json!(1));
                s.overlay(navigation_model::Overlay::Profile);
            }),
            ("fixture-profile-violet", |s| {
                *s=State::from_preview_snapshot(synthetic_fixture());
                s.page(0);
                s.theme=18;
                unlockables::set_default(s,"profile_name",serde_json::json!("Alex"));
                unlockables::set_default(s,"unlocks",serde_json::json!(["theme-18","frame-1"]));
                s.overlay(navigation_model::Overlay::Profile);
            }),
            ("fixture-profile-icons", |s| {
                *s=State::from_preview_snapshot(synthetic_fixture());
                s.page(0);
                unlockables::set_default(s,"unlocks",serde_json::json!(unlockables::CATALOGUE.iter().map(|item|item.id).collect::<Vec<_>>()));
                s.overlay(navigation_model::Overlay::Profile);
            }),
            ("fixture-unlock", |s| {
                *s = State::from_preview_snapshot(synthetic_fixture());
                s.unlock_queue.push(unlockables::CATALOGUE[10].clone());
                s.navigation.open(navigation_model::Overlay::Unlock);
            }),
            ("fixture-cleaning", |s| {
                care_fixture(s,90);
                s.navigation.open(navigation_model::Overlay::Cleaning);
            }),
            ("fixture-dashboard-care", |s| care_fixture(s,42)),
            ("fixture-dashboard-edit", |s| {
                care_fixture(s,42);
                s.experience.begin_layout();
            }),
            ("fixture-device-picker", |s| { *s = State::default(); s.page(0); s.navigation.open(navigation_model::Overlay::DevicePicker); }),
            ("fixture-settings", |s| {
                *s = State::from_preview_snapshot(synthetic_fixture());
                s.page(6);
            }),
        ],
        ..AppSpec::new(
            main_window_spec::TITLE,
            main_window_spec::DEFAULT_SIZE,
            State::default,
            view,
        )
    };
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    use simulator_state::LaunchMode;
    match simulator_state::launch_mode(&args, !cfg!(debug_assertions)) {
        Ok(LaunchMode::Preview) => {
            spec.title = "Dewpoint - Device-free Preview".into();
            let hud_capture = cfg!(debug_assertions)
                && args
                    .windows(2)
                    .any(|a| a[0] == "--window" && a[1] == hud_native::HUD_KEY)
                && args.iter().any(|a| a == "--snap");
            if hud_capture
                && args
                    .windows(2)
                    .any(|a| a[0] == "--scene" && a[1] == "fixture-hud-simulator")
            {
                match prepare_hud_simulator_capture() {
                    Ok((state, owner)) => {
                        let mut app = configure_main(
                            spec.with_state(state),
                            main_window_spec::WindowAlpha::OpaquePreview,
                            false,
                        );
                        let _ = app
                            .shared_window(hud_native::shared_hud_spec::<State>(hud_window_view));
                        app.run();
                        let report = owner.shutdown(std::time::Duration::from_secs(2));
                        eprintln!(
                            "HUD simulator capture shutdown: {:?}",
                            report.map(|r| r.disconnect)
                        );
                        return;
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        return;
                    }
                }
            }
            let preview = if args.as_slice() == ["--preview"] {
                let mut state = State::default();
                state.page(0);
                state.native_sound_available=app_sound_events::native_preview_available();
                spec.with_state(state)
            } else {
                rune::App::new(spec)
            };
            let mut app = configure_main(
                preview,
                main_window_spec::WindowAlpha::OpaquePreview,
                false,
            );
            // Register the same native secondary spec for explicit headless HUD capture only.
            // Normal preview never auto-opens a window.
            if hud_capture {
                let _ = app.shared_window(hud_native::shared_hud_spec::<State>(hud_window_view));
            }
            if args.as_slice() == ["--preview"] {
                app.args(Vec::<String>::new()).run();
            } else {
                app.run();
            }
        }
        Ok(LaunchMode::NativeAlphaPreview) => {
            let mut state = State::default();
            state.native_alpha_preview = true;
            state.hud_lifecycle.request_native_alpha(true);
            configure_main(
                spec.with_state(state),
                main_window_spec::WindowAlpha::NativeAlpha,
                false,
            )
            .args(Vec::<String>::new())
            .run();
        }
        Ok(mode @ (LaunchMode::SimulatorMemory | LaunchMode::CallerOwnedLive)) => {
            // The optimized executable's normal entry point is the actual application.
            // No device-free/diagnostic invocation can open the live Store.
            // Coordinate with the installed legacy build before touching shared data.
            let _instance = if mode == LaunchMode::CallerOwnedLive {
                match dewpoint_rune_preview::LiveInstance::acquire() {
                    Ok(guard) => Some(guard),
                    Err(e) => {
                        dewpoint_rune_preview::show_startup_error(&format!("Could not start Dewpoint: {e}"));
                        std::process::exit(1);
                    }
                }
            } else {
                spec.title = "Dewpoint - Simulator".into();
                None
            };
            let init = match mode {
                LaunchMode::SimulatorMemory => engine_session::EngineSession::temporary_in_memory(),
                LaunchMode::CallerOwnedLive => {
                    if let Err(e)=flow::apply_pending_restore(&dewpoint_core::store::data_dir()){
                        dewpoint_rune_preview::show_startup_error(&format!("Restore paused: {e}. Check the backups folder before retrying."));
                        std::process::exit(1);
                    }
                    engine_session::EngineSession::from_explicit_live_store(
                        dewpoint_core::store::Store::load_default(),
                    )
                }
                LaunchMode::Preview | LaunchMode::NativeAlphaPreview => unreachable!(),
            };
            let mut session = match init {
                Ok(s) => s,
                Err(e) => {
                    dewpoint_rune_preview::show_startup_error(&format!("Requested Dewpoint mode could not initialize: {e}"));
                    return;
                }
            };
            // Only this normal explicit-live launch path may attempt the
            // persistent remembered target. Constructors/fixtures stay inert.
            if mode == LaunchMode::CallerOwnedLive {
                if let Err(e) = session.initialize_remembered_startup() {
                    eprintln!("Remembered device startup was not admitted: {e}");
                }
            }
            let (mut state, owner) = State::from_owned_session(session);
            state.live_launch = mode == LaunchMode::CallerOwnedLive;
            state.native_sound_available=state.live_launch && app_sound_events::native_preview_available();
            if state.live_launch {
                let path = dewpoint_core::store::data_dir().join("glass.json");
                state.glass = glass_surface_candidate::Glass::load(&path);
                let hud_path = path.with_file_name("hud-glass.json");
                state.hud_glass = glass_surface_candidate::HudGlass::load(&hud_path);
                state.hud_glass_file = Some(hud_path);
                state.hud_lifecycle.configure_geometry_file(path.with_file_name("hud-geometry.json"));
                state.glass_file = Some(path);
                state.load_experience();
            }
            state.page(0);
            state.native_alpha_preview = true;
            state.hud_lifecycle.request_native_alpha(true);
            if cfg!(feature = "native-tray") {
                state.tray_lifecycle.configure();
            }
            let permit_tray = state.tray_lifecycle.configured();
            let app = configure_main(
                spec.with_state(state),
                main_window_spec::WindowAlpha::NativeAlpha,
                permit_tray,
            );
            tray_lifecycle_candidate::run_owned(app.args(Vec::<String>::new()));
            if let Some(report) = owner.shutdown(std::time::Duration::from_secs(2)) {
                eprintln!(
                    "Dewpoint owned engine shutdown: services={:?}, disconnect={:?}, API status publication errors={}",
                    report.services, report.disconnect, report.api_publication_error_count
                );
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
}
fn catalogue_columns(width: f32) -> usize {
    (((width + 10.0) / 258.0).floor() as usize).clamp(1, 4)
}
#[cfg(test)]
mod tests {
    use super::*;
    use rune::Runtime;
    #[test]
    fn action_feedback_device_copy_is_correlated_by_receipt_id() {
        use core_bridge::{ActionId, ActionOutcome, ActionResult, PendingDevice};
        let mut state = State::default();
        state.last_action = Some(ActionResult { id: ActionId(3), outcome: Ok(ActionOutcome::EngineAccepted) });
        state.last_device_action = Some((ActionId(2), PendingDevice::SelectSlot(0), None));
        let mut rt = Runtime::new(state, view, (1180., 760.), rune::Env::new(true, 1.0));
        rt.update(|s, tx| { s.poll_action_feedback(0., tx); });
        assert_eq!(rt.state.action_feedback.visible().unwrap().message, "Acknowledged · unverified");
        rt.update(|s, tx| {
            s.last_action = Some(ActionResult { id: ActionId(4), outcome: Ok(ActionOutcome::EngineAccepted) });
            s.last_device_action = Some((ActionId(4), PendingDevice::SelectSlot(2), None));
            s.poll_action_feedback(1., tx);
        });
        assert_eq!(rt.state.action_feedback.visible().unwrap().message, "Select slot 3 · unverified");
    }

    #[test]
    fn action_feedback_toast_uses_exact_receipt_and_dismisses_without_undoing() {
        use action_feedback::Kind;
        use core_bridge::{ActionId, ActionOutcome, ActionResult};
        let mut state = State::default();
        state.last_tracked = Some(action_receipts::Finished::Profile(profile_view_model::Receipt::Confirmed));
        state.last_tracked_id = Some(ActionId(1));
        state.last_action = Some(ActionResult { id: ActionId(2), outcome: Ok(ActionOutcome::EngineAccepted) });
        let mut rt = Runtime::new(state, view, (1180., 760.), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|s, tx| { s.poll_action_feedback(0.0, tx); });
        rt.frame(0.0);
        assert_eq!(rt.state.action_feedback.visible().unwrap().kind, Kind::Accepted);
        let elements = rt.elements();
        let toast = elements.iter().find(|e| e.key.as_deref() == Some("action-feedback-toast")).unwrap();
        assert!(toast.rect[0] >= 0. && toast.rect[0] + toast.rect[2] <= 1180. && toast.rect[1] + toast.rect[3] <= 760.);
        rt.click("dismiss-action-feedback");
        assert!(rt.state.action_feedback.visible().is_none());
        assert_eq!(rt.state.last_action.as_ref().unwrap().id, ActionId(2));
        rt.update(|s, tx| { assert!(!s.poll_action_feedback(0.5, tx)); });
        assert!(rt.find("action-feedback-toast").is_none());
        rt.update(|s, tx| {
            s.last_action = Some(ActionResult { id: ActionId(3), outcome: Err("Fixture rejection".into()) });
            s.poll_action_feedback(1.0, tx);
        });
        rt.frame(1.0);
        assert_eq!(rt.state.action_feedback.visible().unwrap().kind, Kind::Denied);
        assert!(rt.find("action-feedback-toast").is_some());
        rt.update(|s, tx| { s.poll_action_feedback(8.0, tx); });
        rt.frame(8.0);
        assert!(rt.state.action_feedback.visible().is_none());
    }
    #[test]
    fn challenges_open_without_a_toast() {
        let mut snap = dewpoint_core::snapshot::Snapshot::default();
        snap.daily.id = "daily-toast".into();
        snap.daily.date = "2026-12-26".into();
        snap.daily.title = "Long Haul".into();
        snap.daily.completed = true;
        snap.daily.goal = 1.0;
        snap.daily.progress = 1.0;
        let mut state = State::from_preview_snapshot(snap);
        state.page(0);
        let mut rt = Runtime::new(state, view, (1180., 760.), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        let (x, y) = rt.find("sidebar-challenges").expect("sidebar daily tab");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        rt.update(|s, tx| { s.poll_action_feedback(0.1, tx); });
        rt.frame(0.1);
        assert!(rt.state.action_feedback.visible().is_none(), "dismiss must not toast");
    }
    #[test]
    fn error_popup_is_clear_fits_minimum_window_and_dismisses_without_action() {
        fn state_with_popup() -> State {
            let mut state = State::default();
            state.show_control_denied(&control_intents::Denied::ChamberUnavailable);
            state
        }
        let mut rt = rune::App::new(AppSpec {
            on_key: Some(on_key),
            ..AppSpec::new("Error popup test", (1080., 700.), state_with_popup, view)
        })
        .headless_runtime((1080., 700.), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        assert_eq!(rt.state.error_popup.as_ref().unwrap().kind, ErrorPopupKind::Device);
        let elements = rt.elements();
        for key in ["error-popup", "error-popup-title", "error-popup-message", "error-popup-guidance", "error-popup-dismiss"] {
            assert!(elements.iter().any(|e| e.key.as_deref() == Some(key)), "missing {key}");
        }
        assert!(elements.iter().any(|e| e.text.as_deref() == Some("Device error")));
        let message = elements.iter().find(|e| e.key.as_deref() == Some("error-popup-message")).unwrap();
        assert!(message.text.as_deref().unwrap().starts_with("Check the chamber connection. Let the device cool completely."));
        let popup = elements.iter().find(|e| e.key.as_deref() == Some("error-popup")).unwrap();
        assert!(popup.rect[0] >= 0.0 && popup.rect[0] + popup.rect[2] <= 1081.0);
        assert!(popup.rect[1] >= 0.0 && popup.rect[1] + popup.rect[3] <= 701.0);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        let (x, y) = rt.find("error-popup-dismiss").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.error_popup.is_none());
        assert!(rt.find("error-popup").is_none());

        rt.update(|s, _| s.show_control_denied(&control_intents::Denied::DurationOutsideBounds));
        rt.frame(0.0);
        assert_eq!(rt.state.error_popup.as_ref().unwrap().kind, ErrorPopupKind::Blocked);
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Action blocked")));
        rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() });
        rt.frame(0.0);
        assert!(rt.state.error_popup.is_none());
        assert!(rt.find("error-popup").is_none());
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
    #[test]
    fn scoped_bridge_admits_only_explicit_owned_live_then_core_rejects_wrong_host() {
        use dewpoint_core::{
            engine::{Op, PhysicalDeviceScope},
            fields::Family,
            snapshot::{ConnStatus, DeviceInfo, Snapshot},
            store::Store,
        };
        use std::time::{Duration, Instant};
        let mut fixture = Snapshot::default();
        fixture.connection.status = ConnStatus::Connected;
        fixture.connection.device_id = Some("fixture-transport".into());
        fixture.device = Some(DeviceInfo {
            serial: "fixture-serial".into(),
            family: Family::Peak,
            is_demo: false,
            ..Default::default()
        });
        fixture.live.temp_display_epoch = Some(1);
        let scope = PhysicalDeviceScope::from_snapshot(&fixture).unwrap();
        let mut preview = ui_backend::UiBackend::preview_with_snapshot(fixture);
        assert!(matches!(
            preview.dispatch_scoped(scope.clone(), Op::LanternStop),
            Err(ui_backend::UiDispatchError::Bridge(
                core_bridge::DispatchError::PhysicalScopeRequiresOwnedLive
            ))
        ));
        assert!(preview.poll_evidence().is_empty());
        let (mut sim, owner) = ui_backend::UiBackend::owned(
            engine_session::EngineSession::temporary_in_memory().unwrap(),
        );
        assert!(matches!(
            sim.dispatch_scoped(scope.clone(), Op::LanternStop),
            Err(ui_backend::UiDispatchError::Session(
                engine_session::SessionError::SimulatorPhysicalAction
            ))
        ));
        assert!(sim.poll_evidence().is_empty());
        let _ = owner.shutdown(Duration::from_secs(2));
        let (mut caller, owner) = ui_backend::UiBackend::owned(
            engine_session::EngineSession::from_caller_store(Store::load_in_memory()).unwrap(),
        );
        let id = caller.dispatch_scoped(scope, Op::LanternStop).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        let receipt = loop {
            if let Some(r) = caller.poll_evidence().into_iter().next() {
                break r;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(receipt.result.id, id);
        assert!(receipt.result.outcome.is_err());
        assert!(receipt.snapshot_after_ack.is_none());
        assert!(caller.snapshot().device.is_none());
        assert!(!caller.snapshot().scan.scanning);
        let _ = owner.shutdown(Duration::from_secs(2));
    }
    #[test]
    fn explicit_hud_simulator_capture_uses_real_accepted_temperature_watch() {
        let (state, owner) = prepare_hud_simulator_capture().unwrap();
        let snap = state.bridge.snapshot();
        assert!(snap.device.as_ref().is_some_and(|d| d.is_demo));
        assert!(state.display_observer.current().is_some());
        assert!(!snap.scan.scanning);
        assert_eq!(state.bridge.pending_count(), 0);
        drop(state);
        assert!(matches!(
            owner
                .shutdown(std::time::Duration::from_secs(2))
                .unwrap()
                .disconnect,
            engine_session::DisconnectReceipt::EngineAccepted { .. }
        ));
    }
    #[test]
    fn live_service_owner_starts_inert_and_checks_shutdown_without_binding_or_microphone() {
        use crate::{
            engine_session::{EngineSession, ServiceShutdown},
            live_service_host_candidate::HostRequest,
            service_lifecycle::Phase,
        };
        use std::time::{Duration, Instant};
        let mut preview = State::default();
        preview.request_live_service(HostRequest::Poll);
        assert!(!preview.bridge.service_pending());
        let (mut state, owner) = State::from_owned_session(
            EngineSession::from_explicit_live_store(dewpoint_core::store::Store::load_in_memory())
                .unwrap(),
        );
        assert!(!state.can_live_services());
        state.live_launch = true;
        assert!(state.can_live_services());
        assert!(state.service_ui.status.is_none());
        state.request_live_service(HostRequest::Poll);
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            state.refresh();
            if state.service_ui.status.is_some() {
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        let status = state.service_ui.status.as_ref().unwrap();
        assert!(matches!(status.api, Phase::Off));
        assert!(matches!(status.voice, Phase::Off));
        assert!(state.bridge.snapshot().device.is_none());
        assert!(!state.bridge.snapshot().scan.scanning);
        drop(state);
        let report = owner.shutdown(Duration::from_secs(2)).unwrap();
        assert_eq!(report.services, ServiceShutdown::Verified);
    }
    #[test]
    fn actual_export_dialog_and_history_confirm_are_temporary_only() {
        use dewpoint_core::{session::SessionRecord, store::Store};
        use std::time::{Duration, Instant};
        let mut store = Store::load_in_memory();
        store.data.sessions.push(SessionRecord::new(
            "fixture-history",
            "2020-01-01T00:00:00Z",
            "2020-01-01T00:00:01Z",
        ));
        let (state, owner) = State::from_owned_session(
            engine_session::EngineSession::temporary_fixture_store(store).unwrap(),
        );
        let mut rt = Runtime::new(state, view, (1440., 1600.), rune::Env::new(true, 1.));
        rt.update(|s, _| s.page(4));
        fn click(rt: &mut Runtime<State>, key: &str) {
            rt.frame(0.0);
            let (x, y) = rt.find(key).expect(key);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        }
        click(&mut rt, "history-row-fixture-history");
        assert!(rt.state.selected_session_detail.is_some());
        click(&mut rt, "history-export");
        assert!(rt.file_dialog().is_some());
        let path = std::env::temp_dir().join(format!(
            "dewpoint-rune-explicit-fixture-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        rt.frame(0.0);
        let bytes = std::fs::read(&path).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(json.to_string().contains("fixture-history"));
        std::fs::remove_file(&path).unwrap();
        click(&mut rt, "history-delete-selected");
        assert_eq!(
            rt.state.navigation.overlay,
            navigation_model::Overlay::HistoryConfirm
        );
        assert_eq!(rt.state.bridge.snapshot().sessions.len(), 1);
        click(&mut rt, "history-cancel-delete");
        assert_eq!(rt.state.bridge.snapshot().sessions.len(), 1);
        assert!(rt.state.history_actions.confirmation().is_none());
        click(&mut rt, "history-delete-selected");
        click(&mut rt, "history-confirm-delete");
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            rt.update(|s, _| {
                s.refresh();
            });
            rt.frame(0.0);
            if rt.state.bridge.pending_count() == 0
                && rt.state.bridge.snapshot().sessions.is_empty()
            {
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        assert!(rt.state.bridge.snapshot().device.is_none());
        drop(rt);
        let _ = owner.shutdown(Duration::from_secs(2));
    }
    #[test]
    fn curve_scope_capture_denies_preview_simulator_and_disconnected_owner() {
        let snap = dewpoint_core::snapshot::Snapshot::default();
        let curve = dewpoint_core::curve::Curve::builtin_presets().remove(0);
        let preview = ui_backend::UiBackend::preview_with_snapshot(snap.clone());
        assert!(preview.capture_curve_run(&snap, &curve).is_err());
        assert_eq!(preview.pending_count(), 0);
        let (sim, owner) = ui_backend::UiBackend::owned(
            engine_session::EngineSession::temporary_in_memory().unwrap(),
        );
        assert!(sim.capture_curve_run(&snap, &curve).is_err());
        assert_eq!(sim.pending_count(), 0);
        assert!(sim.snapshot().device.is_none());
        let _ = owner.shutdown(std::time::Duration::from_secs(2));
        let (caller, owner) = ui_backend::UiBackend::owned(
            engine_session::EngineSession::from_caller_store(
                dewpoint_core::store::Store::load_in_memory(),
            )
            .unwrap(),
        );
        assert!(caller.capture_curve_run(&snap, &curve).is_err());
        assert_eq!(caller.pending_count(), 0);
        assert!(caller.snapshot().device.is_none());
        let _ = owner.shutdown(std::time::Duration::from_secs(2));
    }
    #[test]
    fn catalogue_breakpoints() {
        assert_eq!(catalogue_columns(0.0), 1);
        assert_eq!(catalogue_columns(505.0), 1);
        assert_eq!(catalogue_columns(506.0), 2);
        assert_eq!(catalogue_columns(764.0), 3);
        assert_eq!(catalogue_columns(884.0), 3);
        assert_eq!(catalogue_columns(1144.0), 4);
        assert_eq!(catalogue_columns(2000.0), 4);
    }
    #[test]
    fn appearance_stacks_window_controls_narrow_and_jumps_to_hud_without_side_effects() {
        for (size,narrow) in [((720.,760.),true),((1440.,900.),false)] {
            let mut rt=Runtime::new(State::default(),view,size,rune::Env::new(true,1.));
            rt.frame(0.);
            let rect=|rt:&Runtime<State>,key:&str| rt.elements().into_iter()
                .find(|e|!e.exiting && e.key.as_deref()==Some(key)).expect(key).rect;
            rt.click("appearance-glass");rt.frame(0.1);
            let glass=rect(&rt,"liquid-glass");
            let opacity=rect(&rt,"appearance-transparency");
            if narrow {
                assert!((glass[0]-opacity[0]).abs()<=1.);
                assert!(opacity[1]>=glass[1]+glass[3]-1.);
            } else {
                assert!(opacity[0]>=glass[0]+glass[2]-1.);
                assert!((glass[1]-opacity[1]).abs()<=1.);
            }
            let is_visible=|rt:&Runtime<State>,key:&str| rt.elements().into_iter()
                .find(|e|!e.exiting && e.key.as_deref()==Some(key))
                .is_some_and(|e|e.visible[2]+1.>=e.rect[2] && e.visible[3]+1.>=e.rect[3]);
            assert!(is_visible(&rt,"browse-hud-appearance"));
            let prefs=rt.state.experience.prefs.clone();
            rt.click("browse-hud-appearance");rt.frame(0.25);
            assert!(is_visible(&rt,"hud-window-Full"),"HUD tab at {size:?}");
            rt.click("browse-theme-catalogue");rt.frame(0.5);
            assert!(is_visible(&rt,"browse-hud-appearance"));
            assert_eq!(rt.state.experience.prefs,prefs);
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }
    #[test]
    fn palette_switch_and_reset_are_local() {
        for size in [(1180.,760.),(1440.,900.)] {
            let mut rt=Runtime::new(State::default(),view,size,rune::Env::new(true,1.));
            rt.frame(0.);
            let fully_visible=|rt:&Runtime<State>,key:&str| {
                let elements=rt.elements();
                let page=elements.iter().find(|e|!e.exiting && e.key.as_deref()==Some("appearance-page")).unwrap();
                let node=elements.iter().find(|e|!e.exiting && e.key.as_deref()==Some(key)).expect(key);
                assert!(node.rect[1]>=page.rect[1]-1. &&
                    node.rect[1]+node.rect[3]<=page.rect[1]+page.rect[3]+1. &&
                    node.visible[2]+1.>=node.rect[2] && node.visible[3]+1.>=node.rect[3],
                    "{key} not fully reachable at {size:?}: rect={:?}, visible={:?}, appearance={:?}",
                    node.rect,node.visible,page.rect);
            };
            let click=|rt:&mut Runtime<State>,key:&str,t:f64| {
                fully_visible(rt,key);
                let (x,y)=rt.find(key).expect(key);
                rt.pointer_down(x,y);
                rt.pointer_up(x,y);
                rt.frame(t);
            };
            click(&mut rt,"theme-nord",0.5);
            assert_eq!(rt.state.theme,1,"visible theme control failed at {size:?}");
            click(&mut rt,"reset-theme",1.0);
            assert_eq!(rt.state.theme,0,"visible reset failed at {size:?}");
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }
    #[test]
    fn owned_theme_pointer_selection_and_reset_confirm_snapshot() {
        use std::time::{Duration, Instant};
        let (state, owner) = State::from_owned_session(
            engine_session::EngineSession::temporary_in_memory().unwrap(),
        );
        let mut rt = Runtime::new(state, view, (1440., 1600.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        for (key, expected, theme_idx) in [("theme-nord", "nord", 1), ("reset-theme", "aurora", 0)]
        {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
            let until = Instant::now() + Duration::from_secs(2);
            loop {
                rt.update(|s, _| {
                    s.refresh();
                });
                rt.frame(0.0);
                if rt.state.bridge.pending_count() == 0
                    && rt.state.bridge.snapshot().settings.theme == expected
                {
                    break;
                }
                assert!(Instant::now() < until, "theme confirmation missing");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(rt.state.theme, theme_idx);
            assert!(matches!(
                rt.state.last_action.as_ref().unwrap().outcome,
                Ok(core_bridge::ActionOutcome::EngineAccepted)
            ));
        }
        assert!(rt.state.bridge.snapshot().device.is_none());
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        drop(rt);
        let _ = owner.shutdown(Duration::from_secs(2));
    }
    #[test]
    fn nav_preserves_palette_and_switches_page() {
        let mut rt = Runtime::new(
            State {
                page: 7,
                theme: 9,
                ..Default::default()
            },
            view,
            (1440.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        let (x, y) = rt.find("nav-dashboard").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.page, 0);
        assert_eq!(rt.state.theme, 9);
        assert!(rt.find("appearance-page").is_none());
        assert!(rt.find("dashboard-page").is_some());
    }
    #[test]
    fn default_and_minimum_viewports_keep_all_pages_inside_window() {
        let pages = ["dashboard", "curves", "profiles", "lantern", "history", "achievements", "settings", "appearance"];
        for (size, scale) in [((720., 520.), 1.0), ((1180., 760.), 1.0), ((1280., 800.), 1.0), ((1440., 900.), 1.25), ((1720., 900.), 1.0), ((3440., 1440.), 1.0)] {
            for fixture in ["disconnected", "carta", "peak"] {
                for (page, name) in pages.iter().enumerate() {
                    // Actual laid-out Rune tree, not merely mount/key existence.
                    let mut state = match fixture {
                        "disconnected" => State::default(),
                        "carta" => State::from_preview_snapshot(synthetic_fixture()),
                        _ => {
                            let mut snap = synthetic_fixture();
                            snap.carta = None;
                            snap.device = Some(dewpoint_core::snapshot::DeviceInfo {
                                name: "Synthetic Peak Pro".into(), ..Default::default()
                            });
                            State::from_preview_snapshot(snap)
                        },
                    };
                    state.page(page);
                    let mut rt = Runtime::new(state, view, size, rune::Env::new(true, scale));
                    rt.frame(0.0);
                    let elements = rt.elements();
                    let contextual = format!("{name}, {size:?}, scale {scale}, fixture {fixture}");
                    let page_key = format!("{name}-page");
                    let viewport = elements.iter().find(|e| e.key.as_deref() == Some(&page_key)).expect(&contextual);
                    assert_eq!(viewport.scroll_axes, [false, true], "{contextual}");
                    assert!(viewport.rect[0] >= 0.0 && viewport.rect[0]+viewport.rect[2] <= size.0+1.0, "viewport horizontal overflow {contextual}: {:?}", viewport.rect);
                    assert!(viewport.rect[1] >= 0.0 && viewport.rect[1]+viewport.rect[3] <= size.1+1.0, "viewport vertical overflow {contextual}: {:?}", viewport.rect);
                    for e in &elements {
                        assert!(e.rect.into_iter().all(f32::is_finite), "nonfinite element {contextual}: {:?}", e.key);
                        if e.rect[0] >= 0. && e.rect[2] > 0.0 {
                            assert!(e.rect[0] + e.rect[2] <= size.0 + 1.0, "horizontal crop: {contextual}: {:?} {:?} {:?}", e.key, e.text, e.rect);
                        }
                        if e.key.as_deref().is_some_and(|k| k.starts_with("main-caption-") || k.starts_with("nav-") || k == "open-native-hud" || k == "header-voice-control") {
                            assert!(e.visible[2] + 1. >= e.rect[2] && e.visible[3] + 1. >= e.rect[3] && e.rect[1]+e.rect[3] <= size.1+1., "clipped control: {contextual} {:?} {:?}", e.key, e.rect);
                        }
                    }
                    if size.0 >= 820.0 {
                        let footer = elements.iter().find(|e| e.text.as_deref().is_some_and(|v| v.starts_with(&format!("Dewpoint v{}", BUILD_VERSION)))).expect("sidebar footer");
                        assert!(footer.rect[1] + footer.rect[3] <= size.1 + 1., "sidebar footer cropped: {contextual} {:?}", footer.rect);
                    } else {
                        assert!(elements.iter().any(|e| e.key.as_deref() == Some("sidebar")));
                    }
                }
            }
        }
    }
    #[test]
    fn long_settings_can_scroll_to_about_at_minimum_and_default() {
        for size in [(1180., 760.), (1440., 900.)] {
            let mut state = State::default();
            state.page(6);
            let mut rt = Runtime::new(state, view, size, rune::Env::new(true, 1.));
            rt.frame(0.0);
            rt.update(|_, tx| tx.scroll_to_bottom_instant("settings-page"));
            rt.frame(0.0);
            let elements = rt.elements();
            let about = elements.iter().find(|e| e.text.as_deref() == Some("Bluetooth and devices")).expect("Bluetooth card mounted");
            assert!((size.0 >= 1400. || about.scrolled[1] > 0.) && about.visible[3] + 1. >= about.rect[3] && about.rect[1]+about.rect[3] <= size.1+1., "About card unreachable after real scroll at {size:?}: {:?} {:?} {:?}", about.rect, about.visible, about.scrolled);
        }
    }
    #[test]
    fn interactive_feedback_resolves_distinct_hover_press_focus_and_disabled_paint() {
        #[derive(Default)]
        struct Fixture { selected: bool, disabled_hits: u32 }
        let view = |state: &Fixture, _: &mut Cx<Fixture>| {
            row().gap(14.0).child(interactive_feedback(
                el().key("enabled").role("button").label("Enabled").checked(state.selected)
                    .focusable(true).size(110.0, 40.0).radius(8.0)
                    .fill(if state.selected { ca(0x95ebca, 0.36) } else { ca(0xffffff, 0.08) })
                    .border(1.0, ca(0xffffff, 0.14))
                    .on_press(|s: &mut Fixture| s.selected = !s.selected),
                0x95ebca, true))
                .child(interactive_feedback(
                    el().key("disabled").role("button").label("Disabled").disabled(true)
                        .focusable(false).size(110.0, 40.0).radius(8.0)
                        .fill(ca(0xffffff, 0.04)).border(1.0, ca(0xffffff, 0.10))
                        .on_press(|s: &mut Fixture| s.disabled_hits += 1),
                    0x95ebca, false))
        };
        let mut rt = Runtime::new(Fixture::default(), view, (300.0, 100.0), rune::Env::new(true, 1.0));
        let read = |rt: &Runtime<Fixture>, key: &str| {
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).expect(key)
        };
        // Inspect emitted draw primitives for the effective border; the SDK tree's
        // border_color field reports the authored rest color even while hovering.
        let drawn_border = |rt: &Runtime<Fixture>, key: &str| {
            let rect = read(rt,key).rect;
            rt.instances().iter().find(|instance| instance.border[3]>0.0 &&
                (0..2).all(|axis| {
                    let actual=instance.rect;
                    let delta=(actual[axis]+actual[axis+2]/2.)-(rect[axis]+rect[axis+2]/2.);
                    delta.abs()<0.1 && (actual[axis+2]-rect[axis+2]).abs()<=rect[axis+2]*0.025
                }))
                .expect("drawn control border").border
        };
        rt.frame(0.0);
        let rest = read(&rt, "enabled");
        let rest_border = drawn_border(&rt,"enabled");
        let (x,y) = rt.find("enabled").unwrap();
        rt.pointer_move(x,y); rt.frame(0.2);
        let hovered = read(&rt, "enabled");
        assert!(hovered.hover > 0.8 && hovered.effective_fill.unwrap().a > rest.effective_fill.unwrap().a + 0.04, "hover paint must visibly change: {rest:?} {hovered:?}");
        let hover_border = drawn_border(&rt,"enabled");
        assert!(hover_border[3] > rest_border[3] + 0.1);
        rt.pointer_down(x,y); rt.frame(0.4);
        let pressed = read(&rt, "enabled");
        assert!(pressed.press > 0.8 && pressed.effective_fill.unwrap().a > hovered.effective_fill.unwrap().a + 0.06, "pressed paint must stand apart from hover");
        assert!(drawn_border(&rt,"enabled")[3] > hover_border[3] + 0.1);
        assert!(!rt.state.selected, "press feedback must not fabricate a committed selection");
        rt.pointer_up(x,y); rt.pointer_move(280.0,80.0); rt.frame(0.6);
        assert!(rt.state.selected);
        let committed = read(&rt, "enabled");
        assert!(committed.fill.a > rest.fill.a + 0.10);
        // Independent keyboard focus starts with a fresh runtime (no pointer focus).
        let mut keyboard = Runtime::new(Fixture::default(), view, (300.0,100.0), rune::Env::new(true,1.0));
        keyboard.frame(0.0);
        let before = read(&keyboard,"enabled");
        keyboard.key(rune::KeyEvent {key:rune::Key::Tab,mods:Default::default()});
        keyboard.frame(0.2);
        let focused = read(&keyboard,"enabled");
        assert!(focused.focused && focused.focus_visible && focused.effective_fill.unwrap().a > before.effective_fill.unwrap().a + 0.02);
        let disabled_before = read(&rt,"disabled");
        let (dx,dy)=rt.find("disabled").unwrap();
        rt.pointer_move(dx,dy);rt.frame(0.8);
        rt.pointer_down(dx,dy);rt.frame(1.0);
        let disabled_held = read(&rt,"disabled");
        rt.pointer_up(dx,dy);rt.frame(1.2);
        assert_eq!(disabled_held.effective_fill,disabled_before.effective_fill);
        assert_eq!(disabled_held.border_color,disabled_before.border_color);
        assert_eq!(rt.state.disabled_hits,0);
    }
    #[test]
    fn actual_navigation_and_header_commit_visible_active_state() {
        let mut state = State::default();
        state.page(0);
        let mut rt = Runtime::new(state, view, (1440.,900.), rune::Env::new(true,1.0));
        let read = |rt: &Runtime<State>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).expect(key);
        rt.frame(0.0);
        let dashboard = read(&rt,"nav-dashboard");
        let settings = read(&rt,"nav-settings");
        assert!(dashboard.fill.a > settings.fill.a + 0.10);
        let (x,y)=rt.find("nav-settings").unwrap();
        rt.pointer_move(x,y);rt.frame(0.2);
        let hovered=read(&rt,"nav-settings");
        assert!(hovered.effective_fill.unwrap().a > 0.10);
        rt.pointer_down(x,y);rt.frame(0.4);
        let held=read(&rt,"nav-settings");
        assert!(held.effective_fill.unwrap().a > hovered.effective_fill.unwrap().a + 0.06);
        assert_eq!(rt.state.page,0);
        rt.pointer_up(x,y);rt.pointer_move(1000.0,0.0);rt.frame(0.6);
        assert_eq!(rt.state.page,6);
        assert!(read(&rt,"nav-settings").fill.a > read(&rt,"nav-dashboard").fill.a + 0.10);
        let before = read(&rt,"open-shortcuts");
        let (x,y)=rt.find("open-shortcuts").unwrap();
        rt.pointer_move(x,y);rt.frame(0.8);
        assert!(read(&rt,"open-shortcuts").effective_fill.unwrap().a > before.effective_fill.unwrap().a + 0.04);
        rt.click("open-shortcuts");
        rt.pointer_move(1000.0,0.0);
        rt.frame(0.25);
        assert_eq!(rt.state.navigation.overlay,navigation_model::Overlay::Shortcuts);
        let active = read(&rt,"open-shortcuts");
        assert!(active.fill.a > before.fill.a + 0.07, "active header paint {:?}, before {:?}", active.fill, before.fill);
        assert!(rt.find("topbar-battery").is_some());
        assert_eq!(rt.state.bridge.pending_count(),0);
    }
    #[test]
    fn all_eight_page_layouts_mount() {
        let mut rt = Runtime::new(
            State::default(),
            view,
            (1440., 900.),
            rune::Env::new(true, 1.),
        );
        for (i, key) in [
            "dashboard-page",
            "curves-page",
            "profiles-page",
            "lantern-page",
            "history-page",
            "achievements-page",
            "settings-page",
            "appearance-page",
        ]
        .iter()
        .enumerate()
        {
            rt.update(move |s, _| s.page = i);
            rt.frame(0.0);
            assert!(rt.find(key).is_some(), "missing {key}");
        }
    }

    #[test]
    fn synthetic_snapshot_values_render_and_preview_actions_remain_inert() {
        let state = State::from_preview_snapshot(synthetic_fixture());
        let mut rt = Runtime::new(state, view, (1440., 900.), rune::Env::new(true, 1.));
        rt.update(|s, _| s.page(0));
        rt.frame(0.0);
        let texts = |rt: &Runtime<State>| {
            rt.elements()
                .into_iter()
                .filter_map(|e| e.text)
                .collect::<Vec<_>>()
        };
        let t = texts(&rt);
        assert!(
            t.iter().any(|v| v.contains("CARTA SYNTHETIC FIXTURE")),
            "{t:?}"
        );
        assert!(
            t.iter().any(|v| v=="Challenges") && t.iter().all(|v|!v.contains("Synthetic daily fixture")),
            "{t:?}"
        );
        rt.update(|s, _| s.page(5));
        rt.frame(0.0);
        assert!(texts(&rt).iter().any(|v| v.contains("1323")));
        rt.update(|s, _| s.page(1));
        rt.frame(0.0);
        assert!(
            texts(&rt)
                .iter()
                .any(|v| v.contains("Synthetic curve fixture"))
        );
        rt.update(|s, _| s.page(6));
        rt.frame(0.0);
        let before = rt.state.bridge.snapshot();
        assert!(!before.settings.auto_record);
        // The fixture is CARTA: recording and scoring controls must not be exposed
        // as device-compatible, even though the stored app preference still exists.
        assert!(rt.find("settings-toggle-AutoRecord").is_none());
        assert!(rt.find("settings-toggle-LiveScoring").is_none());
        let (x, y) = rt.find("settings-toggle-NotifyUnlocks").expect("CARTA keeps global app preferences");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.bridge.snapshot(), before);
        assert!(matches!(
            rt.state.last_action.as_ref().unwrap().outcome,
            Ok(core_bridge::ActionOutcome::PreviewRecorded)
        ));
        assert_eq!(rt.state.bridge.pending_count(), 0);

        // Keep the original actual-pointer preview AutoRecord check on a supported
        // recording family without creating a simulator, Store, or device.
        let mut puffco = synthetic_fixture();
        puffco.carta = None;
        puffco.connection.status = dewpoint_core::snapshot::ConnStatus::Disconnected;
        puffco.settings.last_device_family = dewpoint_core::fields::DeviceFamily::Peak;
        let state = State::from_preview_snapshot(puffco);
        let mut rt = Runtime::new(state, view, (1440., 900.), rune::Env::new(true, 1.));
        rt.update(|s, _| s.page(6));
        rt.frame(0.0);
        let before = rt.state.bridge.snapshot();
        assert!(!before.settings.auto_record);
        let (x, y) = rt.find("settings-toggle-AutoRecord").expect("Peak Pro supports recording");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.bridge.snapshot(), before);
        assert!(matches!(
            rt.state.last_action.as_ref().unwrap().outcome,
            Ok(core_bridge::ActionOutcome::PreviewRecorded)
        ));
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
    #[test]
    fn preview_keyboard_palette_and_readonly_picker() {
        let mut rt = rune::App::new(AppSpec {
            on_key: Some(on_key),
            ..AppSpec::new("Preview test", (1440., 900.), State::default, view)
        })
        .headless_runtime((1440., 900.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('k'),
            mods: rune::Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.frame(0.0);
        assert_eq!(
            rt.state.navigation.overlay,
            navigation_model::Overlay::Palette
        );
        assert!(rt.find("shell-modal").is_some());
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("history".into()),
            mods: Default::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.navigation.query, "history");
        rt.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: Default::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.page, 4);
        assert_eq!(rt.state.navigation.overlay, navigation_model::Overlay::None);
        let (x, y) = rt.find("open-device-picker").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(
            rt.state.navigation.overlay,
            navigation_model::Overlay::DevicePicker
        );
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(rt.state.last_action.is_none());
        assert!(!rt.state.bridge.snapshot().scan.scanning);
    }
    #[test]
    fn local_filters_do_not_dispatch() {
        let mut state=State::default();
        intelligence::fixture(&mut state,intelligence::Tab::Recent);
        let mut rt = Runtime::new(
            state,
            view,
            (1440., 900.),
            rune::Env::new(true, 1.),
        );
        rt.update(|s, _| s.page(4));
        rt.frame(0.0);
        let (x, y) = rt.find("history-filter-profile").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.history_filter, read_views::SessionFilter::Profile);
        rt.update(|s, _| s.page(5));
        rt.frame(0.0);
        assert!(rt.find("achievement-filter-curves").is_none());
        assert_eq!(rt.state.bridge.pending_count(),0);
        let mut snapshot=dewpoint_core::snapshot::Snapshot::default();
        snapshot.achievements=dewpoint_core::achievements::views(&Default::default(),&Default::default());
        let mut state=State::from_preview_snapshot(snapshot);
        state.page(5);
        let mut rt=Runtime::new(state,view,(1440.,900.),rune::Env::new(true,1.));
        rt.frame(0.);
        rt.click("achievement-filter-curves");
        rt.frame(0.);
        assert_ne!(rt.state.achievement_filter, read_views::AchievementFilter::All);
        assert!(rt.state.last_action.is_none());
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
    #[test]
    fn actual_owned_simulator_settings_and_local_curve_via_rune_then_shutdown() {
        use core_bridge::ActionOutcome;
        use engine_session::{DisconnectReceipt, EngineSession, SessionMode};
        use std::time::{Duration, Instant};
        let (state, owner) =
            State::from_owned_session(EngineSession::temporary_in_memory().unwrap());
        assert_eq!(state.bridge.owned_mode(), Some(SessionMode::SimulatorOnly));
        let mut rt = Runtime::new(state, view, (1440., 900.), rune::Env::new(true, 1.));
        rt.update(|s, _| s.page(6));
        rt.frame(0.0);
        let prior = rt.state.bridge.snapshot().settings.auto_record;
        let (x, y) = rt.find("settings-toggle-AutoRecord").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        let timeout = Instant::now() + Duration::from_secs(2);
        loop {
            rt.update(|s, _| {
                s.refresh();
            });
            rt.frame(0.0);
            if rt.state.last_action.is_some() {
                break;
            }
            assert!(
                Instant::now() < timeout,
                "missing attached settings acknowledgment"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(
            rt.state.last_action.as_ref().unwrap().outcome,
            Ok(ActionOutcome::EngineAccepted)
        ));
        assert_ne!(rt.state.bridge.snapshot().settings.auto_record, prior);
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        let before = rt.state.bridge.snapshot().curves.clone();
        rt.update(|s, _| s.page(1));
        rt.frame(0.0);
        let (x, y) = rt.find("curve-new").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.curve_model.draft().is_some());
        assert_eq!(rt.state.bridge.snapshot().curves, before);
        let (x, y) = rt.find("curve-cancel").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.curve_model.draft().is_none());
        assert_eq!(rt.state.bridge.snapshot().curves, before);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        drop(rt);
        let report = owner.shutdown(Duration::from_secs(2)).unwrap();
        assert!(matches!(
            report.disconnect,
            DisconnectReceipt::EngineAccepted { .. }
        ));
    }
    #[test]
    fn explicit_caller_owned_curve_storage_pointer_roundtrip_without_physical_access() {
        use std::time::{Duration, Instant};
        let (mut state, owner) = State::from_owned_session(
            engine_session::EngineSession::from_caller_store(
                dewpoint_core::store::Store::load_in_memory(),
            )
            .unwrap(),
        );
        assert!(!state.can_curve_persist());
        state.live_launch = true;
        assert!(state.can_curve_persist());
        let mut rt = Runtime::new(state, view, (1440., 900.), rune::Env::new(true, 1.));
        rt.update(|s, _| s.page(1));
        let initial = rt.state.bridge.snapshot().curves.len();
        fn click(rt: &mut Runtime<State>, key: &str) {
            rt.frame(0.0);
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        }
        fn wait(rt: &mut Runtime<State>) {
            let until = Instant::now() + Duration::from_secs(2);
            loop {
                rt.update(|s, _| {
                    s.refresh();
                });
                rt.frame(0.0);
                if rt.state.last_tracked.is_some() {
                    break;
                }
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        click(&mut rt, "curve-new");
        click(&mut rt, "curve-save");
        wait(&mut rt);
        assert_eq!(rt.state.bridge.snapshot().curves.len(), initial + 1);
        assert!(matches!(
            rt.state.last_tracked,
            Some(action_receipts::Finished::Curve(
                curve_view_model::Receipt::Saved(_)
            ))
        ));
        click(&mut rt, "curve-delete");
        wait(&mut rt);
        assert_eq!(rt.state.bridge.snapshot().curves.len(), initial);
        assert!(rt.state.bridge.snapshot().device.is_none());
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        drop(rt);
        let _ = owner.shutdown(Duration::from_secs(2));
    }
    #[test]
    fn native_curve_save_delete_confirm_only_owned_in_memory_readbacks() {
        use action_receipts::Finished;
        use curve_view_model::Receipt;
        use engine_session::{DisconnectReceipt, EngineSession};
        use std::time::{Duration, Instant};
        fn click(rt: &mut Runtime<State>, key: &str) {
            rt.frame(0.0);
            let (x, y) = rt.find(key).expect(key);
            let element = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).expect(key);
            assert!(x >= element.visible[0] && x <= element.visible[0] + element.visible[2]
                && y >= element.visible[1] && y <= element.visible[1] + element.visible[3]
                && element.visible[2] > 0. && element.visible[3] > 0., "{key} is offscreen: {:?} {:?}", element.rect, element.visible);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        }
        fn wait(rt: &mut Runtime<State>) {
            let until = Instant::now() + Duration::from_secs(2);
            loop {
                rt.update(|s, _| {
                    s.refresh();
                });
                rt.frame(0.0);
                if rt.state.last_tracked.is_some() {
                    break;
                }
                assert!(Instant::now() < until, "missing canonical curve receipt");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let mut preview = Runtime::new(
            State::default(),
            view,
            (1440., 900.),
            rune::Env::new(true, 1.),
        );
        preview.update(|s, _| s.page(1));
        click(&mut preview, "curve-new");
        click(&mut preview, "curve-save");
        assert!(preview.state.curve_model.draft().is_some());
        assert_eq!(preview.state.bridge.pending_count(), 0);
        assert!(preview.state.last_tracked.is_none());
        drop(preview);
        let (state, owner) =
            State::from_owned_session(EngineSession::temporary_in_memory().unwrap());
        let mut rt = Runtime::new(state, view, (1440., 900.), rune::Env::new(true, 1.));
        rt.update(|s, _| s.page(1));
        rt.frame(0.0);
        let initial = rt.state.bridge.snapshot().curves.len();
        click(&mut rt, "curve-new");
        // Chart-first editing puts metadata beneath the full-width plot.
        // Scroll to the fields just as a user would before sending pointer events.
        rt.update(|_, tx| tx.scroll_to_bottom_instant("curves-page"));
        rt.frame(0.0);
        click(&mut rt, "curve-name-input");
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('a'),
            mods: rune::Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("Native test named curve".into()),
            mods: Default::default(),
        });
        rt.frame(0.0);
        click(&mut rt, "curve-description-input");
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('a'),
            mods: rune::Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("Native editable metadata".into()),
            mods: Default::default(),
        });
        rt.frame(0.0);
        assert_eq!(
            rt.state.curve_model.draft().unwrap().name,
            "Native test named curve"
        );
        assert_eq!(
            rt.state.curve_model.draft().unwrap().description,
            "Native editable metadata"
        );
        assert!(rt.state.curve_text.permit_save(&rt.state.curve_model));
        rt.update(|_, tx| tx.scroll_to_instant("curves-page", 0., 0.));
        rt.frame(0.0);
        click(&mut rt, "curve-save");
        wait(&mut rt);
        let id = match rt.state.last_tracked.as_ref().unwrap() {
            Finished::Curve(Receipt::Saved(id)) => id.clone(),
            e => panic!("unexpected save receipt {e:?}"),
        };
        assert_eq!(rt.state.bridge.snapshot().curves.len(), initial + 1);
        assert!(rt.state.bridge.snapshot().curves.iter().any(|c| c.id == id
            && c.name == "Native test named curve"
            && c.description == "Native editable metadata"));
        assert!(rt.state.curve_model.draft().is_none());
        click(&mut rt, "curve-delete");
        wait(&mut rt);
        assert!(
            matches!(rt.state.last_tracked.as_ref().unwrap(),Finished::Curve(Receipt::Deleted(deleted)) if deleted==&id)
        );
        assert_eq!(rt.state.bridge.snapshot().curves.len(), initial);
        assert!(!rt.state.bridge.snapshot().curves.iter().any(|c| c.id == id));
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        drop(rt);
        assert!(matches!(
            owner.shutdown(Duration::from_secs(2)).unwrap().disconnect,
            DisconnectReceipt::EngineAccepted { .. }
        ));
    }

    #[test]
    fn result_modal_actual_pointer_dismisses_exact_preview_record_and_navigates() {
        let mut snap = synthetic_fixture();
        snap.last_result = Some(dewpoint_core::session::SessionRecord::new(
            "synthetic-result",
            "2000-01-01T01:00:00Z",
            "2000-01-01T01:01:00Z",
        ));
        let mut rt = Runtime::new(
            State::from_preview_snapshot(snap.clone()),
            view,
            (1440., 900.),
            rune::Env::new(true, 1.),
        );
        rt.frame(0.0);
        assert!(rt.find("session-result-modal").is_some());
        let (x, y) = rt.find("result-Sessions").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.page, 4);
        assert!(rt.find("session-result-modal").is_none());
        assert_eq!(*rt.state.bridge.snapshot(), snap);
        assert!(rt.state.last_action.is_none());
    }

    #[test]
    fn owned_picker_has_one_device_surface_and_visible_close_at_minimum() {
        use engine_session::EngineSession;
        for size in [main_window_spec::MIN_SIZE, (1180., 760.)] {
            for live in [false, true] {
                let session = if live {
                    EngineSession::from_caller_store(dewpoint_core::store::Store::load_in_memory()).unwrap()
                } else {
                    EngineSession::temporary_in_memory().unwrap()
                };
                let (mut state, owner) = State::from_owned_session(session);
                state.live_launch = live;
                // Rendering fixture only: bypass the production live-open hook, which can scan Bluetooth.
                state.navigation.open(navigation_model::Overlay::DevicePicker);
                let mut rt = Runtime::new(state, view, size, rune::Env::new(true, 1.));
                rt.frame(0.);
                let elements = rt.elements();
                assert_eq!(elements.iter().filter(|e| e.key.as_deref() == Some("live-device-heading")).count(), usize::from(live));
                assert_eq!(rt.find("live-device-scan").is_some(), live);
                assert_eq!(rt.find("simulator-ConnectPeak").is_some(), !live);
                let sheet = elements.iter().find(|e| e.key.as_deref() == Some("shell-modal-sheet")).unwrap();
                let close = elements.iter().find(|e| e.key.as_deref() == Some("close-shell-modal")).unwrap();
                assert!(close.visible[2] + 1. >= close.rect[2] && close.visible[3] + 1. >= close.rect[3], "Close must remain fully reachable at {size:?}");
                assert!(close.rect[0] >= sheet.rect[0] && close.rect[1] >= sheet.rect[1]
                    && close.rect[0] + close.rect[2] <= sheet.rect[0] + sheet.rect[2] + 1.
                    && close.rect[1] + close.rect[3] <= sheet.rect[1] + sheet.rect[3] + 1.,
                    "Close must be inside the dialog material at {size:?}");
                let (x, y) = rt.find("close-shell-modal").unwrap();
                assert!((17.0..=size.0-17.).contains(&x) && (17.0..=size.1-17.).contains(&y));
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                rt.frame(0.);
                assert!(rt.find("shell-modal").is_none());
                assert!(!rt.state.bridge.snapshot().scan.scanning);
                drop(rt);
                owner.shutdown(std::time::Duration::from_secs(2)).unwrap();
            }
        }
    }
    #[test]
    fn simulator_picker_actual_pointer_never_auto_connects_or_scans() {
        use engine_session::{DisconnectReceipt, EngineSession};
        use std::time::{Duration, Instant};
        let (state, owner) =
            State::from_owned_session(EngineSession::temporary_in_memory().unwrap());
        let mut rt = Runtime::new(state, view, (1440., 900.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        assert!(rt.state.bridge.snapshot().device.is_none());
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        let click = |rt: &mut Runtime<State>, key: &str| {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        };
        rt.update(|s,_|s.page(0));
        rt.frame(0.);
        click(&mut rt, "dashboard-open-device-picker");
        click(&mut rt, "simulator-ConnectPeak");
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            rt.update(|s, _| {
                s.refresh();
            });
            rt.frame(0.0);
            if rt.state.can_simulator_device_control() {
                break;
            }
            assert!(
                Instant::now() < until,
                "virtual Peak connect did not confirm"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(rt.state.bridge.snapshot().device.as_ref().unwrap().is_demo);
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        // Successful connection closes the picker; reopening is a separate explicit action.
        assert_eq!(rt.state.navigation.overlay, navigation_model::Overlay::None);
        assert!(rt.find("simulator-Disconnect").is_none());
        click(&mut rt, "open-device-picker");
        assert_eq!(rt.state.navigation.overlay, navigation_model::Overlay::DevicePicker);
        assert!(rt.state.bridge.snapshot().device.as_ref().unwrap().is_demo);
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        click(&mut rt, "simulator-Disconnect");
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            rt.update(|s, _| {
                s.refresh();
            });
            rt.frame(0.0);
            if rt.state.bridge.pending_count() == 0 && rt.state.bridge.snapshot().device.is_none() {
                break;
            }
            assert!(Instant::now() < until, "virtual disconnect did not confirm");
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(rt);
        assert!(matches!(
            owner.shutdown(Duration::from_secs(2)).unwrap().disconnect,
            DisconnectReceipt::EngineAccepted { .. }
        ));
    }

    #[test]
    fn owned_watch_and_action_completion_wake_real_frontend_without_device_polling() {
        use engine_session::{DisconnectReceipt, EngineSession};
        use std::{
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
            time::{Duration, Instant},
        };
        let (mut state, owner) =
            State::from_owned_session(EngineSession::temporary_in_memory().unwrap());
        let wakes = Arc::new(AtomicUsize::new(0));
        let count = wakes.clone();
        state.bridge.install_wake(Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        let prior = state.bridge.snapshot().settings.auto_record;
        let _ = state
            .submit_preview_or_attached(dewpoint_core::engine::Op::UpdateSettings(Box::new(
                dewpoint_core::engine::SettingsPatch {
                    auto_record: Some(!prior),
                    ..Default::default()
                },
            )))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            state.refresh();
            if state.last_action.is_some() && wakes.load(Ordering::SeqCst) > 0 {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(state.bridge.snapshot().settings.auto_record, !prior);
        assert!(!state.bridge.snapshot().scan.scanning);
        assert!(state.bridge.snapshot().device.is_none());
        drop(state);
        assert!(matches!(
            owner.shutdown(Duration::from_secs(2)).unwrap().disconnect,
            DisconnectReceipt::EngineAccepted { .. }
        ));
    }

    #[test]
    fn header_voice_setup_reveals_microphone_controls_without_starting_preview() {
        for size in [(1180., 760.), (1440., 900.)] {
            let mut rt = Runtime::new(State::default(), view, size, rune::Env::new(true, 1.));
            rt.frame(0.0);
            for key in ["open-native-hud", "header-voice-control"] {
                let elements = rt.elements();
                let button = elements.iter().find(|e| e.key.as_deref() == Some(key)).expect(key);
                assert_eq!(button.role, "button");
                assert!(button.focusable && button.border_color.is_some() && button.rect[3] >= 30.0, "{key} is not an explicit bordered control");
            }
            rt.click("header-voice-control");
            assert_eq!(rt.state.page, 6);
            let elements = rt.elements();
            let mic = elements.iter().find(|e| e.key.as_deref() == Some("service-mic-enumerate")).expect("microphone picker");
            assert!(mic.visible[3] + 1.0 >= mic.rect[3] && mic.rect[1] >= 0.0 && mic.rect[1]+mic.rect[3] <= size.1+1.0, "setup was not revealed: {size:?}: {:?} {:?}", mic.rect, mic.visible);
            assert!(!rt.state.bridge.service_pending());
            assert!(rt.state.service_ui.status.is_none());
        }
    }
    #[test]
    fn header_voice_pointer_setup_mute_and_unmute_use_fake_owned_host_only() {
        use dewpoint_voice::VoiceState;
        use engine_session::{EngineSession, ServiceShutdown};
        use std::time::{Duration, Instant};
        let (session, observed) = EngineSession::fake_service_fixture().unwrap();
        let (mut state, owner) = State::from_owned_session(session);
        state.live_launch = true;
        let mut rt = Runtime::new(state, view, (1180., 760.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        assert!(observed().is_empty());
        rt.click("header-voice-control");
        assert_eq!(rt.state.page, 6);
        assert!(observed().is_empty(), "opening setup must not start capture or enumerate devices");
        let wait = |rt: &mut Runtime<State>, desired: VoiceState| {
            let until = Instant::now() + Duration::from_secs(2);
            loop {
                rt.update(|s, _| { s.refresh(); });
                rt.frame(0.0);
                let status = rt.state.service_ui.status.as_ref().and_then(|h| h.voice_status.as_ref());
                if !rt.state.bridge.service_pending() && status.is_some_and(|v| v.state == desired) { return; }
                assert!(Instant::now() < until, "fake service receipt did not reach {desired}: {:?}", rt.state.service_ui.note);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        // The default Whisper action needs an AI setup job. Exercise a
        // completed synthetic setup receipt with the fake host only.
        rt.update(|s, tx| { s.poll_service_runtime(tx); });
        let until = Instant::now() + Duration::from_secs(2);
        while rt.state.bridge.service_pending() || rt.state.service_ui.status.is_none() {
            rt.update(|s,_| { s.refresh(); });
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        rt.frame(0.0);
        assert!(rt.find("service-voice-windows-fallback").is_none());
        let (_, y) = rt.find("service-voice-toggle").expect("Whisper voice entry visible from setup navigation");
        assert!(y < 760. && y >= 0.);
        rt.update(|s, tx| { s.install_voice_setup_fixture_for_header_test(); s.poll_service_runtime(tx); });
        wait(&mut rt, VoiceState::Listening);
        assert_eq!(observed(), ["voice-start"]);
        let rects = |rt: &Runtime<State>| {
            let els = rt.elements();
            ["topbar", "open-native-hud", "header-voice-control"].map(|key| {
                els.iter().find(|el| !el.exiting && el.key.as_deref() == Some(key)).unwrap().rect
            })
        };
        rt.frame(0.5);
        let before = rects(&rt);
        rt.update(|s,_| s.bridge.request_service(live_service_host_candidate::HostRequest::Poll).unwrap());
        rt.frame(0.6);
        rt.frame(0.8);
        let during = rects(&rt);
        assert_eq!(voice_header(&rt.state,false).title,"Mute", "{before:?} -> {during:?}");
        wait(&mut rt, VoiceState::Listening);
        for (a,b) in before.into_iter().flatten().zip(during.into_iter().flatten()) {
            assert!((a-b).abs()<0.1, "Background status poll moved toolbar controls {before:?} -> {during:?}");
        }
        assert_eq!(voice_header(&rt.state, true).action, VoiceHeaderAction::Mute(true));
        rt.click("header-voice-control");
        wait(&mut rt, VoiceState::Muted);
        assert_eq!(observed(), ["voice-start", "mute"]);
        assert_eq!(voice_header(&rt.state, true).action, VoiceHeaderAction::Mute(false));
        rt.click("header-voice-control");
        wait(&mut rt, VoiceState::Listening);
        assert_eq!(observed(), ["voice-start", "mute", "mute"]);
        assert!(rt.state.bridge.snapshot().device.is_none());
        drop(rt);
        assert_eq!(owner.shutdown(Duration::from_secs(2)).unwrap().services, ServiceShutdown::Verified);
        assert_eq!(observed(), ["voice-start", "mute", "mute", "voice-stop"]);
    }
    #[test]
    fn actual_hud_shared_window_opens_and_closes_in_headless_only() {
        let spec = AppSpec {
            on_key: Some(on_key),
            poll: Some(|s, _, _| s.refresh()),
            ..AppSpec::new("HUD test", (1440., 900.), State::default, view)
        };
        let mut rt = rune::App::new(spec).headless_runtime((1440., 900.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        assert!(rt.shared_window_keys().is_empty());
        rt.click("open-native-hud");
        assert!(rt.shared_window_keys().contains(&hud_native::HUD_KEY));
        assert!(rt.state.hud_lifecycle.wants_open());
        rt.click("open-native-hud");
        assert!(rt.shared_window_keys().is_empty());
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('h'),
            mods: rune::Mods {
                cmd: true,
                alt: true,
                ..Default::default()
            },
        });
        rt.frame(0.0);
        assert!(rt.shared_window_keys().contains(&hud_native::HUD_KEY));
        assert_eq!(
            rt.with_window(hud_native::HUD_KEY, |w| {
                w.frame(0.0);
                w.find("hud-card").is_some()
            }),
            Some(true)
        );
        let (x, y) = rt.find("open-native-hud").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.shared_window_keys().is_empty());
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
    #[test]
    fn actual_opacity_drag_changes_local_preview_and_owned_setting_only() {
        let mut rt = Runtime::new(
            State::default(),
            view,
            (1440., 1600.),
            rune::Env::new(true, 1.),
        );
        rt.frame(0.0);
        rt.click("nav-appearance");
        rt.frame(0.0);
        rt.click("appearance-glass");
        rt.frame(0.0);
        let (x, y) = rt.find("opacity-window-slider").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x - 240., y);
        rt.pointer_up(x - 240., y);
        rt.frame(0.0);
        assert!(rt.state.opacity_model.value(true) < 1.0);
        assert_eq!(rt.state.bridge.snapshot().settings.window_opacity, 1.0);
        assert!(rt.state.last_action.is_none());
        let (state, owner) = State::from_owned_session(
            engine_session::EngineSession::temporary_in_memory().unwrap(),
        );
        let mut rt = Runtime::new(state, view, (1440., 1600.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        rt.click("nav-appearance");
        rt.frame(0.0);
        rt.click("appearance-glass");
        rt.frame(0.0);
        let (x, y) = rt.find("opacity-window-slider").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x - 220., y);
        rt.pointer_up(x - 220., y);
        rt.frame(0.0);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            rt.update(|s, _| {
                s.refresh();
            });
            rt.frame(0.0);
            if rt.state.last_action.is_some() {
                break;
            }
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(rt.state.bridge.snapshot().settings.window_opacity < 1.0);
        assert_eq!(rt.state.bridge.snapshot().settings.hud_opacity, 1.0);
        assert!(matches!(
            rt.state.last_action.as_ref().unwrap().outcome,
            Ok(core_bridge::ActionOutcome::EngineAccepted)
        ));
        drop(rt);
        let _ = owner.shutdown(std::time::Duration::from_secs(2));
    }
}
#[cfg(test)]
mod glass_checks {
    use super::*;
    use rune::Runtime;

    #[test]
    fn navigation_and_content_cards_paint_bounded_glass() {
        let mut rt = Runtime::new(State::default(), view, (1180., 780.), rune::Env::new(true, 1.));
        rt.frame(0.);
        for key in ["nav-dashboard", "nav-profiles", "nav-settings", "nav-appearance"] {
            rt.click(key);
            rt.frame(0.016);
            let surface = |key| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap().rect;
            let mut chrome = vec![("sidebar", surface("sidebar")), ("topbar", surface("topbar"))];
            if key == "nav-settings" {
                chrome.push(("settings-navigation-chrome", surface("settings-navigation-chrome")));
            }
            if key == "nav-appearance" {
                rt.click("appearance-glass");
                rt.frame(0.2);
                chrome.push(("navigation-glass-sample", rt.elements().into_iter().find(|e|e.key.as_deref()==Some("navigation-glass-sample")).unwrap().rect));
            }
            let matches = |a:[f32;4], b:[f32;4]| a.iter().zip(b).all(|(x,y)| (*x-y).abs()<2.);
            let optics:Vec<_>=rt.instances().iter().filter(|q| glass_optics::is_panel_mark(q.effect_mark())).map(|q|q.rect).collect();
            for (name, bounds) in &chrome {
                assert!(optics.iter().any(|rect| matches(*rect,*bounds)), "{key}: missing {name} glass");
            }
            assert!(optics.iter().any(|rect| !chrome.iter().any(|(_,bounds)| matches(*rect,*bounds))), "{key}: missing content optics");
        }
    }

    #[test]
    fn liquid_material_choices_drive_actual_runtime_and_survive_navigation() {
        let mut rt = Runtime::new(State::default(), view, (1180., 780.), rune::Env::new(true, 1.));
        rt.frame(0.);
        rt.click("appearance-glass");rt.frame(0.);
        for (name,key) in [("Backdrop blur", rune::Key::Home), ("Glass tint", rune::Key::End), ("Reflections", rune::Key::Home)] {
            rt.focus_by_role("slider",name);
            rt.key(rune::KeyEvent{key, mods:rune::Mods::NONE});
            rt.frame(0.);
        }
        for key in ["nav-dashboard", "nav-appearance"] {
            rt.click(key); rt.frame(0.);
        }
        assert_eq!(rt.state.glass, glass_surface_candidate::Glass::from_levels([0,2,0]).with_value(1,100));
        assert_eq!(rt.state.glass.sigma(), 0.);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        let (x, y) = rt.find("glass-reset").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
        assert_eq!(rt.state.glass, glass_surface_candidate::Glass::DEFAULT);
    }

    #[test]
    fn malformed_glass_settings_never_enter_the_renderer() {
        use glass_surface_candidate::Glass;
        assert_eq!(Glass::decode("[1,2,0]").unwrap(), Glass::from_levels([1,2,0]));
        for bad in ["[3,0,0]", "[0,255,0]", "[-1,1,1]", "[]", "null"] {
            assert!(Glass::decode(bad).is_none());
        }
    }
}

#[cfg(test)]
mod refresh_tests;
