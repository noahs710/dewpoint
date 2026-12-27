use crate::palette;
use crate::shot;
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::codec::Rgb;
use dewpoint_core::curve::Curve;
use dewpoint_core::engine::{Engine, Op};
use dewpoint_core::profile::Profile;
use dewpoint_core::session::SessionRecord;
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, Frame, Id, Layout, Margin, Order, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;

const SIDEBAR_W: f32 = 244.0;
const TOPBAR_H: f32 = 84.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Dashboard,
    Curves,
    Profiles,
    Lantern,
    Sessions,
    Achievements,
    Settings,
    Appearance,
}

impl Tab {
    pub const ALL: [Tab; 8] = [Tab::Dashboard, Tab::Curves, Tab::Profiles, Tab::Lantern, Tab::Sessions, Tab::Achievements, Tab::Settings, Tab::Appearance];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Dashboard => "Control Deck",
            Tab::Curves => "Heat Curve Studio",
            Tab::Profiles => "Flash Profiles",
            Tab::Lantern => "Lantern & Mood Lights",
            Tab::Sessions => "Session History",
            Tab::Achievements => "Achievements",
            Tab::Settings => "Settings",
            Tab::Appearance => "Appearance",
        }
    }

    pub fn nav_title(self) -> &'static str {
        match self {
            Tab::Dashboard => "Control Deck",
            Tab::Curves => "Heat Curve Studio",
            Tab::Profiles => "Flash Profiles",
            Tab::Lantern => "Mood Lights",
            Tab::Sessions => "Session History",
            Tab::Achievements => "Achievements",
            Tab::Settings => "Settings",
            Tab::Appearance => "Appearance",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Tab::Dashboard => "Live chamber telemetry, quick controls and today's status",
            Tab::Curves => "Design, share and run dynamic temperature curves with the governor",
            Tab::Profiles => "Tune the four on-device heating profiles",
            Tab::Lantern => "Ambient light effects and device appearance",
            Tab::Sessions => "Every scored dab with its full telemetry trace",
            Tab::Achievements => "XP, levels and the milestones you have unlocked",
            Tab::Settings => "Device, API server, recording and data",
            Tab::Appearance => "Themes, window glass and HUD opacity",
        }
    }

    pub fn accent(self) -> Color32 {
        match self {
            Tab::Dashboard => primary(),
            Tab::Curves => iris(),
            Tab::Profiles => secondary(),
            Tab::Lantern => PINK,
            Tab::Sessions => primary(),
            Tab::Achievements => GOLD,
            Tab::Settings => SILVER,
            Tab::Appearance => secondary(),
        }
    }

    pub fn icon(self) -> &'static str {
        use egui_phosphor::regular as ph;
        match self {
            Tab::Dashboard => ph::GAUGE,
            Tab::Curves => ph::CHART_LINE_UP,
            Tab::Profiles => ph::SLIDERS,
            Tab::Lantern => ph::LIGHTBULB,
            Tab::Sessions => ph::CLOCK_COUNTER_CLOCKWISE,
            Tab::Achievements => ph::TROPHY,
            Tab::Settings => ph::GEAR_SIX,
            Tab::Appearance => ph::PALETTE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionFilter {
    All,
    Profile,
    Curve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AchFilter {
    All,
    Category(dewpoint_core::achievements::Category),
}

pub struct CurveEditor {
    pub curve: Curve,
    pub selected_kf: usize,
    pub is_new: bool,
}

pub struct Toast {
    pub msg: String,
    pub color: Color32,
    pub born: f64,
}

// Exact device identity for a profile-save acknowledgement, including the
// same-connection epoch so a reconnect cannot rebase a draft from an old device.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ProfileConnectionKey {
    id: String,
    serial: String,
    family: dewpoint_core::fields::Family,
    epoch: u64,
}

fn profile_connection_key(snap: &Snapshot) -> Option<ProfileConnectionKey> {
    if snap.connection.status != ConnStatus::Connected { return None; }
    let dev = snap.device.as_ref()?;
    Some(ProfileConnectionKey { id: snap.connection.device_id.clone()?, serial: dev.serial.clone(), family: dev.family, epoch: snap.live.temp_display_epoch? })
}

struct ProfileSaveAck {
    key: ProfileConnectionKey,
    submitted: Profile,
    result: Result<Profile, String>,
}

fn profile_save_can_rebase(submitted: &Profile, draft: Option<&Profile>, canonical: &Profile, latest: Option<&Profile>) -> bool {
    canonical.slot == submitted.slot && draft == Some(submitted) && latest == Some(canonical)
}

pub struct DabApp {
    pub engine: Engine,
    pub snap_rx: watch::Receiver<Arc<Snapshot>>,
    pub snap: Arc<Snapshot>,
    pub tab: Tab,
    pub err_rx: Receiver<String>,
    pub err_tx: Sender<String>,
    pub toasts: Vec<Toast>,
    pub show_connect: bool,
    pub palette_open: bool,
    pub palette_query: String,
    pub palette_sel: usize,
    pub shortcuts_open: bool,
    pub started: Instant,
    pub ctx: Option<egui::Context>,
    pub brightness_draft: Option<u8>,

    // Dashboard
    pub dash_temp: f64,
    pub dash_temp_base: Option<(String, u8, f64)>,

    // Curves
    pub curve_editor: Option<CurveEditor>,
    pub selected_curve: String,
    pub curve_drag: Option<usize>,
    pub show_import: bool,
    pub import_code: String,
    pub import_error: String,
    pub share_popup: Option<(String, String)>,
    pub new_kf_interp: dewpoint_core::curve::Interp,

    // Profiles
    pub profile_drafts: Vec<Profile>,
    pub profile_base: Vec<Profile>,
    pub profiles_key: Option<String>,
    pub(crate) profile_saving: Option<u8>,
    profile_save_tx: Sender<ProfileSaveAck>,
    profile_save_rx: Receiver<ProfileSaveAck>,

    // Lantern
    pub color_draft: Option<Rgb>,

    // Sessions
    pub session_filter: SessionFilter,
    pub selected_session: Option<String>,
    pub session_detail: Option<SessionRecord>,
    pub session_detail_for: Option<String>,

    // Achievements
    pub ach_filter: AchFilter,

    // Settings
    pub settings_name: String,
    pub settings_port: String,
    pub settings_seen: bool,
    pub confirm_clear: bool,

    // Misc
    pub live_display: f32,
    pub shot: Option<shot::ShotDriver>,
    pub tray: Option<crate::tray::TrayHandle>,
    pub tray_rx: Option<std::sync::mpsc::Receiver<crate::tray::TrayEvent>>,
    pub quit_requested: bool,
    pub tray_tip: String,
    pub hud_open: bool,
    voice_prompt: bool,
    prompt_input: Option<String>,
    pub(crate) voice_input_pending: bool,
    voice_online: bool,
    pub(crate) voice_inputs: Vec<dewpoint_voice::InputDevice>,
    pub(crate) voice_input: Option<String>,
    pub voice: Option<dewpoint_voice::VoiceEngine>,
    pub voice_cmds: Option<tokio::sync::broadcast::Receiver<dewpoint_voice::VoiceEvent>>,
    pub voice_status: Option<dewpoint_voice::VoiceStatus>,
}

impl DabApp {
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Engine) -> Self {
        crate::theme::install(&cc.egui_ctx);
        let (err_tx, err_rx) = std::sync::mpsc::channel();
        let (profile_save_tx, profile_save_rx) = std::sync::mpsc::channel();
        let snap_rx = engine.subscribe();
        let snap = engine.snapshot();
        let shot = shot::ShotDriver::from_env();

        // Wake the UI whenever the engine publishes a new snapshot.
        {
            let mut rx = engine.subscribe();
            let ctx = cc.egui_ctx.clone();
            tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    ctx.request_repaint();
                }
            });
        }

        // Wake on early raw temperature updates independently of the full snapshot.
        {
            let mut rx = engine.subscribe_display_temperature();
            let ctx = cc.egui_ctx.clone();
            tokio::spawn(async move {
                while rx.changed().await.is_ok() { ctx.request_repaint(); }
            });
        }

        let profile_drafts: Vec<Profile> = snap.profiles.clone();
        let settings_name = snap.device.as_ref().map(|d| d.device_name.clone()).unwrap_or_default();
        let settings_port = snap.settings.api_port.to_string();
        // Spawn the system tray unless we are running the screenshot harness.
        let in_harness = std::env::var("DEWPOINT_SHOTS_DIR").ok().filter(|s| !s.trim().is_empty()).is_some();
        let no_tray = std::env::var("DEWPOINT_NO_TRAY").map(|v| v != "0").unwrap_or(false);
        let (tray_handle, tray_rx) = if in_harness || no_tray {
            (None, None)
        } else {
            match crate::tray::spawn() {
                Ok((h, rx)) => (Some(h), Some(rx)),
                Err(e) => {
                    tracing::warn!("system tray unavailable: {e}");
                    (None, None)
                }
            }
        };
        if !in_harness && snap.settings.onboarding_done && snap.settings.startup_device.is_some() {
            engine.post(Op::StartupScan);
        }
        let voice_inputs = dewpoint_voice::input_devices();
        let voice_input = snap.settings.voice_input.as_ref().map(|v| v.id.clone());
        let mut app = Self {
            engine,
            snap_rx,
            snap: snap.clone(),
            tab: Tab::Dashboard,
            err_rx,
            err_tx,
            toasts: Vec::new(),
            show_connect: false,
            palette_open: false,
            palette_query: String::new(),
            palette_sel: 0,
            shortcuts_open: false,
            started: Instant::now(),
            ctx: None,
            brightness_draft: None,
            dash_temp: 485.0,
            dash_temp_base: None,
            curve_editor: None,
            selected_curve: "step-down".to_string(),
            curve_drag: None,
            show_import: false,
            import_code: String::new(),
            import_error: String::new(),
            share_popup: None,
            new_kf_interp: dewpoint_core::curve::Interp::Smooth,
            profile_base: snap.profiles.clone(),
            profile_drafts,
            profiles_key: None,
            profile_saving: None,
            profile_save_tx,
            profile_save_rx,
            color_draft: None,
            session_filter: SessionFilter::All,
            selected_session: None,
            session_detail: None,
            session_detail_for: None,
            ach_filter: AchFilter::All,
            settings_name,
            settings_port,
            settings_seen: true,
            confirm_clear: false,
            live_display: 0.0,
            shot,
            tray: tray_handle,
            tray_rx,
            quit_requested: false,
            tray_tip: String::new(),
            hud_open: std::env::var("DEWPOINT_START_HUD").map(|v| v != "0").unwrap_or(false),
            voice_prompt: false,
            prompt_input: None,
            voice_input_pending: false,
            voice_online: false,
            voice_inputs,
            voice_input,
            voice: None,
            voice_cmds: None,
            voice_status: None,
        };
        app.snap = snap;
        app.sync_state(&cc.egui_ctx);
        app
    }

    pub fn cmd(&self, op: Op) {
        let engine = self.engine.clone();
        let tx = self.err_tx.clone();
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            if let Err(e) = engine.call(op).await {
                let _ = tx.send(dewpoint_core::engine::friendly_error(&e));
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    /// Save one flash draft and acknowledge the *canonical* profile published
    /// by the engine. The unsanitized submitted draft is retained for exact
    /// edit-generation comparison; a failed or superseded save never clears it.
    pub(crate) fn save_profile_draft(&mut self, submitted: Profile, payload: Profile) {
        if self.profile_saving.is_some() || self.snap.live.heating || self.snap.live.state.is_heating() || self.snap.session.active || self.snap.curve_run.is_some() { return; }
        let Some(key) = profile_connection_key(&self.snap) else {
            self.toast("Device identity is not ready; a verified connection is required for flash saves.", RED);
            return;
        };
        if payload.slot != submitted.slot || payload.slot >= 4 { return; }
        self.profile_saving = Some(payload.slot);
        let engine = self.engine.clone();
        let tx = self.profile_save_tx.clone();
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            let result = match engine.call(Op::SaveProfile { profile: payload }).await {
                Err(e) => Err(dewpoint_core::engine::friendly_error(&e)),
                Ok(()) => {
                    let snap = engine.snapshot();
                    if profile_connection_key(&snap).as_ref() == Some(&key) {
                        snap.profiles.iter().find(|p| p.slot == submitted.slot).cloned()
                            .ok_or_else(|| "Profile saved, but canonical slot readback is unavailable. Refresh before further editing.".to_owned())
                    } else {
                        Err("Connection changed before save confirmation; draft retained.".into())
                    }
                }
            };
            let _ = tx.send(ProfileSaveAck { key, submitted, result });
            if let Some(ctx) = ctx { ctx.request_repaint(); }
        });
    }

    fn poll_profile_save(&mut self) {
        let acks: Vec<_> = self.profile_save_rx.try_iter().collect();
        for ack in acks {
            if self.profile_saving != Some(ack.submitted.slot) { continue; }
            self.profile_saving = None;
            let latest = self.engine.snapshot();
            if profile_connection_key(&latest).as_ref() != Some(&ack.key) { continue; }
            let slot = ack.submitted.slot as usize;
            match ack.result {
                Err(err) => self.toast(err, RED),
                Ok(canonical) => {
                    if profile_save_can_rebase(&ack.submitted, self.profile_drafts.get(slot), &canonical, latest.profiles.iter().find(|p| p.slot == ack.submitted.slot)) {
                        self.profile_drafts[slot] = canonical;
                        self.toast("Profile saved to flash.", GREEN);
                    } else {
                        self.toast("Profile saved; newer draft edits retained.", GREEN);
                    }
                }
            }
        }
    }

    pub fn toast(&mut self, msg: impl Into<String>, color: Color32) {
        self.toasts.push(Toast { msg: msg.into(), color, born: self.now() });
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
    }

    pub fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn connected(&self) -> bool {
        self.snap.connection.status == ConnStatus::Connected && self.snap.device.is_some()
    }

    /// Display-only, epoch-matched, real temperature; never drives controls.
    pub(crate) fn display_temperature_f(&self) -> Option<f64> {
        let live = &self.snap.live;
        self.engine.display_temperature_state().visible(
            self.connected(), live.temp_display_epoch, live.temp_display_sequence, Instant::now(),
        ).map(|sample| sample.temp_f)
    }

    fn pump(&mut self, ctx: &egui::Context) {
        self.poll_tray(ctx);
        if self.snap_rx.has_changed().unwrap_or(false) {
            self.snap = self.snap_rx.borrow_and_update().clone();
        }
        let errs: Vec<String> = self.err_rx.try_iter().collect();
        for e in errs {
            self.toast(e, RED);
        }
        let now = self.now();
        self.toasts.retain(|t| now - t.born < 5.0);

        self.sync_state(ctx);
        self.poll_profile_save();
        if self.shot.is_some() {
            shot::advance(self, ctx);
        }
        if self.hud_open || self.tab == Tab::Lantern || self.shot.is_some() || !self.toasts.is_empty() || self.snap.live.heating {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    pub fn enable_voice(&mut self) {
        if std::env::var("DEWPOINT_NO_VOICE").is_ok_and(|v| v != "0") {
            self.toast("Voice control disabled by DEWPOINT_NO_VOICE", GOLD);
            return;
        }
        self.prompt_input = self.voice_input.clone();
        self.voice_prompt = true;
    }

    fn microphone_prompt(&mut self, ctx: &egui::Context) {
        if self.voice_input_pending && self.voice.as_ref().is_some_and(|v| !v.is_muted()) {
            self.start_voice();
        }
        if !self.voice_prompt { return; }
        let mut picked = self.prompt_input.take();
        let mut online = self.voice_online;
        let mut allow = false;
        let mut cancel = false;
        let mut refresh = false;

        egui::Modal::new(Id::unique("mic_permission")).frame(sheet_frame(24)).show(ctx, |ui| {
            ui.set_width(414.0_f32.min(ui.available_width()));
            ui.spacing_mut().item_spacing.y = 12.;
            ui.label(RichText::new("Allow microphone access?").font(inter_semi(21.)).color(TEXT));
            ui.label("Dewpoint listens for commands on the microphone you choose below, including while in the tray. Voice commands can start heating. Mute or turn voice off to release the mic.");
            refresh = self.voice_picker(ui, "mic_prompt_input", &mut picked);
            if self.voice_inputs.is_empty() {
                ui.label(RichText::new("No microphones found. Connect one, then press Refresh.").color(GOLD));
            }
            ui.checkbox(&mut online, "Allow free-form dictation");
            ui.label(RichText::new(if online && picked.is_none() { "Windows may send speech to Microsoft. Local commands are used if dictation is unavailable." } else if online { "This input uses the desktop speech recognizer. Fixed commands stay available." } else { "Fixed commands run on this PC. Try saying open curves." }).color(MUTED));
            if button(ui, "Allow for this launch", Btn::Primary, 0.).clicked() {
                allow = true;
            }
            if button(ui, "Cancel", Btn::Ghost, 0.).clicked() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            }
        });
        self.voice_online = online;
        if cancel {
            self.voice_prompt = false;
        } else if allow {
            self.voice_prompt = false;
            self.persist_voice_input(picked);
            self.start_voice();
        } else {
            self.prompt_input = picked;
            if refresh { self.refresh_voice_inputs(); }
        }
    }

    pub(crate) fn voice_picker(&self, ui: &mut egui::Ui, salt: &str, picked: &mut Option<String>) -> bool {
        let choices = self.voice_choice_list(picked);
        let selected = choices.iter().find(|(id, _)| id == picked)
            .map_or("Windows default", |(_, label)| label.as_str());
        let refresh = ui.horizontal(|ui| {
            ui.label(RichText::new("Microphone").font(inter_semi(11.5)).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                button_sized(ui, "Refresh", Btn::Ghost, 0., 26.).clicked()
            }).inner
        }).inner;
        egui::ComboBox::from_id_salt(salt)
            .width(ui.available_width())
            .truncate()
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                for (id, label) in &choices {
                    ui.selectable_value(picked, id.clone(), label).on_hover_text(label);
                }
            }).response.on_hover_text(selected);
        refresh
    }

    fn voice_choice_list(&self, current: &Option<String>) -> Vec<(Option<String>, String)> {
        let mut choices: Vec<(Option<String>, String)> = vec![(None, "Windows default".to_string())];
        for device in &self.voice_inputs {
            let label = if device.is_default { format!("{} (Windows default)", device.name) } else { device.name.clone() };
            choices.push((Some(device.id.clone()), label));
        }
        if let Some(id) = current {
            if !choices.iter().any(|(choice, _)| choice.as_deref() == Some(id.as_str())) {
                let name = self.snap.settings.voice_input.as_ref().filter(|v| &v.id == id).map(|v| v.name.clone()).unwrap_or_else(|| "Saved microphone".to_string());
                choices.push((Some(id.clone()), format!("{name} (not connected)")));
            }
        }
        choices
    }

    pub(crate) fn refresh_voice_inputs(&mut self) {
        self.voice_inputs = dewpoint_voice::input_devices();
        if self.voice_inputs.is_empty() {
            self.toast("No microphones found. Connect one and refresh.", GOLD);
        }
    }

    pub(crate) fn persist_voice_input(&mut self, id: Option<String>) {
        if self.voice_input == id { return; }
        self.voice_input = id;
        let saved = self.voice_input.as_ref().and_then(|id| self.voice_inputs.iter().find(|d| &d.id == id)).map(|d| dewpoint_core::store::VoiceInput { id: d.id.clone(), name: d.name.clone() });
        self.cmd(Op::UpdateSettings(Box::new(dewpoint_core::engine::SettingsPatch { voice_input: Some(saved), ..Default::default() })));
    }

    pub(crate) fn set_voice_input(&mut self, id: Option<String>) {
        if self.voice_input == id { return; }
        self.persist_voice_input(id);
        if let Some(voice) = &self.voice {
            if voice.is_muted() {
                self.voice_input_pending = true;
            } else {
                self.start_voice();
            }
        }
    }

    // Keep the old owner alive and discard buffered commands on a stop request.
    // A timeout/error must not open a second recognizer on microphone reconfiguration.
    fn stop_voice_checked(&mut self)->bool {
        self.voice_cmds=None;
        if let Some(previous)=&self.voice {
            let receipt=previous.stop_checked();
            if !receipt.verified_released(){
                self.voice_status=Some(previous.status());
                self.toast("Microphone release is unconfirmed. Retry turning voice off before restarting.",GOLD);
                return false;
            }
        }
        self.voice=None;
        self.voice_status=None;
        true
    }

    pub(crate) fn start_voice(&mut self) {
        self.voice_input_pending = false;
        if !self.stop_voice_checked(){return;}
        let engine = dewpoint_voice::VoiceEngine::start_with_device(self.voice_online, self.voice_input.clone());
        self.voice_cmds = Some(engine.subscribe_commands());
        self.voice_status = Some(engine.status());
        self.voice = Some(engine);
        self.toast("Checking microphone access...", secondary());
    }

    pub fn disable_voice(&mut self) {
        self.voice_input_pending = false;
        if !self.stop_voice_checked(){return;}
        self.toast("Voice control off", MUTED);
    }

    fn poll_voice(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(rx) = self.voice_cmds.as_mut() {
            loop {
                match rx.try_recv() {
                    Ok(ev) => events.push(ev),
                    Err(tokio::sync::broadcast::error::TryRecvError::Empty)
                    | Err(tokio::sync::broadcast::error::TryRecvError::Closed) => break,
                    Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                }
            }
        }
        for ev in events {
            self.handle_voice(ev, ctx);
        }
        if let Some(engine) = &self.voice {
            let st = engine.status();
            let active = matches!(
                st.state,
                dewpoint_voice::VoiceState::Listening | dewpoint_voice::VoiceState::Starting
            );
            if self.voice_status.as_ref().is_none_or(|old| old.state != st.state) {
                use dewpoint_voice::VoiceState::*;
                match st.state {
                    Listening => self.toast("Listening. Try saying \"open curves\".", GREEN),
                    PermissionDenied | NoMic | Unsupported | Error => {
                        self.tab = Tab::Settings;
                        self.toast(st.detail.clone(), GOLD);
                    }
                    _ => {}
                }
            }
            self.voice_status = Some(st);
            if active {
                ctx.request_repaint_after(Duration::from_millis(160));
            }
        }
    }

    fn handle_voice(&mut self, ev: dewpoint_voice::VoiceEvent, ctx: &egui::Context) {
        use dewpoint_voice::VoiceCommand as V;
        let cmd = ev.command.clone();
        let label = dewpoint_voice::command_label(&cmd);
        match cmd {
            V::StartSession => {
                if !self.connected() {
                    self.toast("No device connected", GOLD);
                    return;
                }
                self.cmd(Op::Start { slot: self.snap.active_slot });
            }
            V::StopSession => {
                if self.snap.curve_run.is_some() {
                    self.cmd(Op::StopCurve);
                } else {
                    self.cmd(Op::Stop);
                }
            }
            V::Boost => self.cmd(Op::Boost),
            V::AddTemp(d) => self.cmd(Op::AddTemp { delta_f: d }),
            V::AddTime(d) => self.cmd(Op::AddTime { delta_s: d }),
            V::SetTemp(temp_f) => {
                if self.snap.live.heating {
                    self.toast("Setpoint is locked while heating. Say \"add ten degrees\" or \"boost\".", GOLD);
                    return;
                }
                if !self.connected() {
                    self.toast("No device connected", GOLD);
                    return;
                }
                self.cmd(Op::QuickTemp { temp_f: temp_f.clamp(400.0, 644.0) });
            }
            V::SetTime(s) => {
                if !self.snap.session.active {
                    self.toast("Start a session first to change its time", GOLD);
                    return;
                }
                let delta = s.clamp(15.0, 120.0) - self.snap.session.planned_s;
                self.cmd(Op::AddTime { delta_s: delta });
            }
            V::SelectSlot(slot) => self.cmd(Op::SelectSlot { slot: slot.min(3) }),
            V::RunCurve(name) => {
                let wanted: Option<String> = match name {
                    Some(q) => {
                        let q = q.to_lowercase();
                        let words: Vec<&str> = q.split_whitespace().collect();
                        self.snap
                            .curves
                            .iter()
                            .find(|c| {
                                let hay = format!("{} {}", c.name, c.id).to_lowercase();
                                !words.is_empty() && words.iter().all(|w| hay.contains(w))
                            })
                            .map(|c| c.id.clone())
                    }
                    None => {
                        if self.snap.curves.iter().any(|c| c.id == self.selected_curve) {
                            Some(self.selected_curve.clone())
                        } else {
                            self.snap.curves.first().map(|c| c.id.clone())
                        }
                    }
                };
                match wanted {
                    Some(id) => {
                        self.tab = Tab::Curves;
                        self.selected_curve = id.clone();
                        self.curve_editor = None;
                        self.cmd(Op::RunCurve { id });
                    }
                    None => {
                        self.toast("No curve matches that name", GOLD);
                        return;
                    }
                }
            }
            V::StopCurve => self.cmd(Op::StopCurve),
            V::LanternOn => {
                use dewpoint_core::lantern::LanternKind;
                let kind = self.snap.led.kind.or(self.snap.lantern.kind).unwrap_or(LanternKind::Static);
                self.cmd(Op::LanternStartWith {
                    kind,
                    color: self.snap.led.color,
                    params: self.snap.led.params.clone(),
                });
            }
            V::LanternOff => self.cmd(Op::LanternStop),
            V::LanternSelect(effect) => {
                use dewpoint_core::lantern::LanternKind;
                let key = effect.trim().to_lowercase();
                let kind = match key.as_str() {
                    "candle" | "candle flicker" | "flicker" | "candlelight" => Some(LanternKind::Flicker),
                    "night" | "night light" | "nightlight" | "night_light" => Some(LanternKind::NightLight),
                    "rainbow" | "rainbow flow" => Some(LanternKind::Rainbow),
                    "fire works" | "firework" | "fireworks" => Some(LanternKind::Fireworks),
                    "shooting star" | "meteors" | "meteor" => Some(LanternKind::Meteor),
                    "wave" | "waves" | "tidal" | "tide" => Some(LanternKind::Tide),
                    "sparkle" | "sparkles" | "shimmer" | "glitter" => Some(LanternKind::Glitter),
                    other => LanternKind::from_id(&other.replace(' ', "_")),
                };
                match kind {
                    Some(k) => {
                        self.cmd(Op::LanternStartWith {
                            kind: k,
                            color: self.snap.led.color,
                            params: self.snap.led.params.clone(),
                        });
                    }
                    None => {
                        self.toast(format!("Unknown lantern effect: {}", effect), GOLD);
                        return;
                    }
                }
            }
            V::SetBrightness(value) => self.cmd(Op::SetBrightness { value: value.clamp(38, 255) }),
            V::BrightnessUp => {
                let value = (self.snap.led.brightness as i32 + 20).clamp(38, 255) as u8;
                self.cmd(Op::SetBrightness { value });
            }
            V::BrightnessDown => {
                let value = (self.snap.led.brightness as i32 - 20).clamp(38, 255) as u8;
                self.cmd(Op::SetBrightness { value });
            }
            V::LedSpeedUp => {
                let mut params = self.snap.led.params.clone();
                params.speed = (params.speed * 1.25).clamp(0.25, 3.0);
                self.cmd(Op::SetLedParams { params });
            }
            V::LedSpeedDown => {
                let mut params = self.snap.led.params.clone();
                params.speed = (params.speed / 1.25).clamp(0.25, 3.0);
                self.cmd(Op::SetLedParams { params });
            }
            V::RunLedShow(name) => {
                let shows = &self.snap.led.shows;
                let wanted: Option<String> = match name.as_deref() {
                    Some(q) => {
                        let want = q.trim().to_lowercase();
                        let norm = want.replace(' ', "-");
                        let compact = want.replace([' ', '_', '-'], "");
                        let exact = shows.iter().find(|s| {
                            let id = s.id.to_lowercase();
                            let nm = s.name.to_lowercase();
                            id == want
                                || nm == want
                                || id == norm
                                || nm.replace(' ', "-") == norm
                                || id.replace(['_', '-'], "") == compact
                                || nm.replace(' ', "") == compact
                        });
                        let words: Vec<&str> = want.split_whitespace().collect();
                        let fuzzy = shows.iter().find(|s| {
                            let id = s.id.to_lowercase();
                            let nm = s.name.to_lowercase();
                            let nm_dash = nm.replace(' ', "-");
                            !norm.is_empty() && (id.contains(&norm) || id.contains(&want) || nm.contains(&want) || nm_dash.contains(&norm))
                        });
                        let all_words = shows.iter().find(|s| {
                            if words.is_empty() {
                                return false;
                            }
                            let hay = format!("{} {}", s.id, s.name).to_lowercase();
                            let hay_dash = hay.replace(' ', "-");
                            words.iter().all(|w| hay.contains(w) || hay_dash.contains(&w.replace(' ', "-")))
                        });
                        exact.or(fuzzy).or(all_words).map(|s| s.id.clone())
                    }
                    None => shows.first().map(|s| s.id.clone()),
                };
                match wanted {
                    Some(id) => self.cmd(Op::RunLedShow { id }),
                    None => {
                        let msg = match name {
                            Some(q) => format!("No LED show matches \"{}\"", short(&q, 30)),
                            None => "No LED shows available".to_string(),
                        };
                        self.toast(msg, GOLD);
                        return;
                    }
                }
            }
            V::StopLedShow => self.cmd(Op::StopLedShow),
            V::AutoSessionGlow(on) => self.cmd(Op::SetAutoSessionLed { on }),
            V::SetPalette(id) => {
                let variants = |text: &str| -> Vec<String> {
                    let low = text.trim().to_lowercase();
                    vec![
                        low.clone(),
                        low.replace(' ', "_"),
                        low.replace(' ', "-"),
                        low.replace(' ', ""),
                        low.replace([' ', '_', '-'], ""),
                    ]
                };
                let wanted = variants(&id);
                let found = self.snap.led.palettes.iter().find(|p| {
                    let pid = variants(&p.id);
                    let pname = variants(&p.name);
                    wanted.iter().any(|w| !w.is_empty() && (pid.contains(w) || pname.contains(w)))
                });
                match found {
                    Some(p) => {
                        let mut params = self.snap.led.params.clone();
                        params.palette = Some(p.id.clone());
                        self.cmd(Op::SetLedParams { params });
                    }
                    None => {
                        self.toast(format!("Unknown palette: {}", id), GOLD);
                        return;
                    }
                }
            }
            V::Scan => {
                self.show_connect = true;
                if !self.snap.scan.scanning {
                    self.cmd(Op::Scan);
                }
            }
            V::Disconnect => self.cmd(Op::Disconnect),
            V::OpenTab(name) => {
                let n = name.to_lowercase();
                self.tab = if n.contains("dash") || n.contains("control") || n.contains("deck") || n.contains("home") {
                    Tab::Dashboard
                } else if n.contains("curve") {
                    Tab::Curves
                } else if n.contains("profile") || n.contains("flash") {
                    Tab::Profiles
                } else if n.contains("lantern") || n.contains("mood") || n.contains("light") {
                    Tab::Lantern
                } else if n.contains("session") || n.contains("history") {
                    Tab::Sessions
                } else if n.contains("achiev") || n.contains("badge") {
                    Tab::Achievements
                } else if n.contains("appearance") || n.contains("theme") {
                    Tab::Appearance
                } else {
                    Tab::Settings
                };
            }
            V::OpenHud => self.hud_open = true,
            V::CloseHud => self.hud_open = false,
            V::MoveHud(pos) => {
                self.hud_open = true;
                crate::hud::request_position(pos);
            }
            V::ShowScores => {
                self.hud_open = true;
                if !self.snap.settings.live_scoring {
                    self.cmd(Op::UpdateSettings(Box::new(dewpoint_core::engine::SettingsPatch {
                        live_scoring: Some(true),
                        ..Default::default()
                    })));
                }
            }
            V::PowerOff => self.cmd(Op::PowerOff),
            V::Sleep => self.cmd(Op::Sleep),
            V::Mute => {
                if let Some(v) = &self.voice {
                    v.set_muted(true);
                    self.voice_status = Some(v.status());
                }
            }
            V::Unmute => {
                if let Some(v) = &self.voice {
                    v.set_muted(false);
                    self.voice_status = Some(v.status());
                }
            }
        }
        self.toast(format!("Voice: {} (\"{}\")", label, short(&ev.phrase, 40)), secondary());
        ctx.request_repaint();
    }

    fn poll_tray(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(rx) = &self.tray_rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
        }
        for ev in events {
            match ev {
                crate::tray::TrayEvent::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                }
                crate::tray::TrayEvent::ToggleHud => {
                    self.hud_open = !self.hud_open;
                    ctx.request_repaint();
                }
                crate::tray::TrayEvent::Quit => {
                    self.quit_requested = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn update_tray_tip(&mut self) {
        let Some(handle) = &self.tray else { return };
        let tip = match (&self.snap.device, self.snap.connection.status) {
            (Some(d), ConnStatus::Connected) => {
                let l = &self.snap.live;
                format!("Dewpoint - {} · {:.0}°F · {}", d.name, l.temp_f, l.state.label())
            }
            _ => "Dewpoint - not connected".to_string(),
        };
        if tip != self.tray_tip {
            self.tray_tip = tip.clone();
            handle.set_tooltip(&tip);
        }
    }

    fn sync_state(&mut self, _ctx: &egui::Context) {
        let snap = self.snap.clone();
        // Curves selection
        if !snap.curves.iter().any(|c| c.id == self.selected_curve) {
            self.selected_curve = snap.curves.first().map(|c| c.id.clone()).unwrap_or_default();
        }
        if self.curve_editor.is_some() && snap.curve_run.is_some() {
            // If the curve started running while editing, drop the editor so the live view is shown.
            self.curve_editor = None;
        }
        // Profiles drafts
        let key = snap.device.as_ref().map(|d| format!("{}|{}", d.serial, d.family.label()));
        if key != self.profiles_key || snap.profiles.len() != 4 {
            self.profiles_key = key;
            self.profile_base = snap.profiles.clone();
            self.profile_drafts = snap.profiles.clone();
        } else if snap.profiles != self.profile_base {
            for i in 0..4 {
                if self.profile_drafts.get(i) == self.profile_base.get(i) {
                    if let Some(p) = snap.profiles.get(i) {
                        self.profile_drafts[i] = p.clone();
                    }
                }
            }
            self.profile_base = snap.profiles.clone();
        }
        // Dashboard temp draft
        if let Some(dev) = &snap.device {
            let slot = snap.active_slot.unwrap_or(0) as usize;
            if let Some(p) = snap.profiles.get(slot) {
                let k = (dev.serial.clone(), slot as u8, p.temp_f);
                if self.dash_temp_base.as_ref() != Some(&k) {
                    self.dash_temp_base = Some(k);
                    self.dash_temp = p.temp_f;
                }
            }
        } else {
            self.dash_temp_base = None;
        }
        // Lantern color ack
        if let Some(d) = self.color_draft {
            if snap.lantern.color == d {
                self.color_draft = None;
            }
        }
        // Settings inputs
        if !self.settings_seen {
            self.settings_seen = true;
            self.settings_port = snap.settings.api_port.to_string();
        }
        if let Some(dev) = &snap.device {
            let key_changed = self.settings_name != dev.device_name && self.settings_name.is_empty();
            if key_changed || self.settings_name == "__stale__" {
                self.settings_name = dev.device_name.clone();
            }
        }
        // Session selection
        let filtered: Vec<SessionRecord> = Vec::new();
        let _ = filtered;
        let ids: Vec<String> = snap
            .sessions
            .iter()
            .filter(|s| match self.session_filter {
                SessionFilter::All => true,
                SessionFilter::Profile => s.kind == dewpoint_core::scoring::SessionKind::Profile,
                SessionFilter::Curve => s.kind == dewpoint_core::scoring::SessionKind::Curve,
            })
            .map(|s| s.id.clone())
            .collect();
        let valid = self.selected_session.as_ref().map(|id| ids.contains(id)).unwrap_or(false);
        if !valid {
            self.selected_session = ids.first().cloned();
        }
        if self.session_detail_for != self.selected_session {
            self.session_detail_for = self.selected_session.clone();
            self.session_detail = self.selected_session.as_ref().and_then(|id| self.engine.session_detail(id));
        }
        // Brightness draft ack
        if let Some(b) = self.brightness_draft {
            if snap.device.as_ref().map(|d| d.brightness) == Some(b) {
                self.brightness_draft = None;
            }
        }
    }

    // ---------------------------------------------------------------- chrome

    fn sidebar(&mut self, ui: &mut Ui) {
        let panel = ui.max_rect();
        {
            let p = ui.painter();
            // Soft drop shadow under the floating slab.
            p.rect_filled(
                Rect::from_min_max(egui::pos2(panel.left() + 6.0, panel.top() + 10.0), egui::pos2(panel.right() - 6.0, panel.bottom() + 4.0)),
                CornerRadius::same(28),
                Color32::from_black_alpha(64),
            );
            // Dark frosted slab: the aurora wallpaper glows through from behind.
            let cr = CornerRadius::same(28);
            p.rect_filled(panel, cr, Color32::from_rgba_unmultiplied(9, 11, 23, 148));
            let sheen = Rect::from_min_max(egui::pos2(panel.left() + 1.0, panel.top() + 1.0), egui::pos2(panel.right() - 1.0, panel.top() + 108.0));
            p.rect_filled(sheen, CornerRadius { nw: 27, ne: 27, sw: 20, se: 20 }, alpha(Color32::WHITE, 0.05));
            p.rect_stroke(panel, cr, Stroke::new(1.0, alpha(Color32::WHITE, 0.11)), StrokeKind::Inside);
            p.line_segment(
                [egui::pos2(panel.left() + 26.0, panel.top() + 1.5), egui::pos2(panel.right() - 26.0, panel.top() + 1.5)],
                Stroke::new(1.0, alpha(Color32::WHITE, 0.24)),
            );
        }
        let content = panel.shrink2(Vec2::new(12.0, 14.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(content).layout(Layout::top_down(Align::Min)), |ui| {
            self.sidebar_content(ui, content);
        });
    }

    fn sidebar_content(&mut self, ui: &mut Ui, content: Rect) {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);

        // Brand
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(44.0, 44.0), Sense::hover());
            {
                let p = ui.painter();
                radial_glow(p, rect.center() + Vec2::new(7.0, 9.0), 40.0, secondary(), 0.30);
                p.rect_filled(rect.expand(3.0), CornerRadius::same(17), alpha(primary(), 0.10));
                p.rect_filled(rect, CornerRadius::same(14), mix(primary(), secondary(), 0.30));
                let sheen = Rect::from_min_max(rect.min + Vec2::new(3.0, 2.0), egui::pos2(rect.max.x - 3.0, rect.center().y));
                p.rect_filled(sheen, CornerRadius::same(11), alpha(Color32::WHITE, 0.26));
                p.rect_stroke(rect, CornerRadius::same(14), Stroke::new(1.0, alpha(Color32::WHITE, 0.38)), StrokeKind::Inside);
                p.text(rect.center(), Align2::CENTER_CENTER, egui_phosphor::fill::FLAME, icon_fill(25.0), INK);
            }
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 1.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 0.0);
                    ui.label(RichText::new("DEWPOINT").font(sg_bold(21.0)).color(TEXT));
                    ui.label(RichText::new("v1").font(mono_bold(9.5)).color(primary()));
                });
                ui.label(RichText::new("PUFFCO CONTROL DECK").font(inter_med(8.5)).color(DIM));
            });
        });
        ui.add_space(10.0);
        sidebar_label(ui, "Workspace");
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
            let mut clicked: Option<Tab> = None;
            for (i, tab) in Tab::ALL.iter().copied().enumerate() {
                if nav_item(ui, tab.icon(), tab.nav_title(), self.tab == tab, Some(i as u8 + 1)) {
                    clicked = Some(tab);
                }
            }
            if let Some(t) = clicked {
                self.tab = t;
            }
            ui.add_space(8.0);
            sidebar_label(ui, "Device");
            if nav_item(ui, egui_phosphor::regular::BLUETOOTH, "Connect device", self.show_connect, None) {
                self.show_connect = true;
                if !self.snap.scan.scanning && self.snap.connection.status != ConnStatus::Connected {
                    self.cmd(Op::Scan);
                }
            }
        });

        // Bottom blocks: floating shortcut hints card (when there is room) and the pinned device/level footer.
        let nav_end = ui.cursor().top();
        let footer_h = 128.0;
        let hints_h = 116.0;
        let footer = Rect::from_min_max(egui::pos2(content.left(), content.bottom() - footer_h), egui::pos2(content.right(), content.bottom()));
        let hints = Rect::from_min_max(egui::pos2(content.left(), footer.top() - 12.0 - hints_h), egui::pos2(content.right(), footer.top() - 12.0));
        if hints.top() >= nav_end + 10.0 {
            ui.scope_builder(egui::UiBuilder::new().max_rect(hints).layout(Layout::top_down(Align::Min)), |ui| {
                sidebar_hints(ui, hints.size());
            });
        }
        if footer.top() >= nav_end + 6.0 {
            ui.scope_builder(egui::UiBuilder::new().max_rect(footer).layout(Layout::top_down(Align::Min)), |ui| {
                self.sidebar_footer(ui);
            });
        }
    }

    fn sidebar_footer(&mut self, ui: &mut Ui) {
        let (status_col, name, sub, pulsing) = {
            let s = &self.snap;
            let connecting = s.connection.status == ConnStatus::Connecting;
            let col = match s.connection.status {
                ConnStatus::Connected => GREEN,
                ConnStatus::Connecting => primary(),
                ConnStatus::Error => RED,
                ConnStatus::Disconnected => DIM,
            };
            let (name, sub) = if let Some(d) = &s.device {
                let sub = if s.live.battery_pct > 0.5 {
                    format!("{} · {:.0}% · {:.0}°F", d.chamber.label(), s.live.battery_pct, s.live.temp_f)
                } else {
                    format!("{} · {:.0}°F", d.chamber.label(), s.live.temp_f)
                };
                (d.name.clone(), sub)
            } else if let Some(carta) = &s.carta {
                (carta.name.clone(), "CARTA read-only preview".into())
            } else if connecting {
                ("Connecting...".to_string(), s.connection.detail.clone())
            } else {
                ("No device connected".to_string(), "Click to scan compatible devices".to_string())
            };
            (col, name, sub, connecting || s.live.heating)
        };
        let connected = self.connected();
        let card = if connected { glass_tint(11, GREEN) } else { glass(11) }.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 32.0), Sense::hover());
                let p = ui.painter();
                let c = r.center();
                let t = ui.input(|i| i.time) as f32;
                if status_col != DIM {
                    let pulse = if pulsing { 0.5 + 0.5 * (t * 4.0).sin() } else { 0.35 };
                    p.circle_filled(c, 6.5 + pulse * 2.5, alpha(status_col, 0.22));
                }
                p.circle_filled(c, 4.0, status_col);
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 1.0);
                    ui.add(egui::Label::new(RichText::new(short(&name, 19)).font(inter_med(13.0)).color(TEXT)).truncate());
                    ui.add(egui::Label::new(RichText::new(short(&sub, 25)).font(inter(10.5)).color(MUTED)).truncate());
                });
            });
        });
        glass_highlight(ui.painter(), card.response.rect);
        let resp = card.response.interact(Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            self.show_connect = true;
            if !self.snap.scan.scanning && self.snap.connection.status != ConnStatus::Connected {
                self.cmd(Op::Scan);
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{}  LV {} · {}", egui_phosphor::fill::STAR, self.snap.level.level, self.snap.level.title)).font(inter_med(11.5)).color(alpha(GOLD, 0.9)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(format!("{} XP", self.snap.level.xp_total)).font(mono(10.0)).color(DIM));
            });
        });
        let frac = self.snap.level.xp_into_level as f32 / self.snap.level.xp_needed.max(1) as f32;
        progress_bar(ui, frac, primary(), 6.0);
        ui.add_space(2.0);
        ui.label(RichText::new(format!("Dewpoint v{} · local-first", env!("CARGO_PKG_VERSION"))).font(inter(10.0)).color(DIM));
    }

    fn topbar(&mut self, ui: &mut Ui) {
        let mut want_palette = false;
        let mut want_shortcuts = false;
        let mut toggle_connect = false;
        let mut toggle_hud = false;
        let mut toggle_mic = false;
        let mut scan_after = false;
        let tab = self.tab;
        let accent = tab.accent();
        let heating = self.snap.live.heating;
        let battery_pct = self.snap.live.battery_pct;
        let has_device = self.snap.device.is_some();
        let charging = self.snap.live.charging();
        let needs_scan = !self.snap.scan.scanning && self.snap.connection.status != ConnStatus::Connected;
        let (label, col) = match self.snap.connection.status {
            ConnStatus::Connected => {
                let name = self.snap.device.as_ref().map(|d| d.name.clone()).or_else(|| self.snap.carta.as_ref().map(|c| c.name.clone())).unwrap_or_else(|| "Device".to_string());
                (short(&name, 24), GREEN)
            }
            ConnStatus::Connecting => ("Connecting...".to_string(), primary()),
            ConnStatus::Error => ("Connection error".to_string(), RED),
            ConnStatus::Disconnected => ("No device".to_string(), DIM),
        };
        // Frameless window: the top bar is the drag handle and hosts the window controls.
        let bar_rect = ui.max_rect();
        let drag = ui.interact(bar_rect, Id::unique("window_drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        let (mic_glyph, mic_col, mic_active, mic_tip): (&str, Color32, bool, String) = match (
            self.voice.is_some(),
            self.voice_status.as_ref().map(|s| s.state),
        ) {
            (false, _) => (
                egui_phosphor::regular::MICROPHONE_SLASH,
                DIM,
                false,
                "Voice control off. Click to enable, or turn it on in Settings.".to_string(),
            ),
            (true, Some(dewpoint_voice::VoiceState::Listening)) => {
                let st = self.voice_status.as_ref();
                let last = st.and_then(|s| s.partial_phrase.clone().or_else(|| s.last_phrase.clone()));
                let tip = match last {
                    Some(p) => format!("Voice control listening - click to mute. Heard: {}", short(&p, 48)),
                    None => "Voice control listening (shared mic) - click to mute".to_string(),
                };
                (egui_phosphor::regular::MICROPHONE, GREEN, true, tip)
            }
            (true, Some(dewpoint_voice::VoiceState::Starting)) => (
                egui_phosphor::regular::MICROPHONE,
                GOLD,
                true,
                "Voice control starting...".to_string(),
            ),
            (true, Some(dewpoint_voice::VoiceState::Muted)) => (
                egui_phosphor::regular::MICROPHONE_SLASH,
                MUTED,
                false,
                "Voice control muted. Click to listen.".to_string(),
            ),
            (true, Some(other)) => {
                let detail = self.voice_status.as_ref().map(|s| s.detail.clone()).unwrap_or_default();
                (
                    egui_phosphor::regular::MICROPHONE_SLASH,
                    GOLD,
                    false,
                    format!("Voice control: {}{}", other, if detail.is_empty() { String::new() } else { format!(" - {}", detail) }),
                )
            }
            (true, None) => (
                egui_phosphor::regular::MICROPHONE,
                GOLD,
                false,
                "Voice control".to_string(),
            ),
        };
        let (api_txt, api_col) = {
            let api = &self.snap.api;
            if api.running {
                (format!("API :{}", api.port), GREEN)
            } else if self.snap.settings.api_enabled {
                (format!("API :{} offline", api.port), GOLD)
            } else {
                ("API off".to_string(), DIM)
            }
        };

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Window controls at the far right (added right to left: close, maximize, minimize).
            let mut win_cmd: Option<egui::ViewportCommand> = None;
            if window_control(ui, egui_phosphor::regular::X, true) {
                win_cmd = Some(egui::ViewportCommand::Close);
            }
            if window_control(ui, egui_phosphor::regular::SQUARE, false) {
                let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
                win_cmd = Some(egui::ViewportCommand::Maximized(!maximized));
            }
            if window_control(ui, egui_phosphor::regular::MINUS, false) {
                win_cmd = Some(egui::ViewportCommand::Minimized(true));
            }
            if let Some(c) = win_cmd {
                ui.ctx().send_viewport_cmd(c);
            }
            ui.add_space(10.0);
            // Right cluster (added right to left): device pill, battery chip, API chip, shortcut hints.
            if device_pill(ui, &label, col, heating, battery_pct) {
                toggle_connect = true;
                scan_after = needs_scan;
            }
            if has_device && battery_pct > 0.5 {
                let bcol = if charging { secondary() } else if battery_pct > 35.0 { GREEN } else { GOLD };
                let glyph = if charging { egui_phosphor::regular::BATTERY_CHARGING } else { egui_phosphor::regular::BATTERY_HIGH };
                pill(ui, &format!("{} {:.0}%", glyph, battery_pct), bcol, alpha(bcol, 0.12));
            }
            pill(ui, &api_txt, api_col, alpha(api_col, 0.12));
            if topbar_icon_button(ui, mic_glyph, mic_col, mic_active).on_hover_text(mic_tip).clicked() {
                toggle_mic = true;
            }
            let hud_col = if self.hud_open { secondary() } else { MUTED };
            if topbar_icon_button(ui, egui_phosphor::regular::PICTURE_IN_PICTURE, hud_col, self.hud_open)
                .on_hover_text("HUD overlay: always-on-top glass mini deck (resize freely)")
                .clicked()
            {
                toggle_hud = true;
            }
            if ui.available_width() >= 660.0 {
                let r = palette::keycap_button(ui, "?");
                if r.on_hover_text("Keyboard shortcuts").clicked() {
                    want_shortcuts = true;
                }
                if palette_hint(ui).on_hover_text(format!("Command palette ({}+K)", palette::mod_label())).clicked() {
                    want_palette = true;
                }
            }
            // Left cluster: accent icon tile, title and subtitle (truncated to the remaining width).
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (tile, _) = ui.allocate_exact_size(Vec2::new(44.0, 44.0), Sense::hover());
                {
                    let p = ui.painter();
                    let cr = CornerRadius::same(14);
                    p.rect_filled(tile.expand(4.0), CornerRadius::same(18), alpha(accent, 0.09));
                    p.rect_filled(tile, cr, alpha(accent, 0.16));
                    let sheen = Rect::from_min_max(tile.min + Vec2::new(3.0, 2.0), egui::pos2(tile.max.x - 3.0, tile.center().y + 1.0));
                    p.rect_filled(sheen, CornerRadius::same(11), alpha(Color32::WHITE, 0.09));
                    p.rect_stroke(tile, cr, Stroke::new(1.0, alpha(accent, 0.38)), StrokeKind::Inside);
                    p.text(tile.center(), Align2::CENTER_CENTER, tab.icon(), icon_fill(22.0), accent);
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                    ui.add(egui::Label::new(RichText::new(tab.title()).font(inter_semi(24.0)).color(TEXT)).truncate());
                    ui.add(egui::Label::new(RichText::new(tab.subtitle()).font(inter(12.5)).color(MUTED)).truncate());
                });
            });
        });

        if toggle_connect {
            self.show_connect = !self.show_connect;
            scan_after = self.show_connect && scan_after;
        }
        if scan_after {
            self.cmd(Op::Scan);
        }
        if want_palette {
            palette::open_palette(self);
        }
        if want_shortcuts {
            palette::open_shortcuts(self);
        }
        if toggle_hud {
            self.hud_open = !self.hud_open;
        }
        if toggle_mic {
            if self.voice.is_none() {
                self.enable_voice();
            } else if self.voice_status.as_ref().is_some_and(|s| matches!(s.state, dewpoint_voice::VoiceState::PermissionDenied | dewpoint_voice::VoiceState::Error | dewpoint_voice::VoiceState::NoMic | dewpoint_voice::VoiceState::Unsupported)) {
                self.tab = Tab::Settings;
                self.start_voice();
            } else if let Some(v) = &self.voice {
                let muted = v.is_muted();
                v.set_muted(!muted);
                self.voice_status = Some(v.status());
            }
        }
    }

    // ---------------------------------------------------------------- modals

    fn connect_modal(&mut self, ctx: &egui::Context) {
        if !self.show_connect {
            return;
        }
        let snap = self.snap.clone();
        let mut close = false;
        let outside = modal(ctx, "connect_modal", 560.0, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Connect a device").font(sg_bold(20.0)).color(TEXT));
                    ui.label(RichText::new("Bluetooth LE devices appear below. CARTA is a read-only preview; supported Puffco devices retain normal controls.").font(inter(12.5)).color(MUTED));
                });
                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                    if button_sized(ui, egui_phosphor::regular::X, Btn::Ghost, 34.0, 32.0).clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(6.0);
            if let Some(dev) = &snap.device {
                if snap.connection.status == ConnStatus::Connected {
                    glass_tint(14, GREEN).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            icon_tile(ui, egui_phosphor::fill::FLAME, alpha(primary(), 0.16), primary(), 42.0);
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&dev.name).font(inter_med(15.0)).color(TEXT));
                                ui.label(RichText::new(format!("{} · firmware {} · {} · {}", dev.model, dev.fw, dev.chamber.label(), dev.serial.as_str())).font(inter(12.0)).color(MUTED));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if button(ui, "Disconnect", Btn::Danger, 0.0).clicked() {
                                    self.cmd(Op::Disconnect);
                                }
                            });
                        });
                    });
                    ui.add_space(10.0);
                }
            }
            if let Some(carta) = &snap.carta {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} · read-only CARTA preview", carta.name)).color(secondary()));
                    if button(ui, "Close preview", Btn::Ghost, 0.0).clicked() { self.cmd(Op::Disconnect); }
                    if button(ui, "View CARTA", Btn::Soft, 0.0).clicked() { self.tab = Tab::Dashboard; close = true; }
                });
            }
            // Scan row
            ui.horizontal(|ui| {
                section_label(ui, "Bluetooth LE scan");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let scanning = snap.scan.scanning;
                    let label = if scanning { format!("{}  Scanning...", egui_phosphor::regular::SPINNER) } else { format!("{}  Scan", egui_phosphor::regular::MAGNIFYING_GLASS) };
                    ui.add_enabled_ui(!scanning && snap.connection.status != ConnStatus::Connecting, |ui| {
                        if button_sized(ui, &label, Btn::Dark, 0.0, 32.0).clicked() {
                            self.cmd(Op::Scan);
                        }
                    });
                });
            });
            if let Some(err) = &snap.scan.error {
                ui.label(RichText::new(format!("{}  {}", egui_phosphor::regular::WARNING, err)).font(inter(12.5)).color(RED));
            }
            let list_h = if snap.scan.devices.is_empty() { 70.0 } else { snap.scan.devices.len().min(5) as f32 * 65.0 };
            ScrollArea::vertical().max_height(list_h).id_salt("scan_list").auto_shrink([false, false]).show(ui, |ui| {
                if snap.scan.devices.is_empty() {
                    ui.add_space(6.0);
                    let msg = if snap.scan.scanning {
                        "Scanning for nearby Bluetooth LE devices..."
                    } else if !snap.scan.bluetooth_on && snap.scan.last_scan.is_some() {
                        "Bluetooth is turned off or no adapter was found."
                    } else if snap.scan.last_scan.is_some() {
                        "No devices found. Hold the button on your Puffco until it blinks blue to enter pairing mode, then scan again."
                    } else {
                        "Press Scan to look for nearby Puffco devices (and any other BLE devices in range)."
                    };
                    ui.label(RichText::new(msg).font(inter(12.5)).color(MUTED));
                }
                for dev in &snap.scan.devices {
                    let connected_this = snap.device.as_ref().map(|d| d.mac.eq_ignore_ascii_case(&dev.address)).unwrap_or(false);
                    let connecting = snap.connection.status == ConnStatus::Connecting;
                    let row_frame = if dev.is_puffco { glass_tint(10, primary()) } else { glass(10) };
                    row_frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(26.0, 34.0), Sense::hover());
                            let col = if dev.is_puffco { primary() } else { MUTED };
                            ui.painter().text(r.center(), Align2::CENTER_CENTER, if dev.is_puffco { egui_phosphor::fill::FLAME } else { egui_phosphor::regular::BLUETOOTH }, icon_fill(20.0), col);
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                                ui.label(RichText::new(if dev.name.is_empty() { "(unnamed device)" } else { dev.name.as_str() }).font(inter_med(13.5)).color(TEXT));
                                ui.label(RichText::new(format!("{} · {} · {}", dev.address, dev.rssi.map(|r| format!("{r} dBm")).unwrap_or_else(|| "RSSI n/a".into()), hint_label(&dev.hint))).font(mono(10.5)).color(MUTED));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if connected_this {
                                    pill(ui, "Connected", GREEN, alpha(GREEN, 0.14));
                                } else if dev.hint == "legacy" {
                                    pill(ui, "Legacy firmware", RED, alpha(RED, 0.12));
                                } else {
                                    ui.add_enabled_ui(!connecting, |ui| {
                                        if button_sized(ui, if dev.hint == "carta" { "Preview" } else { "Connect" }, if dev.is_puffco || dev.hint == "carta" { Btn::Primary } else { Btn::Dark }, 92.0, 32.0).clicked() {
                                            self.cmd(Op::Connect { id: dev.id.clone() });
                                        }
                                    });
                                }
                            });
                        });
                    });
                }
            });
            if snap.connection.status == ConnStatus::Connecting {
                ui.label(RichText::new(format!("{}  {}", egui_phosphor::regular::SPINNER, snap.connection.detail)).font(inter(12.5)).color(primary()));
                if snap.scan.scanning && button(ui, "Cancel reconnect", Btn::Dark, 0.).clicked() {
                    self.cmd(Op::Disconnect);
                }
            } else if snap.connection.status == ConnStatus::Error && !snap.connection.detail.is_empty() {
                ui.label(RichText::new(format!("{}  {}", egui_phosphor::regular::WARNING, snap.connection.detail)).font(inter(12.5)).color(RED));
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Pairing: hold the button on your Puffco until it blinks blue, then press Connect. Windows bonds automatically through Bluetooth LE; if pairing fails, put the device back in pairing mode and try again.").font(inter(11.0)).color(DIM));
        });
        if close || outside {
            self.show_connect = false;
        }
    }

    fn result_modal(&mut self, ctx: &egui::Context) {
        let Some(res) = self.snap.last_result.clone() else { return };
        let celebrations = self.snap.celebrations.clone();
        let mut dismiss = false;
        let outside = modal(ctx, "result_modal", 600.0, |ui| {
            let score = res.score.as_ref();
            let grade = res.grade().to_string();
            let gcol = grade_color(&grade);
            ui.horizontal(|ui| {
                // Grade ring
                let (rect, _) = ui.allocate_exact_size(Vec2::new(104.0, 104.0), Sense::hover());
                let p = ui.painter();
                let c = rect.center();
                radial_glow(p, c, 80.0, gcol, 0.30);
                p.circle_filled(c, 50.0, alpha(gcol, 0.10));
                p.circle_stroke(c, 46.0, Stroke::new(3.0, gcol));
                p.circle_stroke(c, 54.0, Stroke::new(1.0, alpha(gcol, 0.3)));
                p.text(c + Vec2::new(0.0, -2.0), Align2::CENTER_CENTER, &grade, mono_bold(38.0), gcol);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(if grade == "-" { "SESSION SAVED" } else { "SESSION SCORE" }).font(inter_med(10.5)).color(gcol));
                    ui.label(RichText::new(res.display_title()).font(sg_bold(23.0)).color(TEXT));
                    let meta = format!("{} · {} · {} pts · +{} XP", short_time(&res.started_at), if res.kind == dewpoint_core::scoring::SessionKind::Curve { "Heat curve" } else { "Profile" }, format!("{:.1}", res.total()), res.xp());
                    ui.label(RichText::new(meta).font(inter(12.5)).color(MUTED));
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for tag in res.tags() {
                            pill(ui, tag, mix(primary(), Color32::WHITE, 0.3), alpha(primary(), 0.14));
                        }
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                    if button_sized(ui, egui_phosphor::regular::X, Btn::Ghost, 34.0, 32.0).clicked() {
                        dismiss = true;
                    }
                });
            });
            ui.add_space(8.0);
            if let Some(sc) = score {
                score_panel(ui, [sc.stability, sc.precision, sc.extraction, sc.completion, sc.smoothness], sc.draw_estimate);
                ui.add_space(6.0);
                ui.label(RichText::new(&sc.summary).font(inter(12.5)).color(MUTED));
            }
            if !celebrations.is_empty() {
                ui.add_space(10.0);
                divider(ui);
                ui.add_space(6.0);
                section_label(ui, "Unlocked");
                ui.add_space(2.0);
                for a in &celebrations {
                    ui.horizontal(|ui| {
                        let col = tier_color(a.tier);
                        let (r, _) = ui.allocate_exact_size(Vec2::new(28.0, 28.0), Sense::hover());
                        ui.painter().rect_filled(r, CornerRadius::same(8), alpha(col, 0.15));
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph_for(&a.icon), icon_fill(17.0), col);
                        ui.label(RichText::new(&a.name).font(inter_med(13.5)).color(TEXT));
                        ui.label(RichText::new(&a.description).font(inter(12.0)).color(MUTED));
                    });
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if button(ui, &format!("{}  Nice", egui_phosphor::regular::CHECK), Btn::Primary, 180.0).clicked() {
                    dismiss = true;
                }
                if button(ui, "View in Sessions", Btn::Dark, 0.0).clicked() {
                    self.tab = Tab::Sessions;
                    self.dismiss_result();
                    return;
                }
                if button(ui, "Open Heat Curve Studio", Btn::Ghost, 0.0).clicked() {
                    self.tab = Tab::Curves;
                    self.dismiss_result();
                }
            });
        });
        if dismiss || outside {
            self.dismiss_result();
        }
    }

    pub fn dismiss_result(&mut self) {
        self.cmd(Op::DismissResult);
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        if self.toasts.is_empty() {
            return;
        }
        let now = self.now();
        let toasts: Vec<(String, Color32, f32)> = self.toasts.iter().map(|t| (t.msg.clone(), t.color, (now - t.born) as f32)).collect();
        egui::Area::new(Id::unique("toasts")).order(Order::Foreground).anchor(Align2::CENTER_BOTTOM, [0.0, -20.0]).show(ctx, |ui| {
            ui.set_max_width(430.0);
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            for (msg, color, age) in toasts {
                let a = if age < 4.2 { 1.0 } else { (1.0 - (age - 4.2) / 0.8).clamp(0.0, 1.0) };
                let out = Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(20, 21, 38, (232.0 * a) as u8))
                    .stroke(Stroke::new(1.0, alpha(color, 0.42 * a)))
                    .corner_radius(CornerRadius::same(19))
                    .inner_margin(Margin::symmetric(12, 10))
                    .shadow(egui::Shadow { offset: [0, 12], blur: 34, spread: 0, color: Color32::from_black_alpha((120.0 * a) as u8) })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 6.0);
                            let (r, _) = ui.allocate_exact_size(Vec2::new(28.0, 28.0), Sense::hover());
                            let p = ui.painter();
                            p.rect_filled(r, CornerRadius::same(10), alpha(color, 0.18 * a));
                            p.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0, alpha(color, 0.32 * a)), StrokeKind::Inside);
                            let glyph = if color == RED { egui_phosphor::regular::WARNING } else { egui_phosphor::regular::CHECK_CIRCLE };
                            p.text(r.center(), Align2::CENTER_CENTER, glyph, icon(16.0), alpha(color, a));
                            ui.add(egui::Label::new(RichText::new(msg).font(inter_med(13.0)).color(alpha(TEXT, a))).wrap());
                        });
                    });
                let rect = out.response.rect;
                let p = ui.painter();
                p.line_segment(
                    [egui::pos2(rect.left() + 18.0, rect.top() + 1.5), egui::pos2(rect.right() - 18.0, rect.top() + 1.5)],
                    Stroke::new(1.0, alpha(Color32::WHITE, 0.20 * a)),
                );
            }
        });
    }
}

