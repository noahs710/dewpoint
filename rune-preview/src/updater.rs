//! Signed GitHub Release updates through Rune's native updater service.
use crate::{BUILD_VERSION, State};
use rune::{El, Icon, LoopSpec, row};
use rune_update::{
    config::UpdaterConfig,
    feed::GitHubReleasesFeed,
    model::BuildChannel,
    platform::Platform,
    service::{Answer, MakePlatform, QuitDecision, Ticket, UpdaterService},
    store::FileUpdateStore,
    trust::{SignatureMode, TrustPolicy},
    windows::{WindowsOptions, WindowsPlatform},
};
use std::{collections::BTreeSet, fs::File, io::Read, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Duration};
#[path = "update_root_policy.rs"]
mod update_root_policy;
mod download;

// Ed25519 verifying key for signed latest.json manifests (hex 9480a26e0a36853b7e713201ff8263d8a0807151d8d4984530b07c5982476fbe).
const RELEASE_PUBLIC_KEY: [u8; 32] = [
    0x94, 0x80, 0xa2, 0x6e, 0x0a, 0x36, 0x85, 0x3b, 0x7e, 0x71, 0x32, 0x01, 0xff, 0x82, 0x63, 0xd8,
    0xa0, 0x80, 0x71, 0x51, 0xd8, 0xd4, 0x98, 0x45, 0x30, 0xb0, 0x7c, 0x59, 0x82, 0x47, 0x6f, 0xbe,
];

/// Test-only knob: DEWPOINT_UPDATE_E2E=1 shortens the first check delay and
/// requests an install when staging finishes. It never bypasses owner admission.
fn e2e_update_test() -> bool {
    std::env::var("DEWPOINT_UPDATE_E2E").is_ok_and(|v| v == "1")
}

type QuitConsent = Box<dyn FnOnce(QuitDecision) + Send>;
type PendingQuit = Arc<Mutex<Option<QuitConsent>>>;
const OWNER_RELEASE_BUDGET: Duration = Duration::from_secs(3);

fn data_restore_pending() -> bool {
    // Only checked on an actual install request or approval, not every frame.
    dewpoint_core::store::data_dir().join("restore-pending.json").try_exists().unwrap_or(true)
}

fn approve_owner_release(
    bridge: &mut crate::ui_backend::UiBackend,
    authorized: bool,
    local_work_pending: bool,
    owner_released: bool,
) -> Result<(), String> {
    if !authorized {
        return Err("No explicit install request; restart was not approved.".into());
    }
    if owner_released {
        return Err("The previous app owner is closed; reopen Dewpoint normally before retrying.".into());
    }
    if local_work_pending {
        return Err("Local jobs or recovery work still pending; restart deferred.".into());
    }
    bridge.release_for_update(OWNER_RELEASE_BUDGET)
}

pub(crate) struct UpdatePoll {
    pub(crate) changed: bool,
    pub(crate) quit: bool,
    pub(crate) note: Option<String>,
}

pub(crate) struct Updater {
    pub(crate) service: UpdaterService,
    source: Arc<download::ReleaseSource>,
    blocked: Arc<Mutex<Option<String>>>,
    pending_quit: PendingQuit,
    install_ticket: Option<Ticket>,
    owner_released: bool,
    e2e: bool,
}
impl Updater {
    pub(crate) fn request_install(&mut self, bridge: &crate::ui_backend::UiBackend, local_work_pending: bool) -> Result<(), String> {
        if self.owner_released {
            return Err("The app owner is closed; reopen Dewpoint normally before retrying.".into());
        }
        if self.install_ticket.is_some() {
            return Err("An update restart is already pending; no second request was sent.".into());
        }
        if !matches!(self.service.snapshot().state, rune_update::machine::View::Ready(_)) {
            return Err("No verified staged update to install. Check for updates first.".into());
        }
        if local_work_pending || data_restore_pending() {
            return Err("Wait for local jobs or recovery work to finish before restarting.".into());
        }
        bridge.update_restart_available()?;
        self.install_ticket = Some(self.service.install());
        Ok(())
    }

