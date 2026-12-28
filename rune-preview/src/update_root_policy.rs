//! Admit only Dewpoint's dedicated complete portable/installed package directory.
//! The underlying Windows updater swaps a whole directory, not one executable.
use std::collections::BTreeSet;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Component, Path, PathBuf};

const ROOT_FILES: &[&str] = &["dewpoint.exe", "SHA256.txt", "README.txt", "Dewpoint.cmd",
    "Dewpoint-Isolated-Data.cmd", "Device-Free-Preview.cmd", "Simulator.cmd", "CARTA Test.cmd"];
pub(super) const STATIC_LICENSE_FILES: &[&str] = &[
    "index.json", "Dewpoint-fonts/Inter-OFL.txt", "Dewpoint-fonts/JetBrainsMono-OFL.txt",
    "Dewpoint-fonts/Phosphor-LICENSE-APACHE", "Dewpoint-fonts/Phosphor-LICENSE-MIT",
    "Dewpoint-fonts/SpaceGrotesk-OFL.txt", "Rune-embedded-assets/THIRD_PARTY_NOTICES.md",
    "Rune-embedded-assets/rune/IBMPlexMono-LICENSE.txt", "Rune-embedded-assets/rune/Inter-LICENSE.txt",
    "whisper.cpp-LICENSE.txt",
];

#[cfg(windows)]
fn reparse(m: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn reparse(m: &Metadata) -> bool { m.file_type().is_symlink() }

pub(super) fn plain(path: &Path, dir: bool) -> Result<Metadata, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if reparse(&meta) || (if dir { !meta.is_dir() } else { !meta.is_file() }) {
        return Err(format!("Not a regular package {}: {}", if dir { "directory" } else { "file" }, path.display()));
    }
    Ok(meta)
}

pub(super) fn safe_component(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.ends_with([' ', '.'])
        && !s.contains(['/', '\\', ':', '"', '\0'])
        && !s.chars().any(char::is_control)
        && matches!(Path::new(s).components().next(), Some(Component::Normal(_)))
        && Path::new(s).components().count() == 1
}

fn normalized_relative(path: &Path) -> Option<String> {
    path.components().map(|c| match c {
        Component::Normal(n) => n.to_str().filter(|v| safe_component(v)),
        _ => None,
    }).collect::<Option<Vec<_>>>().map(|parts| parts.join("/"))
}