pub fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push_str("...");
        out
    }
}

fn hint_label(hint: &str) -> &'static str {
    match hint {
        "lorax" => "Puffco Lorax",
        "proxy" => "Puffco Proxy",
        "legacy" => "Legacy Peak Pro",
        "puffco" => "Puffco device",
        "carta" => "CARTA read-only preview",
        _ => "Other BLE device",
    }
}

pub fn glyph_for(name: &str) -> &'static str {
    use egui_phosphor::regular as ph;
    match name {
        "FLAME" => ph::FLAME,
        "FIRE" => ph::FIRE,
        "TROPHY" => ph::TROPHY,
        "CROWN" => ph::CROWN,
        "TIMER" => ph::TIMER,
        "CLOCK" => ph::CLOCK,
        "LIGHTNING" => ph::LIGHTNING,
        "MOON" => ph::MOON,
        "SUN" => ph::SUN,
        "CALENDAR" => ph::CALENDAR,
        "MEDAL" => ph::MEDAL,
        "STAR" => ph::STAR,
        "SPARKLE" => ph::SPARKLE,
        "SEAL_CHECK" => ph::SEAL_CHECK,
        "WAVE_SINE" => ph::WAVE_SINE,
        "LEAF" => ph::LEAF,
        "CLOUD" => ph::CLOUD,
        "GAUGE" => ph::GAUGE,
        "THERMOMETER_HOT" => ph::THERMOMETER_HOT,
        "FLASK" => ph::FLASK,
        "CHART_LINE" => ph::CHART_LINE,
        "SLIDERS" => ph::SLIDERS,
        "MAGIC_WAND" => ph::MAGIC_WAND,
        "PENCIL_SIMPLE" => ph::PENCIL_SIMPLE,
        "STACK" => ph::STACK,
        "SHARE_NETWORK" => ph::SHARE_NETWORK,
        "DOWNLOAD_SIMPLE" => ph::DOWNLOAD_SIMPLE,
        "WRENCH" => ph::WRENCH,
        "LIGHTBULB" => ph::LIGHTBULB,
        "LAMP" => ph::LAMP,
        "PLUGS_CONNECTED" => ph::PLUGS_CONNECTED,
        _ => ph::STAR,
    }
}