    /// SDK download/check can run while a device is connected. Only the UI owns
    /// the engine; the SDK's quit callback must not spawn its helper until this
    /// owner has actually closed. Never approve based on file readiness alone.
    pub(crate) fn poll_update(&mut self, bridge: &mut crate::ui_backend::UiBackend, local_work_pending: bool) -> UpdatePoll {
        let revision = self.service.progress_revision();
        let mut changed = self.service.poll() || revision != self.service.progress_revision();
        let mut note = None;
        let pending = self.pending_quit.lock().ok().and_then(|mut slot| slot.take());
        if let Some(done) = pending {
            changed = true;
            let admitted = approve_owner_release(bridge, self.e2e || self.install_ticket.is_some(),
                local_work_pending || data_restore_pending(), self.owner_released);
            match admitted {
                Ok(()) => {
                    self.owner_released = true;
                    done(QuitDecision::Approved);
                }
                Err(reason) => {
                    note = Some(reason);
                    done(QuitDecision::Deferred);
                }
            }
        }
        if let Some(ticket) = self.install_ticket {
            if let Some(answer) = self.service.take_answer(ticket) {
                self.install_ticket = None;
                changed = true;
                if let Answer::Installed(Err(reason)) = answer {
                    // A denied handoff has already supplied its concrete reason;
                    // only replace it here if the app is now closed and requires
                    // a normal relaunch after a failed SDK install.
                    if self.owner_released {
                        note = Some(format!("Update did not restart: {reason}. Reopen Dewpoint normally before retrying."));
                    } else if reason != "Update cancelled" && note.is_none() {
                        note = Some(format!("Update not installed: {reason}"));
                    }
                }
            }
        }
        let handoff = self.service.take_handoff_quit();
        if handoff && !self.owner_released {
            note = Some("Unexpected update quit request was refused; no verified app-owner release.".into());
            changed = true;
        }
        UpdatePoll { changed, quit: handoff && self.owner_released, note }
    }

    pub(crate) fn blocked_reason(&self) -> Option<String> {
        self.blocked.lock().ok().and_then(|v| v.clone())
    }
    pub(crate) fn history_label(&self) -> String {
        if let Some(reason) = self.blocked_reason() { return format!("Blocked: {reason}"); }
        let snapshot = self.service.snapshot();
        let progress = download_label(snapshot.progress);
        use rune_update::machine::View::*;
        match &snapshot.state {
            Starting => "Starting update check".into(),
            Disabled => "Updates disabled for this installation".into(),
            Idle => "Ready to check for updates".into(),
            Checking => "Checking for updates".into(),
            Downloading(_) => match self.source.resumed_bytes() {
                0 => format!("Downloading and verifying: {progress}"),
                bytes => format!("Downloading and verifying: {progress} (resumed at {:.1} MiB)", bytes as f64 / 1048576.),
            },
            UpToDate => "Up to date".into(),
            Installed(version) => format!("Installed {version}; waiting for restart"),
            Ready(version) => format!("Update {version} verified and ready to install"),
            DownloadRequired(version) => format!("Update {version} not staged; retry download or use verified Setup"),
            Installing(version) => format!("Installing {version}; restart pending"),
            Error(error) => format!("Last check failed: {error}"),
        }
    }
}
impl std::fmt::Debug for Updater {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Updater").field("snapshot", self.service.snapshot()).finish()
    }
}

fn executable_sha256(path: &Path) -> Result<String, String> {
    use rune_update::crypto::{DigestProvider, ShaDigestProvider};
    let mut hasher = ShaDigestProvider.sha256().map_err(|e| e.to_string())?;
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = vec![0; 64 * 1024];
    loop {
        let count = f.read(&mut bytes).map_err(|e| e.to_string())?;
        if count == 0 { break; }
        hasher.update(&bytes[..count]);
    }
    Ok(hasher.finalize().map_err(|e| e.to_string())?.to_hex())
}

