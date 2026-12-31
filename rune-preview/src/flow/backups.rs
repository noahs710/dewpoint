use super::{BACKUP_FILES, BackupPreview, line, preview_backup, queue_restore, write_backup};
use crate::{
    Palette, State,
    experience::{Experience, chip},
};
use rune::{El, row};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

impl BackupPreview {
    fn toggle(&mut self, name: &str) {
        if self.selected.iter().any(|n| n == name) {
            self.selected.retain(|n| n != name);
        } else if self.files.iter().any(|n| n == name) {
            self.selected.push(name.to_owned());
        }
    }
    fn filtered(&self) -> Result<String, String> {
        let mut value: Value = serde_json::from_str(&self.raw).map_err(|e| e.to_string())?;
        let files = value["files"].as_object_mut().ok_or("Missing files")?;
        files.retain(|k, _| self.selected.contains(k));
        if files.is_empty() {
            return Err("Choose at least one category.".into());
        }
        Ok(value.to_string())
    }
}

pub(super) fn guard_store(dir: &Path, preview: &BackupPreview) -> Result<(), String> {
    if !preview.files.iter().any(|name| name == "store.json") {
        return Ok(());
    }
    let path = dir.join("store.json");
    if path.try_exists().map_err(|e| e.to_string())? {
        let value: Value =
            serde_json::from_reader(fs::File::open(path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if !value["curve_vault"].is_null() {
            return Err("Finish device profile recovery before replacing the store.".into());
        }
    }
    Ok(())
}

fn files(dir: &Path) -> Result<Vec<fs::DirEntry>, String> {
    let folder = dir.join("backups");
    if !folder.try_exists().map_err(|e| e.to_string())? {
        return Ok(vec![]);
    }
    if !fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
        return Err("Unsafe backup directory.".into());
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(folder).map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        if item.file_type().is_ok_and(|t| t.is_file()) {
            entries.push(item)
        }
    }
    Ok(entries)
}

fn list_auto(dir: &Path) -> Result<Vec<(i64, PathBuf)>, String> {
    let mut list = vec![];
    for entry in files(dir)? {
        let name = entry.file_name();
        let Some(stamp) = name
            .to_str()
            .and_then(|s| s.strip_prefix("dewpoint-auto-"))
            .and_then(|s| s.strip_suffix(".json"))
            .and_then(|s| s.parse::<i64>().ok())
        else {
            continue;
        };
        if stamp > 0 && name == format!("dewpoint-auto-{stamp}.json").as_str() {
            list.push((stamp, entry.path()));
        }
    }
    list.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    Ok(list)
}

fn read_preview(path: &Path) -> Result<BackupPreview, String> {
    if fs::metadata(path).map_err(|e| e.to_string())?.len() > 32 * 1024 * 1024 {
        return Err("Backup exceeds 32 MiB.".into());
    }
    let mut preview = preview_backup(&fs::read_to_string(path).map_err(|e| e.to_string())?)?;
    preview.name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok(preview)
}

fn latest(dir: &Path, auto: bool) -> Result<BackupPreview, String> {
    let paths: Vec<_> = if auto {
        list_auto(dir)?.into_iter().map(|(_, path)| path).collect()
    } else {
        let mut manual: Vec<_> = files(dir)?.into_iter()
            .map(|entry| entry.path())
            .filter(|p| p.file_name().and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with("dewpoint-backup-") && s.ends_with(".json")))
            .collect();
        manual.sort_unstable_by(|a, b| b.cmp(a));
        manual
    };
    let kind = if auto { "automatic" } else { "manual" };
    let mut error = format!("No {kind} backup yet.");
    for path in paths {
        match read_preview(&path) {
            Ok(preview) => return Ok(preview),
            Err(reason) => error = format!("No usable {kind} backup. {reason}"),
        }
    }
    Err(error)
}

fn prune(dir: &Path, keep: usize) -> Result<String, String> {
    let mut count = 0;
    let usable = list_auto(dir)?.into_iter().filter(|(_, path)| read_preview(path).is_ok());
    for (_, path) in usable.skip(keep.max(1)) {
        fs::remove_file(path).map_err(|e| e.to_string())?;
        count += 1;
    }
    Ok(format!("Removed {count} older automatic backups."))
}