/// Glass sidebar label: uppercase Inter Medium with a small left inset.
fn sidebar_label(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), Sense::hover());
    ui.painter().text(egui::pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, text.to_uppercase(), inter_med(10.0), alpha(DIM, 0.95));
}

/// Compact glass shortcut hints card shown in the empty sidebar space on tall windows.
fn sidebar_hints(ui: &mut Ui, size: Vec2) {
    let out = glass(11).show(ui, |ui| {
        ui.set_width(size.x - 22.0);
        ui.set_height(size.y - 22.0);
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
        ui.label(RichText::new("SHORTCUTS").font(inter_med(9.5)).color(alpha(DIM, 0.95)));
        ui.add_space(7.0);
        let modk = palette::mod_label();
        let rows: [(&str, &[&str]); 3] = [
            ("Command palette", &[modk, "K"]),
            ("Shortcuts sheet", &["?"]),
            ("Switch pages", &[modk, "1-8"]),
        ];
        for (label, keys) in rows {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
            let p = ui.painter();
            p.text(egui::pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, label, inter(11.0), MUTED);
            let mut x = rect.right();
            for key in keys.iter().rev() {
                let w = palette::keycap_width(p, key);
                let kr = Rect::from_min_size(egui::pos2(x - w, rect.center().y - 10.0), Vec2::new(w, 20.0));
                palette::paint_keycap(p, kr, key, MUTED, 0.95);
                x -= w + 4.0;
            }
        }
    });
    glass_highlight(ui.painter(), out.response.rect);
}