fn dependency_license_files(path: &Path) -> Result<BTreeSet<String>, String> {
    let raw = std::fs::read(path).map_err(|e| e.to_string())?;
    let index: serde_json::Value = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    let packages = index.get("packages").and_then(|v| v.as_array()).ok_or("Missing dependency notice index")?;
    if packages.is_empty() || packages.len() > 1024 { return Err("Invalid dependency notice index size".into()); }
    let mut expected = BTreeSet::new();
    let mut groups = BTreeSet::new();
    for package in packages {
        let field = |name: &str| package.get(name).and_then(|v| v.as_str())
            .filter(|s| update_root_policy::safe_component(s)).ok_or("Unsafe dependency notice path");
        let group = format!("{}-{}", field("name")?, field("version")?);
        if !groups.insert(group.clone()) { return Err("Duplicate dependency notice group".into()); }
        let files = package.get("notice_files").and_then(|v| v.as_array()).ok_or("Missing dependency notices")?;
        if files.is_empty() || files.len() > 64 { return Err("Invalid dependency notice count".into()); }
        for file in files {
            let name = file.as_str().filter(|s| update_root_policy::safe_component(s))
                .ok_or("Unsafe dependency notice filename")?;
            if !expected.insert(format!("{group}/{name}")) {
                return Err("Duplicate dependency notice file".into());
            }
        }
    }
    Ok(expected)
}

/// Published packages own their explicit directory only. Do not let the
/// SDK's full-folder transaction take a development/output/user directory.
fn admit_executable(exe: &Path) -> Result<(), String> {
    let mut protected = vec![dewpoint_core::store::data_dir(), dewpoint_ai::store::ai_dir()];
    if let Some(path) = std::env::var_os("DEWPOINT_CARTA_LOG").filter(|s| !s.is_empty()) {
        protected.push(path.into());
    }
    update_root_policy::admit(exe, &protected, executable_sha256, dependency_license_files)
}

/// Recheck from the actual helper immediately before publishing under the
/// SDK install lock, after the parent process has stopped writing.
pub(crate) fn admit_publish(root: &Path, exe_name: &str) -> Result<(), String> {
    if exe_name != "dewpoint.exe" {
        return Err("Unexpected Dewpoint executable name".into());
    }
    admit_executable(&root.join(exe_name))
}

fn record_root_error(blocked: &Mutex<Option<String>>, error: Option<String>) {
    if let Ok(mut slot) = blocked.lock() { *slot = error; }
}

pub(crate) fn start(waker: rune::Waker) -> Option<Updater> {
    let exe = std::env::current_exe().ok()?;
    let data = dewpoint_core::store::data_dir();
    let store = Arc::new(FileUpdateStore::new(data.join("updates.json")));
    let mut config = UpdaterConfig::new("Dewpoint", BUILD_VERSION)
        .with_channels(BuildChannel::Stable, "stable")
        .with_trust(TrustPolicy {
            ed25519_public_keys: vec![RELEASE_PUBLIC_KEY],
            signature_mode: SignatureMode::Required,
            enforce_monotonic_sequence: true,
            ..Default::default()
        });
    let e2e = e2e_update_test();
    config.initial_delay = Duration::from_secs(if e2e { 1 } else { 12 });
    config.check_interval = Duration::from_secs(12 * 60 * 60);
    config.auto_check = true;
    config.auto_install_on_ready = e2e;
    config.install_on_quit = false;
    config.user_agent = Some(format!("dewpoint/{BUILD_VERSION}"));
    let source = Arc::new(download::ReleaseSource::new(
        GitHubReleasesFeed::latest_download("noahs710", "dewpoint"), data,
    ));
    let feed = source.clone();
    let factory_exe: PathBuf = exe.clone();
    let factory_config = config.clone();
    let blocked = Arc::new(Mutex::new(None));
    let init_blocked = blocked.clone();
    let make: MakePlatform = Box::new(move || {
        if let Err(error) = admit_executable(&factory_exe) {
            eprintln!("Dewpoint updates blocked: {error}");
            record_root_error(&init_blocked, Some(error));
            return None;
        }
        WindowsPlatform::build(
            &factory_exe, factory_config, feed.clone(), feed, Some(store), None,
            WindowsOptions { preferred_targets: vec!["windows-x86_64".into()], force_owned: true, ..Default::default() },
        ).map(|platform| platform as Arc<dyn Platform>)
    });
    let pending_quit: PendingQuit = Arc::new(Mutex::new(None));
    let enqueue_quit = pending_quit.clone();
    let quit_blocked = blocked.clone();
    let quit = Arc::new(move |_attempt, done: QuitConsent| {
        match admit_executable(&exe) {
            Ok(()) => {
                record_root_error(&quit_blocked, None);
                // Transfer the approval callback to UI owner poll. The SDK
                // itself has no access to device/session/recovery state.
                match enqueue_quit.lock() {
                    Ok(mut slot) if slot.is_none() => *slot = Some(done),
                    _ => done(QuitDecision::Deferred),
                }
            }
            Err(error) => {
                eprintln!("Dewpoint rejected update handoff: {error}");
                record_root_error(&quit_blocked, Some(error));
                done(QuitDecision::Cancelled);
            }
        }
    });
    Some(Updater {
        source, service: UpdaterService::start(&config, make, None, None, Some(quit), Some(waker)),
        blocked, pending_quit, install_ticket: None, owner_released: false, e2e,
    })
}