fn automatic(dir: &Path, now: i64, days: i64, keep: usize) -> Result<String, String> {
    let entries = list_auto(dir)?;
    if days == 0
        || entries.iter().any(|(stamp, p)| {
            *stamp <= now
                && now - *stamp < days * 86400
                && read_preview(p).is_ok()
        })
    {
        return Ok(String::new());
    }
    if entries.first().is_some_and(|(stamp, _)| *stamp > now) {
        return Err("Check the system clock before automatic backup.".into());
    }
    let path = dir
        .join("backups")
        .join(format!("dewpoint-auto-{now}.json"));
    write_backup(dir, &path)?;
    let cleanup = prune(dir, keep)?;
    Ok(format!("Automatic backup saved. {cleanup}"))
}

/// Explicit, non-restorable export of the retained curve journal only. Unlike
/// ordinary backup preview this must preserve provenance even if a conflict
/// makes it ineligible to be imported or applied to a device.
fn save_recovery_record(dir: &Path, backup: &dewpoint_core::store::CurveVaultBackup) -> Result<PathBuf, String> {
    let folder = dir.join("backups");
    let _ = files(dir)?;
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    if !fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
        return Err("Unsafe backup directory.".into());
    }
    let raw = serde_json::to_vec_pretty(&json!({
        "schema": "dewpoint-curve-recovery-v1", "version": 1, "backup": backup,
    })).map_err(|e| e.to_string())?;
    if raw.len() > 32 * 1024 * 1024 {
        return Err("Recovery record exceeds 32 MiB.".into());
    }
    let path = folder.join(format!("dewpoint-curve-recovery-{}-{}.json",
        chrono::Utc::now().timestamp_millis(), std::process::id()));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path)
        .map_err(|e| format!("Cannot create new recovery record: {e}"))?;
    use std::io::Write;
    if let Err(e) = file.write_all(&raw).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(e.to_string());
    }
    Ok(path)
}

/// Only reveal the known local backup directory, and only when the saved
/// artifact is still present, a regular file, and readable as a backup.
fn verified_backup_folder(dir: &Path, path: &Path) -> Result<PathBuf, String> {
    let folder = dir.join("backups");
    if path.parent() != Some(folder.as_path())
        || !files(dir)?.iter().any(|entry| entry.path() == path)
    {
        return Err("The saved backup is no longer in Dewpoint's backup folder.".into());
    }
    read_preview(path)?;
    Ok(folder)
}

#[cfg(target_os = "windows")]
fn explorer_select_argument(path: &Path) -> std::ffi::OsString {
    // Explorer uses its own /select, syntax rather than standard argv.
    // Windows paths cannot contain a double quote. Preserve their native
    // encoding and pass a single explicitly quoted path, never via a shell.
    let mut argument = std::ffi::OsString::from("/select,\"");
    argument.push(path.as_os_str());
    argument.push("\"");
    argument
}

fn reveal_backup(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = std::process::Command::new("explorer.exe");
        command.raw_arg(explorer_select_argument(path));
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(path);
        command
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(path.parent().ok_or("Missing backup folder.")?);
        command
    };
    command.spawn().map_err(|e| format!("Could not show backup: {e}"))?;
    Ok(())
}

enum Action {
    Auto(i64, usize),
    Save,
    Reveal(PathBuf),
    SaveRecovery(dewpoint_core::store::CurveVaultBackup),
    Preview(bool),
    Restore(BackupPreview),
    Storage,
    Cleanup,
}
#[derive(Debug)]
enum Outcome {
    Note(String),
    Saved { path: PathBuf, count: usize },
    Preview { preview: BackupPreview, path: PathBuf },
    Storage(String),
}

