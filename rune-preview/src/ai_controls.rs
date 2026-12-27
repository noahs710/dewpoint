//! Optional local-AI install and enable controls for Settings.
use crate::{MUTED, State, TEXT, ca, label};
use rune::{El, col, el, row};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub(crate) struct AiService {
    install_progress: Arc<Mutex<Option<dewpoint_ai::InstallProgress>>>,
    install_result: Arc<Mutex<Option<Result<dewpoint_ai::InstallReport, dewpoint_ai::InstallError>>>>,
    cancel: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    waker: Option<rune::Waker>,
    last_progress: Option<dewpoint_ai::InstallProgress>,
    last_result: Option<Result<dewpoint_ai::InstallReport, dewpoint_ai::InstallError>>,
    last_status: Option<dewpoint_ai::Status>,
}

impl std::fmt::Debug for AiService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiService")
            .field("progress", &*self.install_progress.lock().unwrap())
            .field("result", &*self.install_result.lock().unwrap())
            .finish()
    }
}

impl Default for AiService {
    fn default() -> Self {
        Self {
            install_progress: Arc::new(Mutex::new(None)),
            install_result: Arc::new(Mutex::new(None)),
            cancel: Arc::new(AtomicBool::new(false)),
            worker: None,
            waker: None,
            last_progress: None,
            last_result: None,
            last_status: None,
        }
    }
}

pub(crate) fn start(waker: rune::Waker) -> Option<AiService> {
    Some(AiService { waker: Some(waker), ..AiService::default() })
}