/// Left navigation item: glass capsule when active, faint white wash on hover; returns true when clicked.
fn nav_item(ui: &mut Ui, glyph: &str, label: &str, active: bool, keycap: Option<u8>) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hov = ui.ctx().animate_bool_with_time(resp.id.with("hov"), resp.hovered(), 0.12);
    let act = ui.ctx().animate_bool_with_time(resp.id.with("act"), active, 0.18);
    let p = ui.painter();
    let cr = CornerRadius::same(14);
    if act > 0.01 {
        p.rect_filled(rect.expand(2.5), CornerRadius::same(16), alpha(primary(), 0.055 * act));
        p.rect_filled(rect, cr, alpha(primary(), 0.11 * act));
    }
    let wash = 0.10 * act + 0.055 * hov * (1.0 - 0.5 * act);
    if wash > 0.004 {
        p.rect_filled(rect, cr, alpha(Color32::WHITE, wash));
    }
    if act > 0.01 {
        let sheen = Rect::from_min_max(rect.min + Vec2::new(10.0, 1.0), egui::pos2(rect.max.x - 10.0, rect.center().y));
        p.rect_filled(sheen, CornerRadius::same(11), alpha(Color32::WHITE, 0.07 * act));
    }
    let edge = 0.17 * act + 0.07 * hov * (1.0 - 0.6 * act);
    if edge > 0.004 {
        p.rect_stroke(rect, cr, Stroke::new(1.0, alpha(Color32::WHITE, edge)), StrokeKind::Inside);
    }
    if act > 0.02 {
        let bar = Rect::from_center_size(egui::pos2(rect.left() + 5.0, rect.center().y), Vec2::new(3.0, 20.0 * act));
        p.rect_filled(bar, CornerRadius::same(2), alpha(primary(), act));
    }
    let icon_col = mix(mix(MUTED, TEXT, hov * 0.7), primary(), act);
    let text_col = mix(mix(MUTED, TEXT, hov.max(act * 0.9)), mix(primary(), Color32::WHITE, 0.62), act);
    let ifont = if act > 0.4 { icon_fill(19.0) } else { icon(19.0) };
    p.text(egui::pos2(rect.left() + 27.0, rect.center().y), Align2::CENTER_CENTER, glyph, ifont, icon_col);
    p.text(egui::pos2(rect.left() + 46.0, rect.center().y), Align2::LEFT_CENTER, label, inter_med(13.5), text_col);
    if let Some(n) = keycap {
        let txt = n.to_string();
        let w = palette::keycap_width(p, &txt);
        let kr = Rect::from_min_size(egui::pos2(rect.right() - 10.0 - w, rect.center().y - 10.0), Vec2::new(w, 20.0));
        let kfg = mix(mix(DIM, MUTED, hov.max(act * 0.8)), mix(primary(), Color32::WHITE, 0.4), act);
        palette::paint_keycap(p, kr, &txt, kfg, 0.7 + 0.3 * act);
    }
    resp.clicked()
}

