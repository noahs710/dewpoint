//! Dewpoint Setup: small per-user Windows installer.
//!
//! Fetches the signed `latest.json` from GitHub Releases (or a local file for testing), verifies
//! its Ed25519 signature with the same key the app embeds, downloads the release ZIP with
//! SHA-256 verification, extracts its `Dewpoint/` folder to `%LOCALAPPDATA%\Programs\Dewpoint`
//! (or `--dir`), creates Start Menu and Desktop shortcuts, and launches `dewpoint.exe --live`.
//! No administrator rights are required.

mod shortcut;

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use rune_update::feed::{Feed, FeedCandidate, FeedOutcome, StaticJsonFeed};
use rune_update::model::{
    BuildChannel, InstallKind, PayloadFormat, TargetArch, TargetOs, TargetPlatform,
};
use rune_update::transport::{HttpRequest, Transport, UreqTransport, copy_verified};
use rune_update::trust::{SignatureMode, TargetSigningMeta, TrustPolicy};
use rune_update::win_install::extract_archive;

const APP_NAME: &str = "Dewpoint";
const APP_SLUG: &str = "Dewpoint";
const ARTIFACT: &str = "dewpoint";
const CHANNEL: &str = "stable";
const TARGET_KEY: &str = "windows-x86_64";
const APP_USER_MODEL_ID: &str = "Dewpoint";
const ABOUT_VERSION: &str = env!("CARGO_PKG_VERSION");
const MANIFEST_URL: &str =
    "https://github.com/noahs710/dewpoint/releases/latest/download/latest.json";
/// Ed25519 public key matching the seed held in the release signing secret and embedded in
/// `rune-preview/src/updater.rs`.
const RELEASE_PUBLIC_KEY: [u8; 32] = [
    0x94, 0x80, 0xa2, 0x6e, 0x0a, 0x36, 0x85, 0x3b, 0x7e, 0x71, 0x32, 0x01, 0xff, 0x82, 0x63, 0xd8,
    0xa0, 0x80, 0x71, 0x51, 0xd8, 0xd4, 0x98, 0x45, 0x30, 0xb0, 0x7c, 0x59, 0x82, 0x47, 0x6f, 0xbe,
];

const HELP: &str = "\
Usage: Dewpoint-Setup.exe [--silent] [--dir <path>] [--url <manifest-url-or-local-file>]
                         [--no-shortcuts] [--no-launch] [--startup] [--no-startup]
                         [--help] [--version]

Installs Dewpoint for the current user without administrator rights.

Options:
  --silent        No dialogs or prompts; never launches Dewpoint. Progress goes to stdout.
                  Shortcuts are still created unless --no-shortcuts is also given.
  --dir <path>    Install folder (default: %LOCALAPPDATA%\\Programs\\Dewpoint).
  --url <value>   Release manifest URL, or a local latest.json file for testing. Relative
                  asset names are resolved against GitHub; local manifests load their asset
                  from the same folder. Default: official GitHub latest.json.
  --no-shortcuts  Do not create Start Menu or Desktop shortcuts.
  --no-launch     Do not start Dewpoint after installing.
  --startup       Register Dewpoint to start with Windows (HKCU Run entry). Skips the
                  interactive prompt.
  --no-startup    Do not register Dewpoint to start with Windows.
  --help          Show this help.
  --version       Show the installer version.

Exit codes: 0 success, 1 any failure.";

#[derive(Default)]
struct Options {
    silent: bool,
    dir: Option<PathBuf>,
    url: Option<String>,
    no_shortcuts: bool,
    no_launch: bool,
    startup: bool,
    no_startup: bool,
}

fn main() {
    let code = match parse_args() {
        Ok(Some(opts)) => run(&opts),
        Ok(None) => 0,
        Err(msg) => {
            eprintln!("error: {msg}");
            1
        }
    };
    std::process::exit(code);
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut opts = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--silent" | "/S" | "/silent" => opts.silent = true,
            "--no-shortcuts" => opts.no_shortcuts = true,
            "--no-launch" => opts.no_launch = true,
            "--startup" => opts.startup = true,
            "--no-startup" => opts.no_startup = true,
            "--help" | "-h" | "/?" => {
                println!("{HELP}");
                return Ok(None);
            }
            "--version" | "-V" => {
                println!("Dewpoint Setup {ABOUT_VERSION}");
                return Ok(None);
            }
            "--dir" => {
                let value = args.next().ok_or("--dir requires a folder path")?;
                if value.trim().is_empty() {
                    return Err("--dir requires a non-empty folder path".to_owned());
                }
                opts.dir = Some(PathBuf::from(value));
            }
            "--url" => {
                let value = args.next().ok_or("--url requires a URL or manifest file path")?;
                if value.trim().is_empty() {
                    return Err("--url requires a non-empty URL or manifest file path".to_owned());
                }
                opts.url = Some(value);
            }
            other => return Err(format!("unexpected argument '{other}'.\n\n{HELP}")),
        }
    }
    Ok(Some(opts))
}