/// The path itself may not exist yet (e.g. a fresh AI cache). Resolve its
/// nearest existing ancestor so an override/junction into the bundle cannot
/// be obscured by a missing child. Reject traversal or ambiguous paths.
fn resolve_existing_ancestor(path: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut p = absolute.as_path();
    let mut tail = Vec::new();
    loop {
        match fs::symlink_metadata(p) {
            Ok(_) => {
                let mut canonical = fs::canonicalize(p).map_err(|e| e.to_string())?;
                for name in tail.iter().rev() { canonical.push(name); }
                return Ok(canonical);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let name = p.file_name().and_then(|n| n.to_str()).filter(|n| safe_component(n))
                    .ok_or("Invalid protected path (missing ancestor)")?;
                tail.push(name.to_owned());
                p = p.parent().ok_or("Invalid protected path (missing ancestor)")?;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn check_protected(root: &Path, path: &Path) -> Result<(), String> {
    let protected = resolve_existing_ancestor(path)?;
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    if protected.starts_with(&root) {
        return Err(format!("Saved data or report is inside the update directory: {}", path.display()));
    }
    Ok(())
}

/// Validate the exact file tree represented by the license index, with no
/// unlisted files or reparse links. Limit traversal to the manifest size.
fn license_tree(root: &Path, expected: &BTreeSet<String>) -> Result<(), String> {
    let mut expected_dirs = BTreeSet::new();
    for file in expected {
        let p = Path::new(file);
        if normalized_relative(p).as_deref() != Some(file.as_str()) {
            return Err("Unsafe path in dependency notice index".into());
        }
        for dir in p.ancestors().skip(1).filter(|d| !d.as_os_str().is_empty()) {
            expected_dirs.insert(normalized_relative(dir).ok_or("Unsafe license directory")?);
        }
    }
    let mut found = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        plain(&dir, true)?;
        for e in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let path = e.map_err(|e| e.to_string())?.path();
            let relative = normalized_relative(path.strip_prefix(root).map_err(|e| e.to_string())?)
                .ok_or("Unsafe dependency notice path")?;
            let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if reparse(&meta) { return Err(format!("Unexpected linked package path: {}", path.display())); }
            if meta.is_dir() {
                if !expected_dirs.contains(&relative) {
                    return Err(format!("Unlisted package directory: {}", path.display()));
                }
                stack.push(path);
            } else if !meta.is_file() || !expected.contains(&relative) || !found.insert(relative) {
                return Err(format!("Unlisted package file: {}", path.display()));
            }
        }
    }
    if found != *expected { return Err("Dependency notice package is incomplete".into()); }
    Ok(())
}

/// Only a complete, dedicated release root can enter the directory-swap updater.
/// Hash and index readers are injectable for CPU-only regression tests.
pub(super) fn admit(
    exe: &Path, protected: &[PathBuf],
    sha256: impl FnOnce(&Path) -> Result<String, String>,
    license_index: impl FnOnce(&Path) -> Result<BTreeSet<String>, String>,
) -> Result<(), String> {
    if !exe.is_absolute() || exe.file_name().and_then(|n| n.to_str()) != Some("dewpoint.exe") {
        return Err("Updater requires a complete extracted Dewpoint release, not a standalone/development executable".into());
    }
    let root = exe.parent().ok_or("Update directory has no parent")?;
    if root.parent().is_none() {
        return Err("Refusing a volume root as an update directory".into());
    }
    plain(root, true)?;
    for path in protected { check_protected(root, path)?; }
    for e in fs::read_dir(root).map_err(|e| e.to_string())? {
        let name = e.map_err(|e| e.to_string())?.file_name();
        if !name.to_str().is_some_and(|n| ROOT_FILES.contains(&n) || n == "Licenses") {
            return Err(format!("Unlisted file in the update directory: {}", name.to_string_lossy()));
        }
    }
    for name in ROOT_FILES { plain(&root.join(name), false)?; }
    plain(&root.join("Licenses"), true)?;
    if fs::canonicalize(exe).map_err(|e| e.to_string())?.parent() != Some(fs::canonicalize(root).map_err(|e| e.to_string())?.as_path()) {
        return Err("Executable is outside its package directory".into());
    }
    let marker = root.join("SHA256.txt");
    if plain(&marker, false)?.len() > 512 { return Err("Malformed executable receipt".into()); }
    let text = fs::read_to_string(marker).map_err(|e| e.to_string())?;
    let parts: Vec<_> = text.split_whitespace().collect();
    if parts.len() != 2 || parts[1] != "dewpoint.exe" || parts[0].len() != 64
        || !parts[0].bytes().all(|b| b.is_ascii_hexdigit())
        || !parts[0].eq_ignore_ascii_case(&sha256(exe)?)
    {
        return Err("Executable does not match its release receipt".into());
    }
    let index = root.join("Licenses/index.json");
    if plain(&index, false)?.len() > 2 * 1024 * 1024 { return Err("Dependency index too large".into()); }
    let mut expected = license_index(&index)?;
    if expected.len() > 4096 { return Err("Dependency index too large".into()); }
    expected.extend(STATIC_LICENSE_FILES.iter().map(|n| (*n).to_owned()));
    license_tree(&root.join("Licenses"), &expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SHA: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
    struct Fixture(PathBuf);
    impl Fixture {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("dewpoint-update-root-{}-{name}", std::process::id()));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
        fn package(&self) -> PathBuf {
            let root = self.0.join("app");
            fs::create_dir(&root).unwrap();
            for name in ROOT_FILES { fs::write(root.join(name), b"fixture").unwrap(); }
            fs::write(root.join("SHA256.txt"), format!("{SHA}  dewpoint.exe\r\n")).unwrap();
            for name in STATIC_LICENSE_FILES.iter().copied().chain(["dep-1/LICENSE"]) {
                let path = root.join("Licenses").join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, b"fixture").unwrap();
            }
            root.join("dewpoint.exe")
        }
    }
    impl Drop for Fixture { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
    fn verify(exe: &Path, protected: &[PathBuf]) -> Result<(), String> {
        admit(exe, protected, |_| Ok(SHA.to_owned()), |_| Ok(BTreeSet::from(["dep-1/LICENSE".to_owned()])))
    }
    #[test]
    fn dedicated_complete_package_is_admitted_from_arbitrary_portable_name() {
        let f = Fixture::new("valid");
        let exe = f.package();
        assert!(STATIC_LICENSE_FILES.contains(&"whisper.cpp-LICENSE.txt"));
        assert!(exe.parent().unwrap().join("Licenses/whisper.cpp-LICENSE.txt").is_file());
        assert!(verify(&exe, &[f.0.join("data")]).is_ok());
    }
    #[test]
    fn dev_or_standalone_directory_never_enters_whole_folder_swap() {
        let f = Fixture::new("standalone");
        let exe = f.0.join("dewpoint.exe");
        fs::write(&exe, b"fixture").unwrap();
        assert!(verify(&exe, &[]).is_err());
        assert!(verify(&f.0.join("dewpoint-rune-preview.exe"), &[]).is_err());
    }
    #[test]
    fn package_with_user_report_or_nested_unlisted_file_is_denied() {
        let f = Fixture::new("unknown");
        let exe = f.package();
        let root = exe.parent().unwrap();
        let report = root.join("CARTA-report.txt");
        fs::write(&report, b"owner report").unwrap();
        assert!(verify(&exe, &[]).unwrap_err().contains("Unlisted"));
        assert_eq!(fs::read(&report).unwrap(), b"owner report");
        fs::remove_file(report).unwrap();
        fs::write(root.join("Licenses/dep-1/notes.txt"), b"personal note").unwrap();
        assert!(verify(&exe, &[]).unwrap_err().contains("Unlisted"));
    }
    #[test]
    fn protected_data_path_and_changed_executable_receipt_are_denied() {
        let f = Fixture::new("protected");
        let exe = f.package();
        let root = exe.parent().unwrap();
        assert!(verify(&exe, &[root.join("new-data/store")]).is_err());
        let changed = admit(&exe, &[], |_| Ok("0".repeat(64)), |_| Ok(BTreeSet::new()));
        assert!(changed.unwrap_err().contains("receipt"));
    }
    #[test]
    fn index_cannot_admit_traversal_and_missing_member() {
        let f = Fixture::new("index");
        let exe = f.package();
        assert!(!safe_component("..") && !safe_component("a/b") && !safe_component("a\\b"));
        let bad = admit(&exe, &[], |_| Ok(SHA.to_owned()), |_| Ok(BTreeSet::from(["../outside".into()])));
        assert!(bad.is_err());
        fs::remove_file(exe.parent().unwrap().join("Licenses/dep-1/LICENSE")).unwrap();
        assert!(verify(&exe, &[]).is_err());
    }
}
