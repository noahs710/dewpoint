//! Actual app-owned notification-area lifecycle. Nothing is registered in default,
//! headless or synthetic Runtime paths; only the explicit owned native app calls run.
use crate::{State, hud_native::TrayIntent};
#[derive(Clone, Debug, Default)]
pub struct TrayLifecycle {
    configured: bool,
    observed: Option<bool>,
    quitting: bool,
}
impl TrayLifecycle {
    pub fn configured(&self) -> bool {
        self.configured
    }
    pub fn shown(&self) -> bool {
        self.configured && self.observed == Some(true)
    }
    pub fn quitting(&self) -> bool {
        self.quitting
    }
    pub fn configure(&mut self) {
        self.configured = true;
    }
    /// Losing a previously available host requires restoring primary accessibility.
    pub fn observe(&mut self, shown: Option<bool>) -> bool {
        let restore = self.shown() && shown != Some(true) && !self.quitting;
        self.observed = shown;
        restore
    }
    pub fn quit(&mut self) {
        self.quitting = true;
    }
}
#[cfg(feature = "native-tray")]
fn icon() -> rune::TrayIcon {
    const N: u32 = 32;
    // Exactly the 32px frame embedded in the executable and shortcut icon.
    let rgba = include_bytes!("../../assets/icon-rgba32.bin").to_vec();
    rune::TrayIcon::rgba(N, N, rgba)
}
#[cfg(feature = "native-tray")]
pub fn run_owned(app: rune::App<State>) {
    use std::sync::{Arc, Mutex};
    let tray = Arc::new(Mutex::new(None::<rune::Tray>));
    let held = tray.clone();
    let handle = app.handle();
    let mut attempted = false;
    app.on_ready(move |window| {
        // Refresh the authoritative native primary handle on every ready
        // lifetime, including recreation. The tray host itself is created once.
        let window = window.clone();
        handle.update(move |state,_|state.primary_voice_window.bind(window));
        if attempted {
            return;
        }
        attempted = true;
        let previous = handle.clone();
        let events = handle.clone();
        match rune::Tray::new(crate::hud_native::tray_spec(icon()), move |ev| {
            match crate::hud_native::tray_event_intent(ev) {
                Some(TrayIntent::OpenPrimary {
                    activation_token: Some(token),
                }) => events.activate(token),
                Some(TrayIntent::OpenPrimary {
                    activation_token: None,
                }) => events.open(),
                Some(TrayIntent::Page(page)) => {
                    events.update(move |state, _| state.page(page));
                    events.open();
                }
                Some(TrayIntent::ToggleHud) => events.update(|state, tx| state.toggle_hud(tx)),
                Some(TrayIntent::GracefulQuit) => events.update(|state, tx| {
                    state.tray_lifecycle.quit();
                    tx.quit();
                }),
                Some(TrayIntent::HostVisibility(shown)) => {
                    let restore = events.clone();
                    events.update(move |state, _| {
                        if state.tray_lifecycle.observe(Some(shown)) {
                            restore.open();
                        }
                    });
                }
                None => {}
            }
        }) {
            Ok(registered) => {
                let shown = registered.host_shown();
                *held.lock().unwrap_or_else(|p| p.into_inner()) = Some(registered);
                previous.update(move |state, _| {
                    state.tray_lifecycle.observe(shown);
                });
            }
            Err(e) => {
                eprintln!("Dewpoint tray unavailable; close quits safely: {e}");
                previous.update(|state, _| {
                    state.tray_lifecycle.observe(Some(false));
                });
            }
        }
    })
    .run();
    drop(tray.lock().unwrap_or_else(|p| p.into_inner()).take());
}
#[cfg(not(feature = "native-tray"))]
pub fn run_owned(app: rune::App<State>) {
    let handle=app.handle();
    app.on_ready(move |window| {
        let window=window.clone();
        handle.update(move |state,_|state.primary_voice_window.bind(window));
    }).run();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_hides_until_actual_host_observed_and_restore_on_loss() {
        let mut t = TrayLifecycle::default();
        assert!(!t.shown());
        assert!(!t.configured());
        t.configure();
        assert!(!t.shown());
        assert!(!t.observe(Some(false)));
        assert!(!t.observe(Some(true)));
        assert!(t.shown());
        assert!(t.observe(Some(false)));
        assert!(!t.shown());
        assert!(!t.observe(None));
        t.observe(Some(true));
        t.quit();
        assert!(t.quitting());
        assert!(!t.observe(Some(false)));
    }
}