struct TempGuard(PathBuf);

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(opts: &Options) -> i32 {
    let temp = std::env::temp_dir().join(format!("dewpoint-setup-{}", std::process::id()));
    let _temp_guard = TempGuard(temp.clone());
    if let Err(e) = fs::create_dir_all(&temp) {
        return fail(opts, &format!("Could not create a temporary folder: {e}"));
    }
    match install(opts, &temp) {
        Ok(message) => {
            if !opts.silent {
                info_box(&message);
            }
            0
        }
        Err(e) => fail(opts, &e),
    }
}

fn say(_opts: &Options, msg: &str) {
    println!("Dewpoint Setup: {msg}");
    let _ = io::stdout().flush();
}

fn install(opts: &Options, temp: &Path) -> Result<String, String> {
    say(opts, &format!("version {ABOUT_VERSION} starting."));
    let transport = UreqTransport::new();
    let platform = TargetPlatform {
        os: TargetOs::Windows,
        arch: TargetArch::X86_64,
        install: InstallKind::WindowsBundle,
    };
    let preferred = [TARGET_KEY];
    let ctx = rune_update::feed::CheckCtx {
        transport: &transport,
        platform,
        current_version: "0.0.0",
        installed_sha256: None,
        build_channel: BuildChannel::Stable,
        feed_channel: CHANNEL,
        rollout_bucket: 0,
        preferred_targets: &preferred,
        cache: None,
    };

    let (manifest_source, local_dir) = match opts.url.as_deref() {
        Some(u) if u.starts_with("https://") || u.starts_with("http://") => (u.to_owned(), None),
        Some(path) => {
            let file = PathBuf::from(path);
            let absolute = std::path::absolute(&file)
                .map_err(|e| format!("Could not resolve manifest path '{path}': {e}"))?;
            (MANIFEST_URL.to_owned(), Some(absolute))
        }
        None => (MANIFEST_URL.to_owned(), None),
    };

    let outcome = if let Some(manifest_file) = &local_dir {
        say(opts, &format!("reading manifest {}.", manifest_file.display()));
        let body = fs::read_to_string(manifest_file)
            .map_err(|e| format!("Could not read manifest '{}': {e}", manifest_file.display()))?;
        StaticJsonFeed::new(manifest_source)
            .parse_body(&body, &ctx, false)
            .map_err(|e| format!("Manifest is not valid: {e}"))?
    } else {
        say(opts, &format!("checking {manifest_source}."));
        StaticJsonFeed::new(manifest_source)
            .check(&ctx)
            .map_err(|e| format!("Could not get the release manifest: {e}"))?
    };

    let cand = match outcome {
        FeedOutcome::Available(c) => *c,
        FeedOutcome::UpToDate | FeedOutcome::NotModified => {
            return Err("The release feed does not offer an installable version.".to_owned());
        }
        FeedOutcome::NoTarget => {
            return Err("The latest Dewpoint release has no Windows x64 package.".to_owned());
        }
        FeedOutcome::RolloutDeferred { version } => {
            return Err(format!(
                "Dewpoint {version} is being rolled out gradually. Try again later."
            ));
        }
    };
    check_identity(&cand)?;
    let payload = cand
        .offer
        .payload
        .as_ref()
        .ok_or("The release manifest has no downloadable package.")?;
    verify_signature(&cand)?;
    say(
        opts,
        &format!(
            "signature verified: Dewpoint {} ({}, {} bytes)",
            cand.offer.version, payload.url, payload.size
        ),
    );

    let asset_name = payload
        .url
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty() && !s.contains('?'))
        .ok_or("The release manifest has an invalid package URL.")?;
    let zip_path = temp.join("payload.zip");
    if let Some(manifest_file) = &local_dir {
        let asset = manifest_file
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(asset_name);
        say(opts, &format!("using local package {}.", asset.display()));
        let mut file = File::open(&asset)
            .map_err(|e| format!("Could not open package '{}': {e}", asset.display()))?;
        write_verified(&mut file, &zip_path, payload, opts)?;
    } else {
        say(opts, &format!("downloading {asset_name}."));
        let resp = transport
            .get(&HttpRequest {
                url: payload.url.clone(),
                headers: vec![(
                    "User-Agent".to_owned(),
                    format!("dewpoint-setup/{ABOUT_VERSION}"),
                )],
                timeout: None,
            })
            .map_err(|e| format!("Download failed: {e}"))?;
        if resp.status != 200 {
            return Err(format!("Download failed with HTTP status {}.", resp.status));
        }
        let mut body = resp.body;
        write_verified(&mut body, &zip_path, payload, opts)?;
    }
    say(opts, &format!("package verified ({} bytes, sha256 {}).", payload.size, payload.checksum.to_hex()));

    let extract_dir = temp.join("unpacked");
    fs::create_dir_all(&extract_dir)
        .map_err(|e| format!("Could not create the unpack folder: {e}"))?;
    extract_archive(&zip_path, &extract_dir)
        .map_err(|e| format!("The downloaded package could not be unpacked: {e}"))?;
    let bundle = find_bundle(&extract_dir)?;
    let new_exe = bundle.join("dewpoint.exe");
    let meta = fs::metadata(&new_exe)
        .map_err(|e| format!("The package is missing dewpoint.exe: {e}"))?;
    if !meta.is_file() || meta.len() < 1024 {
        return Err("The package contains an invalid dewpoint.exe.".to_owned());
    }
    let mut magic = [0u8; 2];
    File::open(&new_exe)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(|e| format!("Could not read dewpoint.exe: {e}"))?;
    if &magic != b"MZ" {
        return Err("The package contains a dewpoint.exe that is not a Windows program.".to_owned());
    }

    let target = install_dir(opts)?;
    say(opts, &format!("installing to {}.", target.display()));
    replace_install(&bundle, &target)?;
    let exe = target.join("dewpoint.exe");
    say(opts, &format!("installed {} ({} bytes).", exe.display(), fs::metadata(&exe).map(|m| m.len()).unwrap_or(0)));

    if !opts.no_shortcuts {
        create_shortcuts(&target, &exe, opts)?;
    }
    if let Some(enabled) = resolve_startup_choice(opts) {
        apply_startup(&exe, enabled)?;
        if enabled {
            say(opts, "Dewpoint will start with Windows.");
        } else {
            say(opts, "Dewpoint will not start with Windows.");
        }
    }
    if opts.silent || opts.no_launch {
        return Ok(format!("Dewpoint {} installed to {}", cand.offer.version, target.display()));
    }
    Command::new(&exe)
        .arg("--live")
        .current_dir(&target)
        .spawn()
        .map_err(|e| format!("Dewpoint was installed, but it could not be started: {e}"))?;
    Ok(format!(
        "Dewpoint {} installed to {} and started.",
        cand.offer.version,
        target.display()
    ))
}