impl AiService {
    pub(crate) fn status(&self) -> dewpoint_ai::Status {
        dewpoint_ai::status()
    }
    pub(crate) fn install_progress(&self) -> Option<dewpoint_ai::InstallProgress> {
        self.install_progress.lock().unwrap().clone()
    }
    pub(crate) fn install_result(&self) -> Option<Result<dewpoint_ai::InstallReport, dewpoint_ai::InstallError>> {
        self.install_result.lock().unwrap().clone()
    }
    pub(crate) fn request_install(&mut self) {
        if self.worker.as_ref().map(|h| !h.is_finished()).unwrap_or(false) {
            return;
        }
        self.cancel.store(false, Ordering::SeqCst);
        *self.install_progress.lock().unwrap() = None;
        *self.install_result.lock().unwrap() = None;
        self.last_progress = None;
        self.last_result = None;
        let progress = self.install_progress.clone();
        let result = self.install_result.clone();
        let cancel = self.cancel.clone();
        let waker = self.waker.clone();
        self.worker = Some(std::thread::spawn(move || {
            let cb_progress = progress.clone();
            let waker_for_progress = waker.clone();
            let mut progress_cb = move |p: &dewpoint_ai::InstallProgress| {
                *cb_progress.lock().unwrap() = Some(p.clone());
                if let Some(w) = &waker_for_progress {
                    w();
                }
            };
            let cancel_cb = || cancel.load(Ordering::SeqCst);
            let res = dewpoint_ai::install(&mut progress_cb, &cancel_cb);
            *result.lock().unwrap() = Some(res);
            if let Some(w) = &waker {
                w();
            }
        }));
    }
    pub(crate) fn cancel_install(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
    pub(crate) fn request_uninstall(&mut self) {
        let _ = dewpoint_ai::uninstall();
    }
    pub(crate) fn toggle_enabled(&mut self) {
        let status = dewpoint_ai::status();
        let _ = dewpoint_ai::store::set_enabled_in(&status.dir, !status.enabled);
    }
    pub(crate) fn poll(&mut self) -> bool {
        let mut changed = false;
        let progress = self.install_progress.lock().unwrap().clone();
        if progress != self.last_progress {
            self.last_progress = progress;
            changed = true;
        }
        let result = self.install_result.lock().unwrap().clone();
        if result != self.last_result {
            self.last_result = result;
            if let Some(handle) = self.worker.take() {
                let _ = handle.join();
            }
            changed = true;
        }
        let status = dewpoint_ai::status();
        if self.last_status.as_ref() != Some(&status) {
            self.last_status = Some(status);
            changed = true;
        }
        changed
    }
}

pub(crate) fn view(p: crate::palette::Palette, s: &State) -> El {
    let Some(service) = &s.ai else {
        return label("Local AI is available in the normal Windows release.", 11., 400., MUTED);
    };
    let status = s.ai_status.clone().unwrap_or_else(|| service.status());
    let progress = s.ai_install_progress.clone();
    let result = service.install_result();
    let state_text = match status.state {
        dewpoint_ai::InstallState::NotInstalled => "Not installed",
        dewpoint_ai::InstallState::Partial => "Partial",
        dewpoint_ai::InstallState::Installed => "Installed",
    };
    let mut card = col().key("local-ai").gap(7.)
        .child(label("LOCAL AI", 11., 600., MUTED))
        .child(label(
            format!("{} - {} of {} bytes on disk", state_text, status.installed_bytes, dewpoint_ai::disk_bytes()),
            11., 450., TEXT,
        ))
        .child(label(
            format!("Download size: {} bytes", dewpoint_ai::download_bytes()),
            10., 400., MUTED,
        ));
    if let Some(progress) = &progress {
        card = card.child(label(
            format!("{}: {}% ({}/{} bytes)", progress.phase.as_str(), progress.percent(), progress.overall_done, progress.overall_total),
            11., 450., TEXT,
        ));
    }
    if let Some(result) = &result {
        let text = match result {
            Ok(report) => format!("Installed {} components.", report.installed.len()),
            Err(err) => format!("Install failed: {err}"),
        };
        card = card.child(label(text, 11., 450., if result.is_ok() { TEXT } else { 0xffbd71 }));
    }
    let mut buttons = row().gap(6.);
    if progress.is_none() {
        buttons = buttons.child(
            el().key("ai-install").role("button").label("Install local AI")
                .focusable(true).radius(12.).px(12.).h(30.).center()
                .fill(ca(p.primary, 0.18)).border(1., ca(p.primary, 0.35))
                .on_press(|s: &mut State| s.request_ai_install())
                .child(label("Install", 11., 600., p.primary)),
        );
    } else {
        buttons = buttons.child(
            el().key("ai-cancel").role("button").label("Cancel install")
                .focusable(true).radius(12.).px(12.).h(30.).center()
                .fill(ca(p.primary, 0.13)).border(1., ca(p.primary, 0.24))
                .on_press(|s: &mut State| s.request_ai_cancel())
                .child(label("Cancel", 11., 600., p.primary)),
        );
    }
    if status.state != dewpoint_ai::InstallState::NotInstalled {
        buttons = buttons.child(
            el().key("ai-uninstall").role("button").label("Uninstall local AI")
                .focusable(true).radius(12.).px(12.).h(30.).center()
                .fill(ca(p.primary, 0.13)).border(1., ca(p.primary, 0.24))
                .on_press(|s: &mut State| s.request_ai_uninstall())
                .child(label("Uninstall", 11., 600., p.primary)),
        );
    }
    if status.state == dewpoint_ai::InstallState::Installed {
        buttons = buttons.child(
            el().key("ai-enable").role("button").label("Toggle AI voice")
                .focusable(true).radius(12.).px(12.).h(30.).center()
                .fill(ca(p.primary, 0.13)).border(1., ca(p.primary, 0.24))
                .on_press(|s: &mut State| s.toggle_ai_enabled())
                .child(label(if status.enabled { "Disable" } else { "Enable" }, 11., 600., p.primary)),
        );
    }
    card = card.child(buttons);
    card = card.child(label(
        format!("AI voice: {}", if status.enabled { "enabled" } else { "disabled" }),
        10., 400., MUTED,
    ));
    card = card.child(label("Models stay on this PC; downloaded from pinned sources.", 10., 400., MUTED));
    card
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::{State, view};

    #[test]
    fn settings_page_renders_ai_card() {
        let mut state = State::default();
        state.page(6);
        state.ai = Some(AiService::default());
        state.ai_status = Some(dewpoint_ai::status());
        let mut rt = rune::Runtime::new(state, view, (1440., 1800.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        assert!(rt.find("local-ai").is_some());
        assert!(rt.find("ai-install").is_some());
    }
}