fn execute(dir: &Path, action: Action) -> Result<Outcome, String> {
    let note = match action {
        Action::Auto(days, keep) => automatic(dir, chrono::Utc::now().timestamp(), days, keep)?,
        Action::Save => {
            let _ = files(dir)?;
            let path = dir.join("backups").join(format!(
                "dewpoint-backup-{}.json",
                chrono::Local::now().format("%Y%m%d-%H%M%S%.9f")
            ));
            let count = write_backup(dir, &path)?;
            // Report success only for an actual usable on-disk backup.
            verified_backup_folder(dir, &path)?;
            return Ok(Outcome::Saved { path, count });
        }
        Action::Reveal(path) => {
            verified_backup_folder(dir, &path)?;
            reveal_backup(&path)?;
            String::new()
        }
        Action::SaveRecovery(backup) => {
            let path = save_recovery_record(dir, &backup)?;
            format!("Saved curve recovery evidence to {}. It cannot be imported or applied automatically.", path.display())
        }
        Action::Preview(auto) => {
            let preview = latest(dir, auto)?;
            let path = dir.join("backups").join(&preview.name);
            return Ok(Outcome::Preview { preview, path });
        }
        Action::Restore(preview) => {
            queue_restore(&preview.filtered()?, dir)?;
            "Restore scheduled. Quit and reopen Dewpoint.".into()
        }
        Action::Storage => {
            let bytes = |p: PathBuf| {
                fs::symlink_metadata(p)
                    .ok()
                    .filter(|m| m.is_file())
                    .map_or(0, |m| m.len())
            };
            let data = BACKUP_FILES
                .map(|name| bytes(dir.join(name)))
                .iter()
                .sum::<u64>();
            let backups = files(dir)?.iter().map(|e| bytes(e.path())).sum::<u64>();
            let autos = list_auto(dir)?;
            let reclaim = autos
                .iter()
                .skip(1)
                .map(|(_, p)| bytes(p.clone()))
                .sum::<u64>();
            let mib = |n: u64| n as f64 / 1048576.;
            return Ok(Outcome::Storage(format!(
                "Data: {:.2} MiB · Backups folder: {:.2} MiB · {} automatic copies · Up to {:.2} MiB in older copies.",
                mib(data),
                mib(backups),
                autos.len(),
                mib(reclaim)
            )));
        }
        Action::Cleanup => prune(dir, 1)?,
    };
    Ok(Outcome::Note(note))
}

#[derive(Default, Debug)]
pub(crate) struct Backups {
    result: Option<mpsc::Receiver<Result<Outcome, String>>>,
    next: Option<Instant>,
    preview: Option<BackupPreview>,
    status: String,
    storage: Option<String>,
    last_saved: Option<PathBuf>,
    confirm: bool,
}

impl Backups {
    pub(crate) fn busy(&self) -> bool { self.result.is_some() }

    fn start(&mut self, action: Action) {
        if self.result.is_some() {
            return;
        }
        self.confirm = false;
        if matches!(action, Action::Preview(_)) {
            self.preview = None
        }
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("dewpoint-backup".into())
            .spawn(move || {
                let _ = tx.send(execute(&dewpoint_core::store::data_dir(), action));
            }) {
            Ok(_) => self.result = Some(rx),
            Err(e) => self.status = e.to_string(),
        }
    }
}

fn settings(x: &Experience) -> (i64, usize) {
    let prefs = &x.prefs["backups"];
    let days = match prefs["days"].as_i64() {
        Some(d @ (1 | 7)) => d,
        _ => 0,
    };
    let keep = match prefs["keep"].as_u64() {
        Some(k @ (3 | 7 | 14)) => k as usize,
        _ => 7,
    };
    (days, keep)
}

#[derive(Clone, Copy)]
enum BackupPreference {
    Schedule(i64),
    Retention(usize),
}

/// Change only the selected preference, preserving the other saved value.
fn apply_backup_preference(x: &mut Experience, choice: BackupPreference) -> bool {
    let current = settings(x);
    let next = match choice {
        BackupPreference::Schedule(days @ (0 | 1 | 7)) => (days, current.1),
        BackupPreference::Retention(keep @ (3 | 7 | 14)) => (current.0, keep),
        _ => return false,
    };
    if next == current {
        return false;
    }
    x.prefs["backups"] = json!({"days": next.0, "keep": next.1});
    x.backups.next = None;
    true
}

fn select_backup_preference(s: &mut State, choice: BackupPreference) {
    if s.live_launch && !s.bridge.is_closed() && !s.experience.backups.busy()
        && apply_backup_preference(&mut s.experience, choice)
    {
        s.experience.save(true);
    }
}

