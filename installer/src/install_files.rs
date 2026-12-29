//! Filesystem admission and transactional replacement for Dewpoint Setup.
//! A package marker identifies an ordinary prior install, not permission to erase user files.
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[cfg(windows)]
fn reparse(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn reparse(meta: &Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn inspect(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn plain_file(path: &Path) -> io::Result<Metadata> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || reparse(&meta) {
        return Err(io::Error::other("expected regular, non-reparse file"));
    }
    Ok(meta)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Existing { Absent, Empty, Dewpoint }

fn admit(target: &Path, hash_exe: &impl Fn(&Path) -> io::Result<String>) -> io::Result<Existing> {
    let Some(meta) = inspect(target)? else { return Ok(Existing::Absent) };
    if !meta.is_dir() || reparse(&meta) {
        return Err(io::Error::other("not a regular, non-reparse directory"));
    }
    if fs::read_dir(target)?.next().transpose()?.is_none() {
        return Ok(Existing::Empty);
    }
    let exe = target.join("dewpoint.exe");
    let marker = target.join("SHA256.txt");
    // Older releases have one executable receipt. The optional resident helper
    // adds a second, exact named entry; no arbitrary receipt paths are admitted.
    // Reject arbitrary folders and malformed, missing or mismatched markers.
    if plain_file(&exe)?.len() < 2 || plain_file(&marker)?.len() > 512 {
        return Err(io::Error::other("invalid Dewpoint package marker"));
    }
    let mut magic = [0u8; 2];
    File::open(&exe)?.read_exact(&mut magic)?;
    let line = fs::read_to_string(&marker)?;
    let fields: Vec<_> = line.split_whitespace().collect();
    if magic != *b"MZ" || !matches!(fields.len(), 2 | 4) || fields[1] != "dewpoint.exe"
        || fields[0].len() != 64 || !fields[0].bytes().all(|c| c.is_ascii_hexdigit())
        || !fields[0].eq_ignore_ascii_case(&hash_exe(&exe)?)
    {
        return Err(io::Error::other("existing executable does not match the Dewpoint package receipt"));
    }
    let helper = target.join("pocket-tts-resident.exe");
    let helper_present = inspect(&helper)?.is_some();
    if helper_present != (fields.len() == 4) {
        return Err(io::Error::other("resident helper receipt is incomplete"));
    }
    if helper_present {
        if fields[3] != "pocket-tts-resident.exe" || fields[2].len() != 64
            || !fields[2].bytes().all(|c| c.is_ascii_hexdigit())
            || plain_file(&helper)?.len() < 2
        {
            return Err(io::Error::other("invalid resident helper receipt"));
        }
        let mut magic = [0u8; 2];
        File::open(&helper)?.read_exact(&mut magic)?;
        if magic != *b"MZ" || !fields[2].eq_ignore_ascii_case(&hash_exe(&helper)?) {
            return Err(io::Error::other("resident helper does not match its receipt"));
        }
    }
    Ok(Existing::Dewpoint)
}

fn equal_files(a: &Path, b: &Path, len: u64) -> io::Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut ab, mut bb) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
    let mut remain = len;
    while remain > 0 {
        let count = remain.min(ab.len() as u64) as usize;
        a.read_exact(&mut ab[..count])?;
        b.read_exact(&mut bb[..count])?;
        if ab[..count] != bb[..count] { return Ok(false) }
        remain -= count as u64;
    }
    // Reject a file that grew after metadata was captured.
    Ok(a.read(&mut ab[..1])? == 0 && b.read(&mut bb[..1])? == 0)
}

/// Equal means both complete trees, including every nested member and byte, are equal.
/// Unknown data, modified files, links/reparse points and I/O errors cannot become a no-op.
fn equal_tree(a: &Path, b: &Path) -> io::Result<bool> {
    let (am, bm) = (fs::symlink_metadata(a)?, fs::symlink_metadata(b)?);
    if reparse(&am) || reparse(&bm) { return Ok(false) }
    if am.is_file() && bm.is_file() {
        return Ok(am.len() == bm.len() && equal_files(a, b, am.len())?);
    }
    if !am.is_dir() || !bm.is_dir() { return Ok(false) }
    let mut names_a = fs::read_dir(a)?.map(|e| e.map(|x| x.file_name())).collect::<io::Result<Vec<_>>>()?;
    let mut names_b = fs::read_dir(b)?.map(|e| e.map(|x| x.file_name())).collect::<io::Result<Vec<_>>>()?;
    names_a.sort_unstable();
    names_b.sort_unstable();
    if names_a != names_b { return Ok(false) }
    for name in names_a {
        if !equal_tree(&a.join(&name), &b.join(&name))? { return Ok(false) }
    }
    Ok(true)
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum ReplaceOutcome {
    Installed { backup: Option<PathBuf> },
    AlreadyIdentical,
}

/// Never pre-delete a stale transaction directory. A nonidentical previous installation
/// is backed up intact and reported to the owner; only an empty prior directory is removed.
pub(crate) fn replace_install(
    source: &Path, target: &Path, pid: u32,
    hash_exe: impl Fn(&Path) -> io::Result<String>,
) -> Result<ReplaceOutcome, String> {
    let parent = target.parent().ok_or("The install folder has no parent folder.")?;
    let name = target.file_name().and_then(std::ffi::OsStr::to_str)
        .ok_or("The install folder has an invalid name.")?;
    let staging = parent.join(format!(".{name}.staging-{pid}"));
    let backup = parent.join(format!(".{name}.old-{pid}"));
    let existing = admit(target, &hash_exe).map_err(|e| format!(
        "Refusing to replace '{}': {e}. Choose an empty folder or an intact Dewpoint installation.",
        target.display()
    ))?;
    for p in [&staging, &backup] {
        if inspect(p).map_err(|e| format!("Could not inspect '{}': {e}", p.display()))?.is_some() {
            return Err(format!("Refusing to overwrite existing transaction folder '{}'.", p.display()));
        }
    }
    if existing == Existing::Dewpoint && equal_tree(source, target).unwrap_or(false) {
        return Ok(ReplaceOutcome::AlreadyIdentical);
    }
    fs::create_dir_all(parent).map_err(|e| format!("Could not create '{}': {e}", parent.display()))?;
    move_dir(source, &staging)
        .map_err(|e| format!("Could not prepare files in '{}': {e}. Prepared files, if any, remain in '{}'.", parent.display(), staging.display()))?;
    let had_existing = existing != Existing::Absent;
    // Detect a destination appearing/changing during preparation before renaming it.
    let now = admit(target, &hash_exe).map_err(|e| format!("Install destination changed: {e}. Prepared files remain in '{}'.", staging.display()))?;
    if now != existing {
        return Err(format!("Install destination changed during preparation; files remain in '{}'.", staging.display()));
    }
    if had_existing {
        if let Err(e) = fs::rename(target, &backup) {
            return Err(format!("Could not replace '{}': {e}. Close Dewpoint and windows in that folder; prepared files remain in '{}'.", target.display(), staging.display()));
        }
    }
    if let Err(e) = fs::rename(&staging, target) {
        let recovery = if had_existing {
            match fs::rename(&backup, target) {
                Ok(()) => "Previous installation restored.".to_owned(),
                Err(restore) => format!("Previous installation preserved in '{}'; restore failed: {restore}.", backup.display()),
            }
        } else { "No previous installation was moved.".to_owned() };
        return Err(format!("Could not finish installing to '{}': {e}. {recovery} Prepared files remain in '{}'.", target.display(), staging.display()));
    }
    if existing == Existing::Empty {
        // A non-empty folder cannot be removed by this operation.
        if fs::remove_dir(&backup).is_ok() {
            return Ok(ReplaceOutcome::Installed { backup: None });
        }
    }
    Ok(ReplaceOutcome::Installed { backup: had_existing.then_some(backup) })
}

fn move_dir(source: &Path, dest: &Path) -> io::Result<()> {
    match fs::rename(source, dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_tree(source, dest)?;
            // The unpacked source resides under Setup's newly created temporary root and
            // will be retired by its guard. No arbitrary directory is deleted here.
            Ok(())
        }
    }
}

fn copy_tree(source: &Path, dest: &Path) -> io::Result<()> {
    fs::create_dir(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        let to = dest.join(entry.file_name());
        if reparse(&meta) { return Err(io::Error::other("unsupported reparse entry")) }
        if meta.is_dir() {
            copy_tree(&entry.path(), &to)?;
        } else if meta.is_file() {
            fs::copy(entry.path(), &to)?;
        } else {
            return Err(io::Error::other("unsupported bundle entry"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const HASH: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("dewpoint-install-files-{}-{name}", std::process::id()));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
        fn bundle(&self, name: &str) -> PathBuf {
            let p = self.0.join(name);
            fs::create_dir(&p).unwrap();
            fs::write(p.join("dewpoint.exe"), b"MZ fake fixture").unwrap();
            fs::write(p.join("SHA256.txt"), format!("{HASH}  dewpoint.exe\r\n")).unwrap();
            fs::create_dir(p.join("Licenses")).unwrap();
            fs::write(p.join("Licenses/notice.txt"), b"fixture notice").unwrap();
            p
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }
    fn fake_hash(_: &Path) -> io::Result<String> { Ok(HASH.to_ascii_uppercase()) }
    #[test]
    fn unrelated_folder_and_mismatched_receipt_are_left_untouched() {
        let t = Temp::new("guard");
        let src = t.bundle("source");
        let target = t.0.join("documents");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("notes.txt"), b"keep me").unwrap();
        assert!(replace_install(&src, &target, 10, fake_hash).is_err());
        assert_eq!(fs::read(target.join("notes.txt")).unwrap(), b"keep me");
        assert!(src.is_dir());
        let broken = t.bundle("broken");
        fs::write(broken.join("SHA256.txt"), format!("{}  dewpoint.exe", "0".repeat(64))).unwrap();
        assert!(replace_install(&src, &broken, 10, fake_hash).is_err());
        assert!(src.is_dir() && broken.is_dir());
    }
    #[test]
    fn transaction_collisions_are_not_deleted() {
        let t = Temp::new("collision");
        let src = t.bundle("source");
        let target = t.0.join("app");
        let stage = t.0.join(".app.staging-11");
        let backup = t.0.join(".app.old-11");
        for colliding in [stage, backup] {
            fs::create_dir(&colliding).unwrap();
            fs::write(colliding.join("recover.txt"), b"old data").unwrap();
            assert!(replace_install(&src, &target, 11, fake_hash).is_err());
            assert_eq!(fs::read(colliding.join("recover.txt")).unwrap(), b"old data");
            fs::remove_file(colliding.join("recover.txt")).unwrap();
            fs::remove_dir(colliding).unwrap();
        }
        assert!(!target.exists() && src.is_dir());
    }
    #[test]
    fn identical_reinstall_is_noop_but_changed_or_unowned_members_are_kept() {
        let t = Temp::new("preserve");
        let mut src = t.bundle("source");
        let target = t.bundle("app");
        assert_eq!(replace_install(&src, &target, 12, fake_hash).unwrap(), ReplaceOutcome::AlreadyIdentical);
        assert!(src.exists());
        fs::write(target.join("CARTA-report.txt"), b"user report").unwrap();
        fs::write(target.join("Licenses/notice.txt"), b"edited notice").unwrap();
        let backup = match replace_install(&src, &target, 12, fake_hash).unwrap() {
            ReplaceOutcome::Installed { backup: Some(p) } => p,
            other => panic!("missing preserved backup: {other:?}"),
        };
        assert_eq!(fs::read(backup.join("CARTA-report.txt")).unwrap(), b"user report");
        assert_eq!(fs::read(backup.join("Licenses/notice.txt")).unwrap(), b"edited notice");
        assert_eq!(fs::read(target.join("Licenses/notice.txt")).unwrap(), b"fixture notice");
        src = t.bundle("source2");
        assert_eq!(replace_install(&src, &target, 13, fake_hash).unwrap(), ReplaceOutcome::AlreadyIdentical);
    }
    #[test]
    fn optional_resident_receipt_is_validated_before_replacement() {
        let t = Temp::new("resident");
        let source = t.bundle("source");
        let target = t.bundle("target");
        let helper = target.join("pocket-tts-resident.exe");
        fs::write(&helper, b"MZ resident fixture").unwrap();
        let marker = target.join("SHA256.txt");
        assert!(replace_install(&source, &target, 100, fake_hash).is_err());
        fs::write(&marker, format!("{HASH}  dewpoint.exe\r\n{HASH}  pocket-tts-resident.exe\r\n")).unwrap();
        assert_eq!(admit(&target, &fake_hash).unwrap(), Existing::Dewpoint);
        fs::write(&marker, format!("{HASH}  dewpoint.exe\r\n{}  pocket-tts-resident.exe\r\n", "0".repeat(64))).unwrap();
        assert!(replace_install(&source, &target, 101, fake_hash).is_err());
        assert!(helper.is_file() && source.is_dir());
        fs::write(&marker, format!("{HASH}  dewpoint.exe\r\n{HASH}  ../helper.exe\r\n")).unwrap();
        assert!(replace_install(&source, &target, 102, fake_hash).is_err());
        fs::write(&marker, format!("{HASH}  dewpoint.exe\r\n{HASH}  pocket-tts-resident.exe\r\n")).unwrap();
        let outcome = replace_install(&source, &target, 103, fake_hash).unwrap();
        let ReplaceOutcome::Installed { backup: Some(backup) } = outcome else { panic!("missing backup") };
        assert_eq!(fs::read(backup.join("pocket-tts-resident.exe")).unwrap(), b"MZ resident fixture");
        assert!(!target.join("pocket-tts-resident.exe").exists());
    }
    #[test]
    fn new_or_empty_destination_installs_without_backup() {
        let t = Temp::new("new");
        for (name, pid, empty) in [("absent", 14, false), ("empty", 15, true)] {
            let src = t.bundle(&format!("source-{pid}"));
            let target = t.0.join(name);
            if empty { fs::create_dir(&target).unwrap(); }
            assert_eq!(replace_install(&src, &target, pid, fake_hash).unwrap(), ReplaceOutcome::Installed { backup: None });
            assert!(target.join("dewpoint.exe").is_file());
        }
    }
}
