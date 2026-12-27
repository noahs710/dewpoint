//! Signed GitHub Release updates through Rune's native updater service.
use crate::{BUILD_VERSION, MUTED, State, TEXT, ca, label};
use rune::{El, col, el, row};
use rune_update::{
    config::UpdaterConfig,
    feed::GitHubReleasesFeed,
    model::BuildChannel,
    platform::Platform,
    service::{MakePlatform, QuitDecision, UpdaterService},
    store::FileUpdateStore,
    transport::UreqTransport,
    trust::{SignatureMode, TrustPolicy},
    windows::{WindowsOptions, WindowsPlatform},
};
use std::{path::PathBuf, sync::Arc, time::Duration};

// Ed25519 verifying key for signed latest.json manifests (hex 9480a26e0a36853b7e713201ff8263d8a0807151d8d4984530b07c5982476fbe).
const RELEASE_PUBLIC_KEY: [u8; 32] = [
    0x94, 0x80, 0xa2, 0x6e, 0x0a, 0x36, 0x85, 0x3b, 0x7e, 0x71, 0x32, 0x01, 0xff, 0x82, 0x63, 0xd8,
    0xa0, 0x80, 0x71, 0x51, 0xd8, 0xd4, 0x98, 0x45, 0x30, 0xb0, 0x7c, 0x59, 0x82, 0x47, 0x6f, 0xbe,
];

/// Test-only knob: DEWPOINT_UPDATE_E2E=1 shortens the first check delay to 1s and installs
/// as soon as a verified update is staged. Production defaults are unchanged.
fn e2e_update_test() -> bool {
    std::env::var("DEWPOINT_UPDATE_E2E").is_ok_and(|v| v == "1")
}

pub(crate) struct Updater { pub(crate) service: UpdaterService }
impl std::fmt::Debug for Updater {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Updater").field("snapshot", self.service.snapshot()).finish()
    }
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
    let feed = Arc::new(GitHubReleasesFeed::latest_download("noahs710", "dewpoint"));
    let transport = Arc::new(UreqTransport::new());
    let factory_exe: PathBuf = exe.clone();
    let factory_config = config.clone();
    let make: MakePlatform = Box::new(move || {
        WindowsPlatform::build(
            &factory_exe, factory_config, feed, transport, Some(store), None,
            WindowsOptions { preferred_targets: vec!["windows-x86_64".into()], force_owned: true, ..Default::default() },
        ).map(|platform| platform as Arc<dyn Platform>)
    });
    let quit = Arc::new(|_attempt, done: Box<dyn FnOnce(QuitDecision) + Send>| done(QuitDecision::Approved));
    Some(Updater { service: UpdaterService::start(&config, make, None, None, Some(quit), Some(waker)) })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action { Check, Install, Download }

fn status(answer: &rune_update::machine::View) -> (&'static str, Action) {
    use rune_update::machine::View::*;
    match answer {
        Starting => ("Preparing signed updates...", Action::Check),
        Disabled => ("Updates are unavailable for this install.", Action::Check),
        Idle => ("Automatic update checks are on.", Action::Check),
        Checking => ("Checking GitHub Releases...", Action::Check),
        Downloading(version) => { let _ = version; ("Downloading and verifying...", Action::Check) },
        UpToDate => ("Dewpoint is up to date.", Action::Check),
        Installed(version) => { let _ = version; ("Update installed.", Action::Check) },
        Ready(version) => { let _ = version; ("Verified update ready to install.", Action::Install) },
        DownloadRequired(version) => { let _ = version; ("Update available from GitHub Releases.", Action::Download) },
        Installing(version) => { let _ = version; ("Applying update and restarting...", Action::Check) },
        Error(_) => ("Update check failed. Try again.", Action::Check),
    }
}

pub(crate) fn view(p: crate::palette::Palette, s: &State) -> El {
    let Some(updater) = &s.updater else {
        return label("Automatic signed updates are available in the normal Windows release.", 11., 400., MUTED);
    };
    let snapshot = updater.service.snapshot();
    let (message, action) = status(&snapshot.state);
    let button = match action {
        Action::Install => el().key("update-install").role("button").label("Install verified update and restart")
            .focusable(true).radius(12.).px(12.).h(30.).center()
            .fill(ca(p.primary, 0.18)).border(1., ca(p.primary, 0.35))
            .on_press(|s: &mut State| s.request_update_install())
            .child(label("Install and restart", 11., 600., p.primary)),
        Action::Download => el().key("update-download").role("button").label("Open the GitHub Releases download")
            .focusable(true).radius(12.).px(12.).h(30.).center()
            .fill(ca(p.primary, 0.18)).border(1., ca(p.primary, 0.35))
            .on_press(|s: &mut State| s.request_update_install())
            .child(label("Download update", 11., 600., p.primary)),
        Action::Check => el().key("update-check").role("button").label("Check for updates")
            .focusable(true).radius(12.).px(12.).h(30.).center()
            .fill(ca(p.primary, 0.13)).border(1., ca(p.primary, 0.24))
            .on_press(|s: &mut State| s.request_update_check())
            .child(label("Check now", 11., 600., p.primary)),
    };
    col().key("signed-updater").gap(7.)
        .child(row().center_y().gap(8.)
            .child(label(format!("Version {}", snapshot.version), 11., 500., MUTED).grow(1.))
            .child(button))
        .child(label(message, 11., 450., if matches!(snapshot.state, rune_update::machine::View::Error(_)) { 0xffbd71 } else { TEXT }).wrap_anywhere())
        .child(label("Signed release packages - automatic checks every 12 hours", 10., 400., MUTED))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{State, view};

    #[test]
    fn settings_page_renders_updater_states_without_network() {
        let mut state = State::default();
        state.page(6);
        let mut rt = rune::Runtime::new(state, view, (1440., 1800.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        assert!(rt.find("signed-updater").is_none());
        let fallback = rt
            .elements()
            .into_iter()
            .any(|e| e.text.as_deref().is_some_and(|t| t.contains("Automatic signed updates")));
        assert!(fallback, "preview settings page shows the updater fallback copy");

        let service = UpdaterService::start(
            &UpdaterConfig::new("Dewpoint", BUILD_VERSION),
            Box::new(|| None),
            None,
            None,
            None,
            None,
        );
        rt.state.updater = Some(Updater { service });
        let mut disabled = false;
        for _ in 0..500 {
            rt.update(|s, _| {
                if let Some(updater) = &mut s.updater {
                    updater.service.poll();
                }
            });
            disabled = matches!(
                rt.state.updater.as_ref().map(|u| &u.service.snapshot().state),
                Some(rune_update::machine::View::Disabled)
            );
            if disabled {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(disabled, "worker without a platform settles on Disabled");
        rt.frame(0.0);
        assert!(rt.find("signed-updater").is_some());
        assert!(rt.find("update-check").is_some());
        let unavailable = rt.elements().into_iter().any(|e| {
            e.text
                .as_deref()
                .is_some_and(|t| t == "Updates are unavailable for this install.")
        });
        assert!(unavailable, "disabled updater service reports unavailability");
        rt.click("update-check");
        assert!(rt.find("signed-updater").is_some());
    }
}
