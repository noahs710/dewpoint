//! Notify only the exact published Dewpoint executable and owned existing shortcut paths.
//! Called by Rune's post-ready update supervisor; no shortcut/registry writes or global cache clears.
use std::collections::HashSet;
use std::ffi::c_void;
use std::fs;
use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
use std::path::{Path, PathBuf};

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const SHCNE_UPDATEITEM: i32 = 0x0000_2000;
const SHCNF_PATHW: u32 = 0x0005;
const SHCNF_FLUSHNOWAIT: u32 = 0x3000;
const MAX_PATH: usize = 260;

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHChangeNotify(event: i32, flags: u32, item1: *const c_void, item2: *const c_void);
}

fn plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    })
}

fn plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    })
}

/// Canonical, non-reparse, exact published child. Rune has already verified bundle identity
/// and readiness before calling this host callback; this additionally admits only Dewpoint's
/// known executable path and nothing outside the provided installation root.
fn published_exe(root: &Path) -> Option<PathBuf> {
    if !root.is_absolute() || !plain_dir(root) {
        return None;
    }
    let canonical_root = fs::canonicalize(root).ok()?;
    let executable = root.join("dewpoint.exe");
    if !plain_file(&executable) {
        return None;
    }
    let canonical_exe = fs::canonicalize(&executable).ok()?;
    (canonical_exe.parent() == Some(canonical_root.as_path())).then_some(canonical_exe)
}

/// Derive paths only for the installer-created fixed .lnk basename in explicit known folders.
/// A read-only target resolver must confirm the precise published executable before admission.
/// Never follows a reparse-point link or rewrites custom/current-user shortcut content.
fn notification_paths(
    root: &Path,
    shortcut_dirs: impl IntoIterator<Item = PathBuf>,
    mut resolve_target: impl FnMut(&Path) -> Option<PathBuf>,
) -> Option<Vec<PathBuf>> {
    let executable = published_exe(root)?;
    let mut seen = HashSet::from([executable.clone()]);
    let mut paths = vec![executable.clone()];
    for dir in shortcut_dirs {
        if !dir.is_absolute() || !dir.is_dir() {
            continue;
        }
        let link = dir.join("Dewpoint.lnk");
        if !plain_file(&link) {
            continue;
        }
        let Some(target) = resolve_target(&link) else { continue };
        if !target.is_absolute() || !plain_file(&target) {
            continue;
        }
        if fs::canonicalize(target).ok().as_ref() != Some(&executable) {
            continue;
        }
        let (Ok(link), Ok(dir)) = (fs::canonicalize(link), fs::canonicalize(dir)) else { continue };
        if link.parent() == Some(dir.as_path()) && seen.insert(link.clone()) {
            paths.push(link);
        }
    }
    Some(paths)
}

/// SHCNF_PATHW is documented for a NUL-terminated full path of at most MAX_PATH.
/// Convert Windows canonical `\\?\C:\...` and `\\?\UNC\server\...` forms to regular paths;
/// fail closed for embedded NUL, unsupported device namespaces and overlong paths.
fn shell_path(path: &Path) -> Option<Vec<u16>> {
    if !path.is_absolute() {
        return None;
    }
    let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    let verbatim: Vec<u16> = r"\\?\".encode_utf16().collect();
    let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
    let device: Vec<u16> = r"\\.\".encode_utf16().collect();
    let mut wide = if raw.starts_with(&unc) {
        let mut v = vec![b'\\' as u16, b'\\' as u16];
        v.extend_from_slice(&raw[unc.len()..]);
        v
    } else if raw.starts_with(&verbatim) {
        let suffix = &raw[verbatim.len()..];
        if suffix.len() < 3 || suffix[1] != b':' as u16 || suffix[2] != b'\\' as u16 {
            return None;
        }
        suffix.to_vec()
    } else if raw.starts_with(&device) {
        return None;
    } else {
        raw
    };
    if wide.len() >= MAX_PATH || wide.contains(&0) {
        return None;
    }
    wide.push(0);
    Some(wide)
}

fn notify_paths(paths: &[PathBuf], mut send: impl FnMut(&[u16])) -> usize {
    let mut count = 0;
    for path in paths {
        if let Some(wide) = shell_path(path) {
            send(&wide);
            count += 1;
        }
    }
    count
}

