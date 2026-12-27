//! Explicit optional local-AI component management. Installing the pinned files
//! does not start microphone/screen capture, and the native app has no AI
//! inference bridge yet.
use crate::{DIM, MUTED, State, TEXT, ca, interactive_feedback, label};
use dewpoint_ai::{InstallError, InstallProgress, InstallState, Status};
use rune::{El, col, el, row};
use std::{
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JobKind {
    Install,
    Uninstall,
    Refresh,
    DisablePreference,
}
impl JobKind {
    fn pending_label(self) -> &'static str {
        match self {
            Self::Install => "Preparing local AI installation…",
            Self::Uninstall => "Removing installed local AI components…",
            Self::Refresh => "Checking local components…",
            Self::DisablePreference => "Clearing the stored AI preference…",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Notice {
    text: String,
    failed: bool,
}
impl Notice {
    fn success(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            failed: false,
        }
    }
    fn failure(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            failed: true,
        }
    }
}
struct Completion {
    notice: Notice,
    status: Status,
}
#[derive(Default)]
struct JobUpdates {
    progress: Option<InstallProgress>,
    completion: Option<Completion>,
}
struct RunningJob {
    kind: JobKind,
    updates: Arc<Mutex<JobUpdates>>,
    cancel: Arc<AtomicBool>,
    // A completed worker only has its wake call remaining; don't join on UI thread.
    _worker: JoinHandle<()>,
}

// Only independent UI snapshots are protected. Worker panics are separately reported.
fn lock_updates(updates: &Mutex<JobUpdates>) -> MutexGuard<'_, JobUpdates> {
    updates.lock().unwrap_or_else(|poison| poison.into_inner())
}

