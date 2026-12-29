//! Admit only Dewpoint's dedicated complete portable/installed package directory.
//! The underlying Windows updater swaps a whole directory, not one executable.
use std::collections::BTreeSet;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Component, Path, PathBuf};

const ROOT_FILES: &[&str] = &["dewpoint.exe", "SHA256.txt", "README.txt", "Dewpoint.cmd",
    "Dewpoint-Isolated-Data.cmd", "Device-Free-Preview.cmd", "Simulator.cmd", "CARTA Test.cmd"];
const RESIDENT_HELPER: &str = "pocket-tts-resident.exe";
// The exact local candidate helper and notice manifest. Future signed builds must
// independently verify and update these pins, alongside the resident runtime pin.
const RESIDENT_SHA: &str = "f7dd9d23f5ad1fcb9151c701d8f47b765c813be8d0504e6d85db8f4957883ba2";
const RESIDENT_BYTES: u64 = 19_615_232;
const RESIDENT_MANIFEST_SHA: &str = "fffbe902a22e95f99846545546fd4d5617e24b84cc46c384d1135ef97e5222a8";
const RESIDENT_MANIFEST: &str = "Pocket-Resident/manifest.json";
fn valid_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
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
    sha256: impl Fn(&Path) -> Result<String, String>,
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
        if !name.to_str().is_some_and(|n| ROOT_FILES.contains(&n) || n == "Licenses" || n == RESIDENT_HELPER) {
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
    if !matches!(parts.len(), 2 | 4) || parts[1] != "dewpoint.exe"
        || !valid_digest(parts[0]) || !parts[0].eq_ignore_ascii_case(&sha256(exe)?)
    {
        return Err("Executable does not match its release receipt".into());
    }
    let helper = root.join(RESIDENT_HELPER);
    let resident_present = match fs::symlink_metadata(&helper) {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.to_string()),
    };
    if resident_present != (parts.len() == 4) {
        return Err("Resident helper does not match its release receipt".into());
    }
    let mut resident_notices = Vec::new();
    if resident_present {
        if parts[3] != RESIDENT_HELPER || !parts[2].eq_ignore_ascii_case(RESIDENT_SHA)
            || plain(&helper, false)?.len() != RESIDENT_BYTES
            || !sha256(&helper)?.eq_ignore_ascii_case(RESIDENT_SHA)
        {
            return Err("Resident helper failed exact release verification".into());
        }
        let notices = root.join("Licenses/Pocket-Resident");
        plain(&notices, true)?;
        let manifest = root.join("Licenses").join(RESIDENT_MANIFEST);
        if plain(&manifest, false)?.len() > 512 * 1024
            || !sha256(&manifest)?.eq_ignore_ascii_case(RESIDENT_MANIFEST_SHA)
        {
            return Err("Resident notice manifest failed exact release verification".into());
        }
        let raw = fs::read(manifest).map_err(|e| e.to_string())?;
        let manifest: serde_json::Value = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        if manifest.get("schema").and_then(|v| v.as_u64()) != Some(1)
            || manifest.get("complete").and_then(|v| v.as_bool()) != Some(true)
            || manifest.get("helper_bytes").and_then(|v| v.as_u64()) != Some(RESIDENT_BYTES)
            || !manifest.get("helper_sha256").and_then(|v| v.as_str()).is_some_and(|h| h.eq_ignore_ascii_case(RESIDENT_SHA))
        {
            return Err("Invalid resident notice manifest".into());
        }
        let files = manifest.get("notice_files").and_then(|v| v.as_object())
            .ok_or("Missing resident notice inventory")?;
        if files.is_empty() || files.len() > 1024 {
            return Err("Invalid resident notice inventory size".into());
        }
        for (relative, hash) in files {
            if relative == "manifest.json" || normalized_relative(Path::new(relative)).as_deref() != Some(relative.as_str()) {
                return Err("Unsafe resident notice path".into());
            }
            let digest = hash.as_str().filter(|h| valid_digest(h)).ok_or("Invalid resident notice hash")?;
            resident_notices.push((format!("Pocket-Resident/{relative}"), digest.to_owned()));
        }
    }
    let index = root.join("Licenses/index.json");
    if plain(&index, false)?.len() > 2 * 1024 * 1024 { return Err("Dependency index too large".into()); }
    let mut expected = license_index(&index)?;
    if expected.len() > 4096 { return Err("Dependency index too large".into()); }
    expected.extend(STATIC_LICENSE_FILES.iter().map(|n| (*n).to_owned()));
    if resident_present {
        expected.insert(RESIDENT_MANIFEST.to_owned());
        expected.extend(resident_notices.iter().map(|(path, _)| path.clone()));
    }
    let licenses = root.join("Licenses");
    license_tree(&licenses, &expected)?;
    // Tree validation above rejects all extra files, missing members, and reparse
    // ancestors before any resident notice content is read.
    let mut total = 0u64;
    for (relative, digest) in resident_notices {
        let path = licenses.join(relative);
        total = total.checked_add(plain(&path, false)?.len()).ok_or("Resident notice size overflow")?;
        if total > 20 * 1024 * 1024 || !sha256(&path)?.eq_ignore_ascii_case(&digest) {
            return Err("Resident notice content failed verification".into());
        }
    }
    Ok(())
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
    fn optional_pinned_resident_bundle_is_admitted_but_tampering_is_not() {
        let f = Fixture::new("resident");
        let exe = f.package();
        let root = exe.parent().unwrap();
        let helper = root.join(RESIDENT_HELPER);
        let file = fs::File::create(&helper).unwrap();
        file.set_len(RESIDENT_BYTES).unwrap();
        drop(file);
        let marker = root.join("SHA256.txt");
        let licenses = root.join("Licenses/Pocket-Resident");
        fs::create_dir_all(licenses.join("dep")).unwrap();
        let notice = licenses.join("dep/LICENSE");
        fs::write(&notice, b"fixture").unwrap();
        let manifest = licenses.join("manifest.json");
        let witness = serde_json::json!({
            "schema":1, "complete":true, "helper_sha256":RESIDENT_SHA,
            "helper_bytes":RESIDENT_BYTES, "notice_files":{"dep/LICENSE":SHA}
        });
        fs::write(&manifest, witness.to_string()).unwrap();
        let check = |tamper: Option<&Path>| admit(&exe, &[], |path| {
            Ok(if tamper == Some(path) { "0".repeat(64) }
               else if path == helper { RESIDENT_SHA.to_owned() }
               else if path == manifest { RESIDENT_MANIFEST_SHA.to_owned() }
               else { SHA.to_owned() })
        }, |_| Ok(BTreeSet::from(["dep-1/LICENSE".to_owned()])));
        assert!(check(None).is_err(), "extra unreceipted helper must be denied");
        fs::write(&marker, format!("{SHA}  dewpoint.exe\r\n{RESIDENT_SHA}  {RESIDENT_HELPER}\r\n")).unwrap();
        assert!(check(None).is_ok());
        for changed in [&helper, &manifest, &notice] {
            assert!(check(Some(changed)).is_err());
        }
        fs::write(licenses.join("unlisted.txt"), b"owner data").unwrap();
        assert!(check(None).is_err());
        fs::remove_file(licenses.join("unlisted.txt")).unwrap();
        fs::remove_file(&notice).unwrap();
        assert!(check(None).is_err());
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