pub fn refresh_published_icons(root: &Path) -> Result<bool, String> {
    use rune_update::win_install::{folders, shortcut};
    let dirs = [folders::desktop(), folders::programs(), folders::taskbar_pins()]
        .into_iter().flatten();
    let Some(paths) = notification_paths(root, dirs, shortcut::target_of) else {
        return Ok(false);
    };
    let notified = notify_paths(&paths, |wide| {
        // SAFETY: valid NUL-terminated UTF-16 path, length < MAX_PATH, buffer lives until API
        // returns. SHCNE_UPDATEITEM accepts exactly one item; no registry or file writes occur.
        unsafe {
            SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
                wide.as_ptr().cast(), std::ptr::null());
        }
    });
    // SHChangeNotify has no success return. True means a targeted request was submitted,
    // not that Explorer or a pinned taskbar tile has already redrawn.
    Ok(notified > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("dewpoint-icon-fixture-{}-{name}", std::process::id()));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }
    #[test]
    fn only_owned_existing_links_and_executable_are_admitted() {
        let tmp = Scratch::new("owned-links");
        let root = tmp.0.join("Dewpoint");
        let desktop = tmp.0.join("Desktop");
        let programs = tmp.0.join("Programs");
        let pins = tmp.0.join("Pins");
        for dir in [&root, &desktop, &programs, &pins] { fs::create_dir(dir).unwrap(); }
        let exe = root.join("dewpoint.exe");
        let other_exe = tmp.0.join("Other.exe");
        fs::write(&exe, b"fake app").unwrap(); fs::write(&other_exe, b"other app").unwrap();
        let owned = desktop.join("Dewpoint.lnk"); let foreign = programs.join("Dewpoint.lnk");
        fs::write(&owned, b"fake owned link").unwrap(); fs::write(&foreign, b"foreign link").unwrap();
        let mut calls = Vec::new();
        let result = notification_paths(&root, [desktop.clone(), programs, pins, desktop], |path| {
            calls.push(path.to_path_buf());
            Some(if path == owned { exe.clone() } else { other_exe.clone() })
        }).unwrap();
        assert_eq!(result, [fs::canonicalize(&exe).unwrap(), fs::canonicalize(&owned).unwrap()]);
        assert_eq!(calls.len(), 3); // missing pin never resolved; duplicate target notified only once.
        assert_eq!(fs::read(&owned).unwrap(), b"fake owned link");
        assert_eq!(fs::read(&foreign).unwrap(), b"foreign link");
    }
    #[test]
    fn missing_or_non_directory_root_cannot_notify() {
        let tmp = Scratch::new("bad-root");
        let missing = tmp.0.join("missing");
        assert!(notification_paths(&missing, [], |_| panic!("unexpected resolver")).is_none());
        fs::write(tmp.0.join("dewpoint.exe"), b"file").unwrap();
        assert!(notification_paths(&tmp.0.join("dewpoint.exe"), [], |_| None).is_none());
        fs::remove_file(tmp.0.join("dewpoint.exe")).unwrap();
        fs::create_dir(tmp.0.join("dewpoint.exe")).unwrap();
        assert!(notification_paths(&tmp.0, [], |_| None).is_none());
    }
    #[test]
    fn shell_notification_paths_are_bounded_and_normalized() {
        let paths = [PathBuf::from(r"\\?\C:\Dewpoint\dewpoint.exe"), PathBuf::from(r"\\?\UNC\host\share\Dewpoint.lnk"), PathBuf::from(r"\\.\PhysicalDrive0"), PathBuf::from("relative.lnk"), PathBuf::from(format!("C:\\{}", "x".repeat(257)))];
        let mut messages = Vec::new();
        let count = notify_paths(&paths, |wide| messages.push(wide.to_vec()));
        assert_eq!(count, 2);
        let decoded: Vec<_> = messages.iter().map(|m| { assert_eq!(m.last(), Some(&0)); String::from_utf16(&m[..m.len()-1]).unwrap() }).collect();
        assert_eq!(decoded, [r"C:\Dewpoint\dewpoint.exe", r"\\host\share\Dewpoint.lnk"]);
    }
}