pub(crate) struct AiService {
    status: Status,
    running: Option<RunningJob>,
    progress: Option<InstallProgress>,
    notice: Option<Notice>,
    confirm_uninstall: bool,
    waker: Option<rune::Waker>,
}
impl std::fmt::Debug for AiService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiService")
            .field("state", &self.status.state)
            .field("job", &self.running.as_ref().map(|job| job.kind))
            .field("progress", &self.progress)
            .field("notice", &self.notice)
            .finish()
    }
}
pub(crate) fn start(waker: rune::Waker) -> Option<AiService> {
    // Read-only initial snapshot; not an install, capture, or inference request.
    Some(AiService::new(dewpoint_ai::status(), Some(waker)))
}
impl AiService {
    fn new(status: Status, waker: Option<rune::Waker>) -> Self {
        Self {
            status,
            running: None,
            progress: None,
            notice: None,
            confirm_uninstall: false,
            waker,
        }
    }
    pub(crate) fn status(&self) -> Status {
        self.status.clone()
    }
    pub(crate) fn install_progress(&self) -> Option<InstallProgress> {
        self.progress.clone()
    }
    fn busy(&self) -> bool {
        self.running.is_some()
    }
    fn cancelling(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|job| job.cancel.load(Ordering::Relaxed))
    }
    pub(crate) fn request_install(&mut self) {
        if !self.busy() && self.status.state != InstallState::Installed {
            self.start_job(JobKind::Install);
        }
    }
    pub(crate) fn cancel_install(&self) {
        if let Some(job) = &self.running {
            if job.kind == JobKind::Install {
                // Independent cancellation flag, no other memory is published through it.
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
    }
    pub(crate) fn request_uninstall(&mut self) {
        if self.busy() || self.status.state == InstallState::NotInstalled {
            return;
        }
        if !self.confirm_uninstall {
            self.confirm_uninstall = true;
            return;
        }
        self.start_job(JobKind::Uninstall);
    }
    fn cancel_uninstall(&mut self) {
        self.confirm_uninstall = false;
    }
    fn request_refresh(&mut self) {
        self.start_job(JobKind::Refresh);
    }
    pub(crate) fn toggle_enabled(&mut self) {
        // The flag alone isn't proof of an inference runtime. Only clearing a
        // previously saved flag is supported until native inference is wired.
        if self.status.enabled {
            self.start_job(JobKind::DisablePreference);
        }
    }
    fn start_job(&mut self, kind: JobKind) {
        let dir = self.status.dir.clone();
        self.spawn_job(kind, move |updates, cancel, waker| {
            let notice = match kind {
                JobKind::Install => install(&dir, updates, cancel, waker),
                JobKind::Uninstall => match dewpoint_ai::uninstall_in(&dir) {
                    Ok(()) => Notice::success("Installed local AI components removed."),
                    Err(err) => Notice::failure(format!("Uninstall failed: {err}")),
                },
                JobKind::Refresh => Notice::success("Local component status refreshed."),
                JobKind::DisablePreference => match dewpoint_ai::store::set_enabled_in(&dir, false)
                {
                    Ok(_) => Notice::success("Stored AI preference cleared."),
                    Err(err) => Notice::failure(format!("Unable to clear AI preference: {err}")),
                },
            };
            Completion {
                notice,
                status: dewpoint_ai::status_in(&dir),
            }
        });
    }
    fn spawn_job(
        &mut self,
        kind: JobKind,
        task: impl FnOnce(&Arc<Mutex<JobUpdates>>, &AtomicBool, &Option<rune::Waker>) -> Completion
        + Send
        + 'static,
    ) {
        // Progress is absent before the first network callback; admission must
        // instead use the active job state, including early errors or cancellation.
        if self.busy() {
            return;
        }
        self.confirm_uninstall = false;
        self.progress = None;
        self.notice = None;
        let updates = Arc::new(Mutex::new(JobUpdates::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_updates = Arc::clone(&updates);
        let worker_cancel = Arc::clone(&cancel);
        let waker = self.waker.clone();
        let last_status = self.status.clone();
        match std::thread::Builder::new().name("dewpoint-local-ai-store".into()).spawn(move || {
            // Always publish completion before waking, even for unexpected panics.
            let completion = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                task(&worker_updates, &worker_cancel, &waker)
            })).unwrap_or_else(|_| Completion {
                notice: Notice::failure("Local component worker stopped unexpectedly; refresh status before retrying."),
                status: last_status,
            });
            lock_updates(&worker_updates).completion = Some(completion);
            if let Some(wake) = waker { wake(); }
        }) {
            Ok(worker) => self.running = Some(RunningJob { kind, updates, cancel, _worker: worker }),
            Err(err) => self.notice = Some(Notice::failure(format!("Cannot start local component worker: {err}"))),
        }
    }
    pub(crate) fn poll(&mut self) -> bool {
        let Some(job) = &self.running else {
            return false;
        };
        let (progress, completion) = {
            let mut updates = lock_updates(&job.updates);
            (updates.progress.clone(), updates.completion.take())
        };
        if let Some(completion) = completion {
            // Worker has completed disk activity; only wake may remain.
            self.running = None;
            self.progress = None;
            self.status = completion.status;
            self.notice = Some(completion.notice);
            return true;
        }
        let changed = self.progress != progress;
        if changed {
            self.progress = progress;
        }
        changed
    }
}
impl Drop for AiService {
    fn drop(&mut self) {
        // Cooperatively cancel an installation on shutdown: don't wait for network.
        self.cancel_install();
    }
}

fn install(
    dir: &std::path::Path,
    updates: &Mutex<JobUpdates>,
    cancel: &AtomicBool,
    waker: &Option<rune::Waker>,
) -> Notice {
    let mut progress = |p: &InstallProgress| {
        lock_updates(updates).progress = Some(p.clone());
        if let Some(wake) = waker {
            wake();
        }
    };
    match dewpoint_ai::install_in(dir, &mut progress, &|| cancel.load(Ordering::Relaxed)) {
        Ok(report) => Notice::success(format!(
            "{} component(s) installed; {} already present.",
            report.installed.len(),
            report.skipped.len()
        )),
        Err(InstallError::Cancelled) => {
            Notice::success("Installation cancelled; verified components already placed are kept.")
        }
        Err(err) => Notice::failure(format!("Install failed: {err}")),
    }
}

fn copy(value: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    label(value, size, weight, color)
        .wrap_anywhere()
        .min_w(0.)
}
fn button(p: crate::palette::Palette, key: &'static str, title: &'static str, enabled: bool) -> El {
    interactive_feedback(
        el().key(key)
            .role("button")
            .label(title)
            .focusable(enabled)
            .disabled(!enabled)
            .aria_disabled(!enabled)
            .radius(8.)
            .px(10.)
            .h(32.)
            .center()
            .fill(ca(p.primary, if enabled { 0.14 } else { 0.05 }))
            .border(1., ca(p.primary, if enabled { 0.24 } else { 0.09 }))
            .child(label(
                title,
                11.,
                600.,
                if enabled { p.primary } else { DIM },
            )),
        p.primary,
        enabled,
    )
}
fn mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024. * 1024.))
}