fn check_identity(cand: &FeedCandidate) -> Result<(), String> {
    if cand.app != APP_SLUG || cand.artifact != ARTIFACT || cand.channel != CHANNEL {
        return Err(format!(
            "Unexpected release identity ({}/{}/{}).",
            cand.app, cand.artifact, cand.channel
        ));
    }
    if cand.target_key != TARGET_KEY {
        return Err(format!("Unexpected release target '{}'.", cand.target_key));
    }
    let payload = cand
        .offer
        .payload
        .as_ref()
        .ok_or("The release manifest has no downloadable package.")?;
    if payload.format != PayloadFormat::Zip {
        return Err(format!(
            "Unsupported package format {:?}; expected a .zip release package.",
            payload.format
        ));
    }
    if cand.offer.version.trim().is_empty() || cand.offer.sequence.is_none() {
        return Err("The release manifest is missing its version or sequence.".to_owned());
    }
    Ok(())
}

fn verify_signature(cand: &FeedCandidate) -> Result<(), String> {
    let payload = cand
        .offer
        .payload
        .as_ref()
        .ok_or("The release manifest has no downloadable package.")?;
    let trust = TrustPolicy {
        ed25519_public_keys: vec![RELEASE_PUBLIC_KEY],
        signature_mode: SignatureMode::Required,
        enforce_monotonic_sequence: false,
        ..Default::default()
    };
    let meta = TargetSigningMeta {
        app: &cand.app,
        artifact: &cand.artifact,
        channel: &cand.channel,
        sequence: cand.offer.sequence.unwrap_or(0),
        version: &cand.offer.version,
        target_key: &cand.target_key,
        size: payload.size,
        checksum: payload.checksum,
    };
    trust
        .verify_target(meta, payload.signature.as_deref(), None)
        .map(|_| ())
        .map_err(|e| format!("The release manifest signature is not valid: {e}"))
}

