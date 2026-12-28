//! Signed GitHub Release updates through Rune's native updater service.
use crate::{BUILD_VERSION, State};
use rune::El;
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
use std::{collections::BTreeSet, fs::File, io::Read, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Duration};
#[path = "update_root_policy.rs"]
mod update_root_policy;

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

pub(crate) struct Updater {
    pub(crate) service: UpdaterService,
    blocked: Arc<Mutex<Option<String>>>,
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
    let feed = Arc::new(GitHubReleasesFeed::latest_download("noahs710", "dewpoint"));
    let transport = Arc::new(UreqTransport::new());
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
            &factory_exe, factory_config, feed, transport, Some(store), None,
            WindowsOptions { preferred_targets: vec!["windows-x86_64".into()], force_owned: true, ..Default::default() },
        ).map(|platform| platform as Arc<dyn Platform>)
    });
    let quit_blocked = blocked.clone();
    let quit = Arc::new(move |_attempt, done: Box<dyn FnOnce(QuitDecision) + Send>| {
        match admit_executable(&exe) {
            Ok(()) => {
                record_root_error(&quit_blocked, None);
                done(QuitDecision::Approved);
            }
            Err(error) => {
                eprintln!("Dewpoint rejected update handoff: {error}");
                record_root_error(&quit_blocked, Some(error));
                done(QuitDecision::Cancelled);
            }
        }
    });
    Some(Updater { service: UpdaterService::start(&config, make, None, None, Some(quit), Some(waker)), blocked })
}

pub(crate) fn topbar_button(p: crate::palette::Palette, s: &State) -> El {
    let Some(updater) = &s.updater else {
        return crate::topbar_action("topbar-update", "\u{E895}", "Preview", "Updates unavailable in preview builds", crate::MUTED, false, false);
    };
    if let Some(reason) = updater.blocked.lock().ok().and_then(|r| r.clone()) {
        let help = format!("{reason}. Use Setup to retain files, or restart from a clean extracted release.");
        return crate::topbar_action("topbar-update", "\u{E895}", "Updates blocked",
            "Update directory is not a complete dedicated release. Click for details.", 0xffbd71, true, true)
            .on_press(move |s: &mut State| s.action_note = Some(help.clone()));
    }
    let snapshot = updater.service.snapshot();
    let (title, help, color, active, enabled) = match snapshot.state {
        rune_update::machine::View::Ready(_) => ("Update", "Install verified update and restart", p.primary, true, true),
        rune_update::machine::View::DownloadRequired(_) => ("Update", "Download available update", p.primary, true, true),
        rune_update::machine::View::Installing(_) => ("Updating", "Applying update and restarting", p.secondary, true, false),
        rune_update::machine::View::Checking | rune_update::machine::View::Downloading(_) => ("Checking", "Checking for updates", p.secondary, true, false),
        rune_update::machine::View::Error(_) => ("Retry", "Update check failed; try again", 0xffbd71, true, true),
        rune_update::machine::View::Disabled => ("Updates off", "The updater is unavailable for this installation", crate::MUTED, false, false),
        _ => ("Updates", "Check for updates", crate::MUTED, false, true),
    };
    crate::topbar_action("topbar-update", "\u{E895}", title, help, color, active, enabled)
        .on_press(|s: &mut State| {
            if let Some(updater) = &s.updater {
                let snapshot = updater.service.snapshot();
                match snapshot.state {
                    rune_update::machine::View::Ready(_) | rune_update::machine::View::DownloadRequired(_) => s.request_update_install(),
                    _ => s.request_update_check(),
                }
            }
        })
}