pub(super) fn poll(x: &mut Experience, tx: &mut rune::Tx, now: Instant) -> bool {
    let (days, keep) = settings(x);
    let state = &mut x.backups;
    if let Some(rx) = &state.result {
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                tx.wake_after(Duration::from_millis(150));
                return false;
            }
            Err(_) => Err("Backup worker stopped.".into()),
            Ok(result) => result,
        };
        state.result = None;
        match result {
            Ok(Outcome::Preview { preview, path }) => {
                state.preview = Some(preview);
                state.last_saved = Some(path);
                state.status.clear();
            }
            Ok(Outcome::Storage(text)) => state.storage = Some(text),
            Ok(Outcome::Saved { path, count }) => {
                state.status = format!("Backup ready. {count} saved data files in {}.",
                    path.file_name().unwrap_or_default().to_string_lossy());
                state.last_saved = Some(path);
                state.storage = None;
            }
            Ok(Outcome::Note(text)) if !text.is_empty() => {
                state.status = text;
                state.storage = None;
            }
            Ok(_) => {}
            Err(e) => state.status = format!("Backup and restore: {e}"),
        }
        return true;
    }
    if days > 0 {
        if state.next.is_none_or(|at| now >= at) {
            state.next = Some(now + Duration::from_secs(3600));
            state.start(Action::Auto(days, keep));
            tx.wake_after(Duration::from_millis(150));
            return true;
        }
        if let Some(at) = state.next {
            tx.wake_after(at.saturating_duration_since(now));
        }
    }
    false
}