/// Glass capsule button in the topbar: device name + status dot + chevron. Returns true when clicked.
fn device_pill(ui: &mut Ui, label: &str, col: Color32, heating: bool, battery: f64) -> bool {
    let _ = battery;
    let font = inter_med(13.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), TEXT);
    let tw = galley.size().x;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(tw + 58.0, 36.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let t = ui.ctx().animate_bool_with_time(resp.id.with("hov"), resp.hovered(), 0.12);
    let time = ui.input(|i| i.time) as f32;
    let p = ui.painter();
    let cr = CornerRadius::same(18);
    if heating {
        let pulse = 0.5 + 0.5 * (time * 4.0).sin();
        p.rect_filled(rect.expand(3.0), CornerRadius::same(21), alpha(col, 0.06 + 0.08 * pulse));
    }
    p.rect_filled(rect, cr, Color32::from_rgba_unmultiplied(255, 255, 255, (15.0 + 12.0 * t) as u8));
    p.rect_stroke(rect, cr, Stroke::new(1.0, mix(alpha(Color32::WHITE, 0.13), alpha(primary(), 0.55), t)), StrokeKind::Inside);
    let sheen = Rect::from_min_max(rect.min + Vec2::new(10.0, 1.5), egui::pos2(rect.max.x - 10.0, rect.center().y));
    p.rect_filled(sheen, CornerRadius::same(10), alpha(Color32::WHITE, 0.05 + 0.03 * t));
    let dc = egui::pos2(rect.left() + 17.0, rect.center().y);
    if heating {
        let pulse = 0.5 + 0.5 * (time * 4.0).sin();
        p.circle_filled(dc, 6.5 + pulse * 2.5, alpha(col, 0.20));
    }
    p.circle_filled(dc, 4.0, col);
    let g = p.layout_no_wrap(label.to_string(), font, TEXT);
    p.galley(egui::pos2(rect.left() + 29.0, rect.center().y - g.size().y / 2.0), g, TEXT);
    p.text(egui::pos2(rect.right() - 15.0, rect.center().y), Align2::CENTER_CENTER, egui_phosphor::regular::CARET_DOWN, icon(12.0), mix(MUTED, TEXT, t));
    resp.clicked()
}