pub(crate) fn view(p: crate::palette::Palette, s: &State) -> El {
    let Some(service) = &s.ai else {
        return copy(
            "Manage optional local AI components in the normal Windows release. Preview/simulator do not access the AI store.",
            11.,
            400.,
            MUTED,
        );
    };
    let status = &service.status;
    let state_text = match status.state {
        InstallState::NotInstalled => "Not installed",
        InstallState::Partial => "Partial installation",
        InstallState::Installed => "Components installed",
    };
    let mut card = col().key("local-ai").gap(7.).w_full().min_w(0.)
        .child(copy("OPTIONAL LOCAL AI COMPONENTS", 11., 600., MUTED))
        .child(copy(format!("{state_text} · {}/{} components · {} of {} on disk", status.ok_count, status.components.len(), mib(status.installed_bytes), mib(dewpoint_ai::disk_bytes())), 11., 450., TEXT))
        .child(copy(format!("Remaining download: {} (full install: {})", mib(status.missing_bytes), mib(status.download_bytes_total)), 11., 400., MUTED))
        .child(copy("Whisper tiny.en and SmolVLM-256M components stay on this PC. Installing files does not start voice or screen capture; AI inference is not connected to the native app yet. Existing voice commands are controlled separately above.", 11., 400., MUTED));
    if let Some(job) = &service.running {
        if let Some(progress) = &service.progress {
            card = card.child(
                copy(
                    format!(
                        "{}: {}% ({} of {})",
                        progress.phase.as_str(),
                        progress.percent(),
                        mib(progress.overall_done),
                        mib(progress.overall_total)
                    ),
                    11.,
                    450.,
                    TEXT,
                )
                .role("status"),
            );
        } else {
            card = card.child(copy(job.kind.pending_label(), 11., 450., TEXT).role("status"));
        }
        if job.kind == JobKind::Install {
            let cancelling = service.cancelling();
            card = card.child(
                button(
                    p,
                    "ai-cancel",
                    if cancelling {
                        "Cancelling…"
                    } else {
                        "Cancel install"
                    },
                    !cancelling,
                )
                .on_press(|s: &mut State| s.request_ai_cancel()),
            );
        }
    } else if service.confirm_uninstall {
        card = card.child(copy("Remove these downloaded runtimes, models and their AI configuration from the local AI store? Other Dewpoint settings and session data are not removed.", 11., 500., TEXT))
            .child(row().gap(6.)
                .child(button(p, "ai-confirm-uninstall", "Remove local AI", true).on_press(|s: &mut State| s.request_ai_uninstall()))
                .child(button(p, "ai-keep", "Keep files", true).on_press(|s: &mut State| if let Some(ai) = s.ai_service() { ai.cancel_uninstall(); })));
    } else {
        let mut buttons = row().gap(6.);
        if status.state != InstallState::Installed {
            buttons = buttons.child(
                button(
                    p,
                    "ai-install",
                    if status.state == InstallState::Partial {
                        "Repair install"
                    } else {
                        "Install local AI"
                    },
                    true,
                )
                .on_press(|s: &mut State| s.request_ai_install()),
            );
        }
        if status.state != InstallState::NotInstalled {
            buttons = buttons.child(
                button(p, "ai-uninstall", "Uninstall", true)
                    .on_press(|s: &mut State| s.request_ai_uninstall()),
            );
        }
        buttons = buttons.child(button(p, "ai-refresh", "Refresh", true).on_press(
            |s: &mut State| {
                if let Some(ai) = s.ai_service() {
                    ai.request_refresh();
                }
            },
        ));
        card = card.child(buttons);
        if status.enabled {
            card = card
                .child(copy(
                    "An old saved AI preference is on, but no native AI runtime is active.",
                    11.,
                    400.,
                    0xffbd71,
                ))
                .child(
                    button(p, "ai-disable-preference", "Clear old AI preference", true)
                        .on_press(|s: &mut State| s.toggle_ai_enabled()),
                );
        }
    }
    if let Some(notice) = &service.notice {
        card = card.child(
            copy(
                &notice.text,
                11.,
                450.,
                if notice.failed { 0xffbd71 } else { TEXT },
            )
            .role("status"),
        );
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view;
    use std::{path::PathBuf, sync::mpsc, time::Duration};

    fn fixture(state: InstallState) -> Status {
        // Synthetic snapshot; no environment lookup or actual AI directory.
        Status {
            dir: PathBuf::from("synthetic-ai-fixture-never-opened"),
            state,
            enabled: false,
            components: vec![],
            download_bytes_total: 359_335_858,
            missing_bytes: if state == InstallState::Installed {
                0
            } else {
                359_335_858
            },
            installed_bytes: if state == InstallState::Installed {
                375_194_635
            } else {
                0
            },
            ok_count: 0,
        }
    }
    fn complete(service: &mut AiService) {
        // Test-double worker is bounded by its synthetic body; app never waits.
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !service.running.as_ref().unwrap()._worker.is_finished() {
            assert!(
                std::time::Instant::now() < deadline,
                "fixture worker timed out"
            );
            std::thread::yield_now();
        }
        assert!(service.poll());
    }

    #[test]
    fn terminal_outcome_clears_progress_and_allows_retry_without_real_store() {
        let mut service = AiService::new(fixture(InstallState::NotInstalled), None);
        let (released, barrier) = mpsc::channel();
        let (progress_ready, progress_observed) = mpsc::channel();
        service.spawn_job(JobKind::Install, move |updates, cancel, _| {
            lock_updates(updates).progress = Some(InstallProgress {
                component_index: 1,
                component_count: 2,
                component_id: "fixture",
                label: "fixture",
                phase: dewpoint_ai::InstallPhase::Downloading,
                component_done: 2,
                component_total: 10,
                overall_done: 2,
                overall_total: 20,
            });
            progress_ready.send(()).unwrap();
            barrier.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(cancel.load(Ordering::Relaxed));
            Completion {
                notice: Notice::failure("fixture transfer cancelled"),
                status: fixture(InstallState::Partial),
            }
        });
        assert!(service.busy()); // No initial progress required for admission.
        service.spawn_job(JobKind::Uninstall, |_, _, _| panic!("second job admitted"));
        assert_eq!(service.running.as_ref().unwrap().kind, JobKind::Install);
        progress_observed.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(service.poll());
        assert_eq!(service.install_progress().unwrap().percent(), 10);
        service.cancel_install();
        assert!(service.cancelling());
        released.send(()).unwrap();
        complete(&mut service);
        assert!(!service.busy());
        assert!(service.install_progress().is_none());
        assert_eq!(service.status.state, InstallState::Partial);
        assert!(service.notice.as_ref().unwrap().failed);
        service.spawn_job(JobKind::Install, |_, _, _| Completion {
            notice: Notice::success("fixture repaired"),
            status: fixture(InstallState::Installed),
        });
        complete(&mut service);
        assert!(!service.busy());
        assert!(!service.notice.as_ref().unwrap().failed);
        assert_eq!(service.status.state, InstallState::Installed);
    }

    #[test]
    fn settings_requires_second_uninstall_click_and_never_offers_fake_activation() {
        let mut state = State::default();
        state.page(6);
        state.ai = Some(AiService::new(fixture(InstallState::Installed), None));
        let mut rt = rune::Runtime::new(state, view, (1440., 1800.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        assert!(rt.find("local-ai").is_some());
        assert!(rt.find("ai-enable").is_none());
        assert!(rt.find("ai-install").is_none());
        rt.click("ai-uninstall");
        rt.frame(0.0);
        assert!(rt.state.ai.as_ref().unwrap().confirm_uninstall);
        assert!(!rt.state.ai.as_ref().unwrap().busy());
        assert!(rt.find("ai-confirm-uninstall").is_some());
        rt.click("ai-keep");
        rt.frame(0.0);
        assert!(!rt.state.ai.as_ref().unwrap().confirm_uninstall);
        assert!(!rt.state.ai.as_ref().unwrap().busy());
    }
}