const UPDATE_DOWNLOAD: Icon = Icon {
    name: "dewpoint-update-download",
    view: 16.0,
    body: r#"<path d="M8 2.5V10.5M4.75 7.25L8 10.5L11.25 7.25M2.5 13.5H13.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
const UPDATE_REFRESH: Icon = Icon {
    name: "dewpoint-update-refresh",
    view: 16.0,
    body: r#"<path d="M13 8a5 5 0 1 1-1.46-3.54M13 2.75V5.5H10.25" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
const UPDATE_ALERT: Icon = Icon {
    name: "dewpoint-update-alert",
    view: 16.0,
    body: r#"<path d="M8 2.25L14 13H2L8 2.25Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><path d="M8 6.25V9.5M8 11.25V11.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum UpdateMotion {
    Still,
    Spin,
}
fn update_motion(view:&rune_update::machine::View)->UpdateMotion {
    use rune_update::machine::View::*;
    match view {
        Starting|Checking|Downloading(_)|Installing(_)=>UpdateMotion::Spin,
        _=>UpdateMotion::Still,
    }
}

fn update_action(
    icon: &'static Icon,
    title: &str,
    help: &str,
    color: u32,
    active: bool,
    enabled: bool,
    motion: UpdateMotion,
) -> El {
    let mut glyph = rune::icon(icon, 15.0).color(crate::c(color)).a11y_hidden();
    glyph = match motion {
        UpdateMotion::Spin => glyph.looping(LoopSpec::rotation(1.05).fps(24.).essential(true)),
        UpdateMotion::Still => glyph,
    };
    let mut node = row().key("topbar-update")
        .role("button")
        .label(help.to_owned())
        .help(help.to_owned())
        .focusable(enabled)
        .aria_disabled(!enabled)
        .disabled(!enabled)
        .no_window_drag()
        .h(30.0)
        .min_w(32.0)
        .px(8.0)
        .gap(5.0)
        .center_y()
        .radius(9.0)
        .fill(crate::ca(color, if active { 0.22 } else { 0.06 }))
        .border(1.0, crate::ca(color, if active { 0.55 } else { 0.13 }))
        .child(glyph)
        .child(crate::label(title, 11.0, 600.0, color));
    if active && enabled {
        node = node.linear_gradient(std::f32::consts::FRAC_PI_2, [
            (0.0, crate::ca(0xffffff, 0.13)),
            (0.45, crate::ca(0xffffff, 0.02)),
            (1.0, crate::ca(0x000000, 0.10)),
        ]);
    }
    crate::interactive_feedback(node, color, enabled)
}

fn download_label(progress: Option<rune_update::service::Progress>) -> String {
    use rune_update::platform::StageStep;
    match progress {
        Some(p) => match p.step {
            StageStep::Downloading { .. } => p.fraction()
                .map(|f| format!("{}%", (f * 100.).floor() as u32))
                .unwrap_or_else(|| "Loading".into()),
            StageStep::Verifying => "Verifying".into(),
            StageStep::Patching => "Patching".into(),
            StageStep::Unpacking => "Unpacking".into(),
        },
        None => "Loading".into(),
    }
}

#[test]
fn download_progress_handles_unknown_size_and_verification() {
    use rune_update::{platform::StageStep, service::Progress};
    let make = |total| Progress { step: StageStep::Downloading { delta: false }, downloaded: 25, total };
    assert_eq!(download_label(Some(make(100))), "25%");
    assert_eq!(download_label(Some(make(0))), "Loading");
    assert_eq!(download_label(Some(Progress { step: StageStep::Verifying, ..make(100) })), "Verifying");
}
pub(crate) fn topbar_button(p: crate::palette::Palette, s: &State) -> El {
    button(p,s,false)
}

/// Bind clicks to the action the user actually saw, never the newest unrelated state.
/// A check painted just before a download becomes ready cannot authorize an install.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ButtonIntent { Check, Install(String), Inert }
fn button_intent(state: &rune_update::machine::View) -> ButtonIntent {
    use rune_update::machine::View::*;
    match state {
        Ready(version) => ButtonIntent::Install(version.clone()),
        Idle | UpToDate | DownloadRequired(_) | Error(_) => ButtonIntent::Check,
        _ => ButtonIntent::Inert,
    }
}

pub(crate) fn button(p: crate::palette::Palette, s: &State, settings:bool) -> El {
    let Some(updater) = &s.updater else {
        return update_action(&UPDATE_REFRESH, if settings {"Check for updates"}else{"Preview"}, "Updates unavailable in preview builds", crate::MUTED, false, false, UpdateMotion::Still);
    };
    if let Some(reason) = updater.blocked.lock().ok().and_then(|r| r.clone()) {
        let details = format!("{reason}. Use Setup to retain files, or restart from a clean extracted release.");
        return update_action(&UPDATE_ALERT, "Updates blocked",
            "Update directory is not a complete dedicated release. Click for details.", 0xffbd71, true, true, UpdateMotion::Still)
            .on_press(move |s: &mut State| s.action_note = Some(details.clone()));
    }
    let snapshot = updater.service.snapshot();
    let progress = download_label(snapshot.progress);
    let intent=button_intent(&snapshot.state);
    let motion=update_motion(&snapshot.state);
    let (icon, title, help, color, active, enabled) = match &snapshot.state {
        // Ready, blocked and failed states remain clearly highlighted but are
        // stationary. Waiting for user input should never drive presentation.
        rune_update::machine::View::Ready(_) => (&UPDATE_DOWNLOAD, "Install & restart", "Install staged and verified update. Disconnect your idle device and stop the API first.".to_owned(), p.primary, true, true),
        rune_update::machine::View::DownloadRequired(_) => (&UPDATE_REFRESH, "Retry staging", "No verified in-app package yet. Check and retry staging; does not restart.".to_owned(), p.primary, true, true),
        rune_update::machine::View::Installing(_) => (&UPDATE_REFRESH, "Updating", "Applying update and restarting".to_owned(), p.secondary, true, false),
        rune_update::machine::View::Checking => (&UPDATE_REFRESH, "Checking", "Checking for updates".to_owned(), p.secondary, true, false),
        rune_update::machine::View::Downloading(_) => (&UPDATE_DOWNLOAD, progress.as_str(), "Preparing update".to_owned(), p.secondary, true, false),
        rune_update::machine::View::Error(_) => (&UPDATE_REFRESH, "Retry", "Update check failed; try again".to_owned(), 0xffbd71, true, true),
        rune_update::machine::View::Disabled => (&UPDATE_REFRESH, "Updates off", "The updater is unavailable for this installation".to_owned(), crate::MUTED, false, false),
        rune_update::machine::View::Starting => (&UPDATE_REFRESH, "Checking", "Preparing the updater".to_owned(), crate::MUTED, false, false),
        rune_update::machine::View::Installed(_) => (&UPDATE_REFRESH, "Restart pending", "The verified update is installed".to_owned(), p.secondary, false, false),
        _ => (&UPDATE_REFRESH, if settings {"Check for updates"}else{"Updates"}, "Check for updates".to_owned(), crate::MUTED, false, true),
    };
    update_action(icon, title, &help, color, active, enabled, motion)
        .on_press(move |s: &mut State| {
            if let Some(updater) = &s.updater {
                if updater.blocked_reason().is_some() {return;}
                let current=button_intent(&updater.service.snapshot().state);
                if current!=intent {
                    s.action_note=Some("Update status changed. Review the current action.".into());
                    return;
                }
                match intent {
                    ButtonIntent::Install(_) => s.request_update_install(),
                    ButtonIntent::Check => s.request_update_check(),
                    ButtonIntent::Inert => {},
                }
            }
        })
}

#[test]
fn updater_waiting_for_user_never_animates_an_idle_window() {
    use rune_update::machine::View::*;
    fn render(state:&rune_update::machine::View,_:&mut rune::Cx<rune_update::machine::View>)->El {
        update_action(&UPDATE_DOWNLOAD,"Updates","Review updates",0xffbd71,true,true,update_motion(state))
    }
    for state in [Idle,UpToDate,Ready("preview".into()), DownloadRequired("preview".into()),Error("fixture".into()),Installed("preview".into()),Disabled] {
        assert_eq!(update_motion(&state),UpdateMotion::Still);
        let mut rt=rune::Runtime::new(state,render,(320.,100.),rune::Env::new(true,1.));
        rt.frame(0.5);
        assert!(!rt.elements().iter().any(|e|e.loop_phase.is_some()));
        assert!(!rt.step_headless(1.));
    }
    for state in [Starting,Checking,Downloading("preview".into()),Installing("preview".into())] {
        assert_eq!(update_motion(&state),UpdateMotion::Spin);
        let mut rt=rune::Runtime::new(state,render,(320.,100.),rune::Env::new(true,1.));
        rt.frame(0.);
        rt.frame(0.25);
        assert!(rt.elements().iter().any(|e|e.loop_phase.is_some()));
        // A capped loop may request a future wake instead of another immediate frame.
        assert!(rt.animating() || rt.next_wake().is_some());
    }
}

#[test]
fn update_buttons_never_reinterpret_a_stale_click_as_install() {
    use rune_update::machine::View::*;
    let check=button_intent(&Idle);
    assert_eq!(check,ButtonIntent::Check);
    assert_ne!(check,button_intent(&Ready("1.6.3".into())));
    assert_ne!(button_intent(&Ready("1.6.3".into())),button_intent(&Ready("1.6.4".into())));
    for state in [Starting,Checking,Downloading("1.6.3".into()),Installing("1.6.3".into()),Installed("1.6.3".into()),Disabled] {
        assert_eq!(button_intent(&state),ButtonIntent::Inert);
    }
}

#[test]
fn update_quit_consent_never_releases_owner_without_explicit_ready_intent() {
    use crate::{engine_session::EngineSession, ui_backend::UiBackend};
    use dewpoint_core::store::Store;
    let (mut backend, owner) = UiBackend::owned(EngineSession::from_caller_store(Store::load_in_memory()).unwrap());
    assert!(approve_owner_release(&mut backend, false, false, false).is_err());
    assert!(!backend.is_closed());
    assert!(approve_owner_release(&mut backend, true, true, false).is_err());
    assert!(!backend.is_closed());
    assert!(approve_owner_release(&mut backend, true, false, true).is_err());
    assert!(!backend.is_closed());
    assert!(approve_owner_release(&mut backend, true, false, false).is_ok());
    assert!(backend.is_closed());
    assert!(owner.shutdown(Duration::from_secs(1)).is_none());
}

#[test]
fn failed_update_swap_requires_restoration_before_reopen() {
    use rune_update::handoff::windows::{step_plain_swap, PlainSwapState as State, PlainSwapEffect as Effect, PlainSwapEvent as Event};
    let mut state = State::Staged;
    assert_eq!(step_plain_swap(&mut state, Event::Begin), Effect::MoveOldAside);
    assert_eq!(step_plain_swap(&mut state, Event::OldMovedAside), Effect::PlaceNew);
    assert_eq!(step_plain_swap(&mut state, Event::PlaceNewFailed("locked".into())), Effect::RestoreOld);
    let mut failed = state.clone();
    assert!(matches!(step_plain_swap(&mut failed, Event::RestoreFailed("locked".into())), Effect::DoneFailed { rollback_error: Some(_), .. }));
    assert!(matches!(step_plain_swap(&mut state, Event::OldRestored), Effect::DoneRolledBack { .. }));
    assert_eq!(state, State::RolledBack);
}