/// Glass capsule button that opens the command palette: magnifier + "Search" + Ctrl K keycaps.
fn palette_hint(ui: &mut Ui) -> egui::Response {
    let text = "Search";
    let font = inter(12.5);
    let g = ui.painter().layout_no_wrap(text.to_string(), font.clone(), MUTED);
    let tw = g.size().x;
    let k1 = palette::mod_label();
    let k2 = "K";
    let w1 = palette::keycap_width(ui.painter(), k1);
    let w2 = palette::keycap_width(ui.painter(), k2);
    let width = 12.0 + 16.0 + 7.0 + tw + 12.0 + w1 + 4.0 + w2 + 12.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 36.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let t = ui.ctx().animate_bool_with_time(resp.id.with("hov"), resp.hovered(), 0.12);
    let p = ui.painter();
    let cr = CornerRadius::same(18);
    p.rect_filled(rect, cr, Color32::from_rgba_unmultiplied(255, 255, 255, (15.0 + 14.0 * t) as u8));
    p.rect_stroke(rect, cr, Stroke::new(1.0, alpha(Color32::WHITE, 0.13 + 0.16 * t)), StrokeKind::Inside);
    let sheen = Rect::from_min_max(rect.min + Vec2::new(10.0, 1.5), egui::pos2(rect.max.x - 10.0, rect.center().y));
    p.rect_filled(sheen, CornerRadius::same(10), alpha(Color32::WHITE, 0.05 + 0.03 * t));
    let ix = rect.left() + 12.0 + 8.0;
    p.text(egui::pos2(ix, rect.center().y), Align2::CENTER_CENTER, egui_phosphor::regular::MAGNIFYING_GLASS, icon(15.0), mix(MUTED, TEXT, t));
    let tx = rect.left() + 12.0 + 16.0 + 7.0;
    p.galley(egui::pos2(tx, rect.center().y - g.size().y / 2.0), g, mix(MUTED, TEXT, t));
    let mut kx = tx + tw + 12.0;
    for (k, w) in [(k1, w1), (k2, w2)] {
        let kr = Rect::from_min_size(egui::pos2(kx, rect.center().y - 10.0), Vec2::new(w, 20.0));
        palette::paint_keycap(p, kr, k, mix(MUTED, TEXT, 0.35 + 0.5 * t), 0.95);
        kx += w + 4.0;
    }
    resp
}