fn write_verified(reader: &mut dyn Read, dest: &Path, payload: &rune_update::model::Payload, opts: &Options) -> Result<(), String> {
    let mut out = File::create(dest).map_err(|e| format!("Could not create a temporary file: {e}"))?;
    let mut last_decile = 0u64;
    copy_verified(reader, &mut out, payload.size, payload.checksum, |read, total| {
        if !opts.silent && total > 0 {
            let decile = read.saturating_mul(10) / total;
            if decile > last_decile || read == total {
                last_decile = decile;
                println!("Dewpoint Setup: downloading package... {}%", decile * 10);
                let _ = io::stdout().flush();
            }
        }
    })
    .map_err(|e| format!("The downloaded package failed verification: {e}"))?;
    out.flush().ok();
    out.sync_all().ok();
    Ok(())
}

fn find_bundle(extract_dir: &Path) -> Result<PathBuf, String> {
    if extract_dir.join("dewpoint.exe").is_file() {
        return Ok(extract_dir.to_path_buf());
    }
    let mut dirs = Vec::new();
    for entry in fs::read_dir(extract_dir).map_err(|e| format!("Could not read unpacked files: {e}"))? {
        let entry = entry.map_err(|e| format!("Could not read unpacked files: {e}"))?;
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        if file_type.is_symlink() {
            return Err("The package contains an unsupported link.".to_owned());
        }
        if file_type.is_dir() {
            dirs.push(entry.path());
        }
    }
    match dirs.as_slice() {
        [one] if one.join("dewpoint.exe").is_file() => Ok(one.clone()),
        _ => Err("The package does not contain dewpoint.exe.".to_owned()),
    }
}

fn install_dir(opts: &Options) -> Result<PathBuf, String> {
    let raw = match &opts.dir {
        Some(dir) => std::path::absolute(dir)
            .map_err(|e| format!("Could not resolve install folder: {e}"))?,
        None => {
            let local = std::env::var_os("LOCALAPPDATA")
                .filter(|v| !v.is_empty())
                .ok_or("LOCALAPPDATA is not set; pass --dir <path>.")?;
            PathBuf::from(local).join("Programs").join(APP_NAME)
        }
    };
    if raw.parent().is_none() || raw.file_name().is_none() {
        return Err(format!(
            "Refusing to install into '{}': choose a folder inside your user profile.",
            raw.display()
        ));
    }
    let name = raw
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name == "windows" || name == "system32" || name == "program files" || name == "program files (x86)" {
        return Err(format!("Refusing to install into '{}'.", raw.display()));
    }
    Ok(raw)
}

fn replace_install(source: &Path, target: &Path) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or("The install folder has no parent folder.")?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("Could not create '{}': {e}", parent.display()))?;
    let name = target
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or("The install folder has an invalid name.")?;
    let pid = std::process::id();
    let staging = parent.join(format!(".{name}.staging-{pid}"));
    let backup = parent.join(format!(".{name}.old-{pid}"));
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_dir_all(&backup);

    if target.exists() && !target.is_dir() {
        return Err(format!(
            "'{}' exists and is not a folder. Choose another --dir.",
            target.display()
        ));
    }
    move_dir(source, &staging)
        .map_err(|e| format!("Could not prepare files in '{}': {e}", parent.display()))?;
    let had_existing = target.is_dir();
    if had_existing {
        if let Err(e) = fs::rename(target, &backup) {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!(
                "Could not replace '{}': {e}. Close Dewpoint and any window open in that folder, then run Setup again.",
                target.display()
            ));
        }
    }
    if let Err(e) = fs::rename(&staging, target) {
        if had_existing {
            let _ = fs::rename(&backup, target);
        }
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("Could not finish installing to '{}': {e}", target.display()));
    }
    if had_existing {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}