pub(super) fn panel(mut card: El, p: Palette, s: &State) -> El {
    let x = &s.experience;
    let state = &x.backups;
    let (days, keep) = settings(x);
    let disabled = !s.live_launch || s.bridge.is_closed() || state.result.is_some();
    let recovery = s.bridge.unresolved_store_recovery();
    if recovery {
        card = card.child(crate::label("Unresolved recovery", 12., 700., 0xffbd71).w_full().key("backup-recovery-warning"))
            .child(line("A curve backup or store recovery needs attention. Confirm the same device is safely idle. Dewpoint restores only journaled scratch bytes; independent profile edits are preserved. Save the retained record for manual recovery, not automatic import. If the store could not open, preserve the original data before repair."))
            .child(chip(p, "Save recovery record").key("backup-recovery-save").disabled(disabled)
                .on_press(|s: &mut State| {
                    if !s.live_launch || s.bridge.is_closed() || s.experience.backups.busy() { return; }
                    let pending = s.bridge.owned_store_copy().and_then(|store| store.curve_vault);
                    if let Some(backup) = pending {
                        s.experience.backups.start(Action::SaveRecovery(backup));
                    } else {
                        s.experience.backups.status = "No opened curve journal to export. Keep the original store and backups before repairing access.".into();
                    }
                }));
    }
    card = card
        .child(line("Keep a local copy of your history, custom heat curves, saved lighting, achievements, device care, app and voice preferences."))
        .child(line("Only data already saved in Dewpoint is included. Device firmware and onboard profiles, downloaded models, exported files and separate glass settings aren't included."));
    let mut controls = row().gap(6.).flex_wrap();
    for (key, title) in [
        ("backup-now", "Back up now"),
        ("backup-preview", "Preview latest manual"),
        ("auto-preview", "Preview latest automatic"),
        ("storage-check", "Check storage"),
    ] {
        controls = controls.child(chip(p, title).key(key).disabled(disabled).on_press(
            move |s: &mut State| {
                if s.live_launch && !s.bridge.is_closed() {
                    s.experience.backups.start(match key {
                        "backup-now" => Action::Save,
                        "backup-preview" => Action::Preview(false),
                        "auto-preview" => Action::Preview(true),
                        _ => Action::Storage,
                    })
                }
            },
        ));
    }
    if state.last_saved.is_some() {
        controls = controls.child(chip(p, "Show backup in Explorer").key("backup-open-folder")
            .disabled(disabled).on_press(|s: &mut State| {
                if !s.live_launch || s.bridge.is_closed() { return; }
                let backups = &mut s.experience.backups;
                if let Some(path) = backups.last_saved.clone() { backups.start(Action::Reveal(path)); }
            }));
    }
    card = card.child(controls);
    for (key, title, options) in [
        ("backup-schedule", "Automatic backup", [
            ("Off", days == 0, BackupPreference::Schedule(0)),
            ("Daily", days == 1, BackupPreference::Schedule(1)),
            ("Weekly", days == 7, BackupPreference::Schedule(7)),
        ]),
        ("backup-keep", "Keep automatic copies", [
            ("3", keep == 3, BackupPreference::Retention(3)),
            ("7", keep == 7, BackupPreference::Retention(7)),
            ("14", keep == 14, BackupPreference::Retention(14)),
        ]),
    ] {
        let mut choices = row().gap(4.).flex_wrap().min_w(0.);
        for (i, (name, selected, choice)) in options.into_iter().enumerate() {
            let button = crate::el()
                .key(format!("{key}-{i}"))
                .role("button")
                .label(format!("{title}, {name}"))
                .checked(selected)
                .disabled(disabled)
                .focusable(!disabled)
                .h(32.).px(11.).center()
                .child(crate::label(name, 13., if selected { 650. } else { 500. },
                    if selected { p.primary } else { crate::TEXT }));
            choices = choices.child(crate::settings_nav::control_surface(button, p, selected, !disabled)
                .on_press(move |s: &mut State| select_backup_preference(s, choice)));
        }
        card = card.child(row().w_full().min_w(0.).flex_wrap().center_y().gap(8.)
            .key(key)
            .child(crate::label(title, 13.5, 550., crate::TEXT).wrap())
            .child(choices));
    }
    card = card.child(line(
        "Automatic copies are saved while Dewpoint is open. Manual backups are kept until you delete them.",
    ));
    if state.result.is_some() {
        card = card.child(line("Checking local files…"))
    }
    if !state.status.is_empty() {
        card = card.child(line(state.status.clone()))
    }
    if let Some(text) = &state.storage {
        card = card.child(line(text.clone()));
        let confirm = state.confirm;
        card = card.child(
            chip(
                p,
                if confirm {
                    "Confirm: keep only newest automatic backup"
                } else {
                    "Clean older automatic backups"
                },
            )
            .key("backup-prune")
            .disabled(disabled)
            .on_press(move |s: &mut State| {
                if !s.live_launch {
                    return;
                }
                let b = &mut s.experience.backups;
                if confirm {
                    b.start(Action::Cleanup)
                } else {
                    b.confirm = true
                }
            }),
        );
        if confirm {
            card = card.child(
                chip(p, "Cancel cleanup")
                    .key("cancel-prune")
                    .on_press(|s: &mut State| s.experience.backups.confirm = false),
            )
        }
    }
    if let Some(v) = &state.preview {
        card = card.child(line(format!(
            "{} · Replace selected categories on restart. Current files are backed up first.",
            v.name
        )));
        let mut categories = row().gap(6.).flex_wrap();
        for (name, label) in [
            ("store.json", "History, curves, lighting & progress"),
            ("voice.json", "Voice commands & HUD position"),
            ("experience.json", "App, device care & voice preferences"),
        ] {
            if !v.files.iter().any(|file| file == name) {
                continue;
            }
            let selected = v.selected.iter().any(|file| file == name);
            categories = categories.child(
                chip(
                    p,
                    format!(
                        "{}: {label}",
                        if selected { "Restore" } else { "Keep current" }
                    ),
                )
                .key(format!("restore-{name}"))
                .disabled(disabled)
                .on_press(move |s: &mut State| {
                    if let Some(v) = &mut s.experience.backups.preview {
                        v.toggle(name)
                    }
                }),
            );
        }
        card = card.child(categories).child(
            row()
                .gap(6.)
                .flex_wrap()
                .child(
                    chip(p, "Restore selected")
                        .key("backup-restore")
                        .disabled(disabled || recovery || v.selected.is_empty())
                        .on_press(|s: &mut State| {
                            if s.bridge.is_closed() || s.bridge.unresolved_store_recovery() { return; }
                            let b = &mut s.experience.backups;
                            if s.live_launch
                                && let Some(v) = b.preview.take()
                            {
                                b.start(Action::Restore(v))
                            }
                        }),
                )
                .child(
                    chip(p, "Cancel")
                        .key("backup-cancel")
                        .on_press(|s: &mut State| s.experience.backups.preview = None),
                ),
        );
    }
    card
}

#[cfg(test)]
mod tests;