/// Full-window glass dim backdrop: cool ink vertical gradient, darker at the bottom.
/// Returns true when clicked (only if `click_to_dismiss`).
pub fn backdrop(ctx: &egui::Context, id: &str, top_alpha: u8, bottom_alpha: u8, click_to_dismiss: bool) -> bool {
    let screen = ctx.content_rect();
    let mut clicked = false;
    egui::Area::new(Id::unique(id)).order(Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
        let sense = if click_to_dismiss { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(screen.size(), sense);
        let p = ui.painter();
        let top = Color32::from_rgba_unmultiplied(6, 8, 20, top_alpha);
        let bottom = Color32::from_rgba_unmultiplied(2, 3, 9, bottom_alpha);
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(rect.left_top(), top);
        mesh.colored_vertex(rect.right_top(), top);
        mesh.colored_vertex(rect.left_bottom(), bottom);
        mesh.colored_vertex(rect.right_bottom(), bottom);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(2, 1, 3);
        p.add(egui::Shape::mesh(mesh));
        clicked = resp.clicked();
    });
    clicked
}

/// Dark frosted overlay panel used by modals, the command palette and the shortcuts sheet.
pub fn sheet_frame(pad: i8) -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(21, 22, 39, 240))
        .stroke(Stroke::new(1.0, alpha(Color32::WHITE, 0.14)))
        .corner_radius(CornerRadius::same(28))
        .inner_margin(Margin::same(pad))
        .shadow(egui::Shadow { offset: [0, 24], blur: 72, spread: 0, color: Color32::from_black_alpha(190) })
}

/// Crisp overlay gloss for dark frosted panels: a centre-bright top hairline plus a top-left corner glint.
pub fn overlay_gloss(p: &egui::Painter, rect: Rect, radius: u8) {
    let r = rect.shrink(1.0);
    let y = r.top() + 0.5;
    let x0 = r.left() + radius as f32 + 14.0;
    let x1 = r.right() - radius as f32 - 14.0;
    let span = x1 - x0;
    if span > 30.0 {
        for (a, b, al) in [(0.0_f32, 0.24_f32, 0.50_f32), (0.24, 0.62, 0.22), (0.62, 1.0, 0.07)] {
            p.line_segment([egui::pos2(x0 + span * a, y), egui::pos2(x0 + span * b, y)], Stroke::new(1.0, alpha(Color32::WHITE, al)));
        }
    }
    let c = egui::pos2(r.left() + radius as f32, r.top() + radius as f32);
    let rr = radius as f32 - 2.0;
    let mut pts = Vec::with_capacity(9);
    for i in 0..=8 {
        let ang = (180.0 + 90.0 * i as f32 / 8.0).to_radians();
        pts.push(c + Vec2::new(ang.cos(), ang.sin()) * rr);
    }
    p.line(pts, egui::epaint::PathStroke::new(1.4, alpha(Color32::WHITE, 0.5)));
}

/// Centered glass modal card with a darkened, blurred-feel backdrop.
pub fn modal(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut Ui)) -> bool {
    let response = egui::Modal::new(Id::unique(id))
        .backdrop_color(Color32::from_rgba_unmultiplied(4, 5, 15, 188))
        .frame(sheet_frame(24))
        .show(ctx, |ui| {
            ui.set_width(width);
            add(ui);
        });
    let rect = response.response.rect;
    let painter = ctx.layer_painter(response.response.layer_id);
    painter.rect_stroke(rect.expand(1.0), CornerRadius::same(29), Stroke::new(1.0, alpha(Color32::WHITE, 0.07)), StrokeKind::Outside);
    overlay_gloss(&painter, rect, 28);
    response.should_close()
}