fn move_dir(source: &Path, dest: &Path) -> io::Result<()> {
    match fs::rename(source, dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_tree(source, dest)?;
            fs::remove_dir_all(source).ok();
            Ok(())
        }
    }
}

fn copy_tree(source: &Path, dest: &Path) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let to = dest.join(entry.file_name());
        if file_type.is_dir() {
            copy_tree(&entry.path(), &to)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &to)?;
        } else {
            return Err(io::Error::other(format!(
                "unsupported entry {}",
                entry.path().display()
            )));
        }
    }
    Ok(())
}

fn create_shortcuts(install_dir: &Path, exe: &Path, opts: &Options) -> Result<(), String> {
    let appdata = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .ok_or("APPDATA is not set; pass --no-shortcuts to skip shortcuts.")?;
    let start_menu = PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join(format!("{APP_NAME}.lnk"));
    shortcut::create(&start_menu, exe, "--live", APP_USER_MODEL_ID, APP_NAME, install_dir)
        .map_err(|e| format!("Could not create the Start Menu shortcut: {e}"))?;
    say(opts, &format!("Start Menu shortcut: {}", start_menu.display()));
    if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        let desktop_dir = PathBuf::from(profile).join("Desktop");
        if desktop_dir.is_dir() {
            let desktop = desktop_dir.join(format!("{APP_NAME}.lnk"));
            shortcut::create(&desktop, exe, "--live", APP_USER_MODEL_ID, APP_NAME, install_dir)
                .map_err(|e| format!("Could not create the Desktop shortcut: {e}"))?;
            say(opts, &format!("Desktop shortcut: {}", desktop.display()));
        }
    }
    Ok(())
}

fn resolve_startup_choice(opts: &Options) -> Option<bool> {
    if opts.startup {
        return Some(true);
    }
    if opts.no_startup {
        return Some(false);
    }
    if opts.silent {
        return None;
    }
    Some(confirm_box(
        "Start Dewpoint automatically when Windows starts?",
        APP_NAME,
    ))
}

fn apply_startup(exe: &Path, enabled: bool) -> Result<(), String> {
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const APP_KEY: &str = r"HKCU\Software\Dewpoint";
    if enabled {
        let value = format!("\"{}\" --live", exe.display());
        let status = Command::new("reg")
            .args(["add", RUN_KEY, "/v", "Dewpoint", "/t", "REG_SZ", "/d", &value, "/f"])
            .status()
            .map_err(|e| format!("Could not update the Windows startup entry: {e}"))?;
        if !status.success() {
            return Err("Could not create the Windows startup entry.".to_owned());
        }
        let _ = Command::new("reg")
            .args(["add", APP_KEY, "/v", "StartWithWindows", "/t", "REG_DWORD", "/d", "1", "/f"])
            .status();
    } else {
        let _ = Command::new("reg")
            .args(["delete", RUN_KEY, "/v", "Dewpoint", "/f"])
            .status();
        let _ = Command::new("reg")
            .args(["add", APP_KEY, "/v", "StartWithWindows", "/t", "REG_DWORD", "/d", "0", "/f"])
            .status();
    }
    Ok(())
}

fn confirm_box(text: &str, caption: &str) -> bool {
    let text_w = wide(text);
    let caption_w = wide(caption);
    unsafe {
        let result = rune_win32::Win32::UI::WindowsAndMessaging::MessageBoxW(
            std::ptr::null_mut(),
            text_w.as_ptr(),
            caption_w.as_ptr(),
            0x0000_0004 | 0x0000_0020,
        );
        result == 6
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn message_box(text: &str, icon: u32) {
    let text_w = wide(text);
    let caption_w = wide(APP_NAME);
    // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the call.
    unsafe {
        rune_win32::Win32::UI::WindowsAndMessaging::MessageBoxW(
            std::ptr::null_mut(),
            text_w.as_ptr(),
            caption_w.as_ptr(),
            0x0001_0000 | icon, // MB_SETFOREGROUND | MB_OK/icon
        );
    }
}

fn info_box(text: &str) {
    message_box(text, 0x40); // MB_ICONINFORMATION
}

fn fail(opts: &Options, msg: &str) -> i32 {
    eprintln!("Dewpoint Setup: error: {msg}");
    if !opts.silent {
        message_box(
            &format!("Dewpoint could not be installed.\n\n{msg}"),
            0x10, // MB_ICONERROR
        );
    }
    1
}