impl DabApp {
    /// Frameless window resize grips along the outer edges and corners.
    fn window_resize(&self, ui: &mut Ui, screen: Rect) {
        use egui::{CursorIcon as C, ResizeDirection as D};
        let t = 6.0;
        let c = 14.0;
        let sz = screen.size();
        let edges: [(Rect, D, C); 8] = [
            (Rect::from_min_max(screen.min, egui::pos2(screen.max.x, screen.min.y + t)), D::North, C::ResizeVertical),
            (Rect::from_min_max(egui::pos2(screen.min.x, screen.max.y - t), screen.max), D::South, C::ResizeVertical),
            (Rect::from_min_max(screen.min, egui::pos2(screen.min.x + t, screen.max.y)), D::West, C::ResizeHorizontal),
            (Rect::from_min_max(egui::pos2(screen.max.x - t, screen.min.y), screen.max), D::East, C::ResizeHorizontal),
            (Rect::from_min_max(screen.min, egui::pos2(screen.min.x + c, screen.min.y + c)), D::NorthWest, C::ResizeNwSe),
            (Rect::from_min_max(egui::pos2(screen.max.x - c, screen.min.y), egui::pos2(screen.max.x, screen.min.y + c)), D::NorthEast, C::ResizeNeSw),
            (Rect::from_min_max(egui::pos2(screen.min.x, screen.max.y - c), egui::pos2(screen.min.x + c, screen.max.y)), D::SouthWest, C::ResizeNeSw),
            (Rect::from_min_max(egui::pos2(screen.max.x - c, screen.max.y - c), screen.max), D::SouthEast, C::ResizeNwSe),
        ];
        let _ = sz;
        for (i, (rect, dir, cursor)) in edges.into_iter().enumerate() {
            let resp = ui.interact(rect, Id::unique(("resize_edge", i)), Sense::drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(cursor);
            }
            if resp.drag_started() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    }

    /// Optional floating HUD with live metric scores and an animated predicted final score.
    pub(crate) fn live_overlay(&mut self, ctx: &egui::Context, dock: Option<&mut Ui>) {
        let active = self.snap.session.active;
        let enabled = self.snap.settings.live_scoring && !self.palette_open && !self.shortcuts_open && !self.show_connect && !self.show_import && self.share_popup.is_none() && self.snap.last_result.is_none();
        let score = if active && enabled { self.snap.live_score.clone() } else { None };
        let Some(ls) = score else {
            self.live_display = 0.0;
            return;
        };
        let target = ls.total as f32;
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);
        let k = 1.0 - (-dt * 6.0).exp();
        self.live_display += (target - self.live_display) * k;
        if (target - self.live_display).abs() < 0.04 {
            self.live_display = target;
        }
        ctx.request_repaint_after(Duration::from_millis(33));
        let gcol = grade_color(&ls.grade);
        let docked = dock.is_some();
        let mut draw = |ui: &mut Ui| {
            Frame::new()
                .fill(Color32::from_rgba_unmultiplied(15, 16, 28, 250))
                .stroke(Stroke::new(1.0, alpha(gcol, 0.42)))
                .corner_radius(CornerRadius::same(22))
                .inner_margin(Margin::same(16))
                .shadow(crate::theme::glass_shadow())
                .show(ui, |ui| {
                    ui.set_width(if docked { ui.available_width() } else { 258.0 });
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("LIVE SCORE").font(inter_semi(13.)).color(primary()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("{:.0} / 100", self.live_display)).font(mono_bold(16.)).color(TEXT));
                        });
                    });
                    score_panel(ui, [ls.stability, ls.precision, ls.extraction, ls.completion, ls.smoothness], ls.draw_estimate);
                });
        };
        if let Some(ui) = dock {
            draw(ui);
        } else {
            egui::Area::new(Id::unique("live_score_hud"))
                .order(Order::Foreground)
                .default_pos(ctx.content_rect().right_bottom() - Vec2::new(312., 250.))
                .movable(true)
                .show(ctx, draw);
        }
    }
}

impl eframe::App for DabApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Runs before every visible frame and also while the window is hidden to the tray.
        if self.snap_rx.has_changed().unwrap_or(false) {
            self.snap = self.snap_rx.borrow_and_update().clone();
        }
        self.poll_tray(ctx);
        self.poll_voice(ctx);
        // Closing the window hides to the tray by default so the Bluetooth link and any active session stay alive.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit_requested {
            if self.snap.settings.minimize_to_tray && self.tray.is_some() && self.shot.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }
        self.update_tray_tip();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        self.ctx = Some(ctx.clone());
        self.pump(ctx);
        if crate::theme::activate(ctx, &self.snap.settings.theme) {
            ui.set_style(ctx.global_style());
        }
        if !self.voice_prompt { palette::handle_keys(self, ctx); }

        // One continuous, smooth aurora wallpaper for the whole window; every panel is transparent or glass.
        let screen = ui.max_rect();
        let opacity = self.snap.settings.window_opacity.clamp(dewpoint_core::store::MIN_OPACITY, 1.0);
        ui.set_opacity(opacity);
        background_glow(ui.painter(), screen);
        egui::Panel::left("sidebar")
            .exact_size(SIDEBAR_W)
            .resizable(false)
            .frame(Frame::new().fill(Color32::TRANSPARENT).inner_margin(Margin::same(10)))
            .show(ui, |ui| self.sidebar(ui));
        egui::Panel::top("topbar")
            .exact_size(TOPBAR_H)
            .frame(Frame::new().fill(Color32::TRANSPARENT).inner_margin(Margin { left: 24, right: 26, top: 14, bottom: 4 }))
            .show_separator_line(false)
            .show(ui, |ui| self.topbar(ui));
        egui::CentralPanel::default()
            .frame(Frame::new().fill(Color32::TRANSPARENT).inner_margin(Margin { left: 26, right: 26, top: 8, bottom: 18 }))
            .show(ui, |ui| match self.tab {
                Tab::Dashboard => self.page_dashboard(ui),
                Tab::Curves => self.page_curves(ui),
                Tab::Profiles => self.page_profiles(ui),
                Tab::Lantern => self.page_lantern(ui),
                Tab::Sessions => self.page_sessions(ui),
                Tab::Achievements => self.page_achievements(ui),
                Tab::Settings => self.page_settings(ui),
                Tab::Appearance => self.page_appearance(ui),
            });
        if self.tab != Tab::Dashboard {
            self.live_overlay(ctx, None);
        } else if !self.snap.session.active {
            self.live_display = 0.0;
        }
        self.connect_modal(ctx);
        self.result_modal(ctx);
        self.import_modal(ctx);
        self.share_modal(ctx);
        palette::show(self, ctx);
        self.toasts(ctx);
        crate::hud::show(self, ctx);
        crate::onboarding::show(self, ctx);
        self.window_resize(ui, screen);
        self.microphone_prompt(ctx);
    }

}

pub(crate) fn score_panel(ui: &mut Ui, scores: [f64; 5], draw: Option<dewpoint_core::scoring::DrawEstimate>) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.;
        ui.spacing_mut().interact_size.y = 17.;
        for ((name, max, color), value) in [
            ("Stability", 30., secondary()), ("Precision", 30., primary()), ("In range", 15., PINK),
            ("Completion", 15., iris()), ("Smoothness", 10., GOLD)
        ].into_iter().zip(scores) {
            let weight = if draw.is_some() { 0.6 } else { 1.0 };
            labeled_progress(ui, name, &format!("{:.1} / {:.0}", value * weight, max * weight), (value / max) as f32, color);
        }
        if let Some(d) = draw {
            labeled_progress(ui, "Draw consistency (est.)", &format!("{:.1} / 40", d.consistency_pct * 0.4), (d.consistency_pct * 0.01) as f32, secondary());
        } else {
            ui.label(RichText::new("Draw estimate unavailable · Thermal score only").font(inter(11.)).color(MUTED));
        }
    });
}

fn window_control(ui: &mut Ui, glyph: &str, is_close: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(32.0, 30.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let p = ui.painter();
    if hovered || pressed {
        let bg = if is_close {
            alpha(RED, if pressed { 0.95 } else { 0.85 })
        } else {
            alpha(Color32::WHITE, if pressed { 0.16 } else { 0.10 })
        };
        p.rect_filled(rect, CornerRadius::same(9), bg);
    }
    let fg = if hovered || pressed {
        Color32::WHITE
    } else if is_close {
        mix(MUTED, RED, 0.35)
    } else {
        MUTED
    };
    p.text(rect.center(), Align2::CENTER_CENTER, glyph, icon(13.0), fg);
    resp.clicked()
}

fn topbar_icon_button(ui: &mut Ui, glyph: &str, color: Color32, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(32.0, 30.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let p = ui.painter();
    let bg = if active {
        alpha(color, if pressed { 0.30 } else if hovered { 0.24 } else { 0.16 })
    } else if hovered || pressed {
        alpha(Color32::WHITE, if pressed { 0.16 } else { 0.10 })
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, CornerRadius::same(9), bg);
    let fg = if active || hovered || pressed { if active { color } else { Color32::WHITE } } else { color };
    p.text(rect.center(), Align2::CENTER_CENTER, glyph, icon(14.0), fg);
    if active {
        p.rect_stroke(rect.shrink(0.5), CornerRadius::same(9), Stroke::new(1.0, alpha(color, 0.35)), StrokeKind::Inside);
    }
    resp
}

#[cfg(test)]
#[test]
fn outside_press_cannot_cover_dialog() {
    let ctx = egui::Context::default();
    let outside = egui::pos2(40., 40.);
    let center = egui::pos2(400., 300.);
    for frame in 0..10 {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800., 600.))),
            ..Default::default()
        };
        if matches!(frame, 3 | 4 | 6 | 7) {
            let pos = if frame <= 4 { center } else { outside };
            input.events.push(egui::Event::PointerMoved(pos));
            input.events.push(egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed: matches!(frame, 3 | 6),
                modifiers: egui::Modifiers::NONE,
            });
        }
        let mut closed = false;
        ctx.run_ui(input, |ui| {
            let behind = ui.interact(Rect::from_center_size(outside, Vec2::splat(60.)), Id::unique("behind"), Sense::click());
            assert!(!behind.clicked());
            closed |= modal(&ctx, "connect_modal", 300., |ui| { ui.set_min_height(140.); });
        }).textures_delta.clear();
        assert_eq!(closed, frame == 7);
        if frame >= 2 {
            assert_eq!(ctx.layer_id_at(center).unwrap().id, Id::unique("connect_modal"), "frame {frame}");
        }
    }
}

#[cfg(test)]
mod profile_ack_tests {
    use super::*;
    #[test]
    fn profile_save_rebases_only_the_exact_unmodified_submitted_draft() {
        let mut draft = Profile::default_slot(0);
        draft.name = "Edited".into();
        let mut canonical = draft.clone();
        canonical.color.r = canonical.color.r.wrapping_add(1);
        assert!(profile_save_can_rebase(&draft, Some(&draft), &canonical, Some(&canonical)));
        let mut newer = draft.clone();
        newer.name = "Newer edit".into();
        assert!(!profile_save_can_rebase(&draft, Some(&newer), &canonical, Some(&canonical)));
        assert!(!profile_save_can_rebase(&draft, Some(&draft), &canonical, Some(&newer)));
        let mut wrong_slot = canonical.clone();
        wrong_slot.slot = 1;
        assert!(!profile_save_can_rebase(&draft, Some(&draft), &wrong_slot, Some(&wrong_slot)));
    }
}
