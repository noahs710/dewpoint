//! Restart-scoped file restore. The pending request is immutable; the journal
//! records exact before/after bytes before the first replacement. On restart,
//! resume only if every destination is an exact original or exact replacement.
use super::{BACKUP_FILES, backups, preview_backup, write_backup};
use serde_json::{Value, json};
use std::{fs, io::{self, Read, Write}, path::{Path, PathBuf}, sync::atomic::{AtomicU64, Ordering}};

const PENDING: &str = "restore-pending.json";
const JOURNAL: &str = "restore-transaction.json";
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
// Three existing and three replacement text files, including JSON escaping.
const MAX_JOURNAL_BYTES: u64 = 384 * 1024 * 1024;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    name: String,
    before: Option<String>,
    after: String,
}

fn read_optional(path: &Path, limit: u64) -> Result<Option<String>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() || meta.len() > limit { return Err("Restore file is not a regular bounded file.".into()); }
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text).map_err(|e| e.to_string())?;
    if text.len() as u64 > limit { return Err("Restore file is too large.".into()); }
    Ok(Some(text))
}

fn missing(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.to_string()),
    }
}

/// Use a unique same-directory temp. A new marker must never clobber another
/// request; replacement is only used for exact candidates after verification.
fn write_atomic(path: &Path, text: &str, fresh: bool) -> Result<(), String> {
    let parent = path.parent().ok_or("Missing restore directory.")?;
    let name = path.file_name().ok_or("Missing restore filename.")?.to_string_lossy();
    let temp: PathBuf = loop {
        let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let now = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
        let candidate = parent.join(format!(".{name}.{}.{}.{}.restore.tmp", std::process::id(), now, seq));
        match fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(mut file) => {
                let result = file.write_all(text.as_bytes()).and_then(|_| file.sync_all());
                drop(file);
                if let Err(e) = result {
                    let _ = fs::remove_file(&candidate);
                    return Err(e.to_string());
                }
                break candidate;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    };
    let result = if fresh { fs::hard_link(&temp, path) } else { fs::rename(&temp, path) };
    if fresh || result.is_err() { let _ = fs::remove_file(temp); }
    result.map_err(|e| e.to_string())
}

fn desired(raw: &str) -> Result<Vec<(String,String)>, String> {
    let preview = preview_backup(raw)?;
    let value: Value = serde_json::from_str(&preview.raw).map_err(|e| e.to_string())?;
    preview.files.into_iter().map(|name| {
        let text = serde_json::to_string_pretty(&value["files"][&name]).map_err(|e| e.to_string())?;
        if text.len() as u64 > MAX_FILE_BYTES { return Err("Formatted restore file exceeds its size limit.".into()); }
        Ok((name, text))
    }).collect()
}

fn prepare(dir: &Path, raw: &str) -> Result<Vec<Entry>, String> {
    desired(raw)?.into_iter().map(|(name, after)| {
        let before = read_optional(&dir.join(&name), MAX_FILE_BYTES)?;
        Ok(Entry { name, before, after })
    }).collect()
}

fn journal(entries: &[Entry]) -> String {
    json!({"schema":"dewpoint-restore-transaction-v1","entries":entries.iter().map(|e|
        json!({"name":e.name,"before":e.before,"after":e.after})).collect::<Vec<_>>()}).to_string()
}

fn parse_journal(raw: &str) -> Result<Vec<Entry>, String> {
    let value: Value = serde_json::from_str(raw).map_err(|_| "Invalid restore journal.")?;
    if value["schema"] != "dewpoint-restore-transaction-v1" { return Err("Unsupported restore journal.".into()); }
    let rows = value["entries"].as_array().ok_or("Missing restore journal entries.")?;
    if rows.is_empty() || rows.len() > BACKUP_FILES.len() { return Err("Invalid restore journal entry count.".into()); }
    let mut out: Vec<Entry> = Vec::new();
    for row in rows {
        let name = row["name"].as_str().ok_or("Missing restore name.")?.to_string();
        if !BACKUP_FILES.contains(&name.as_str()) || out.iter().any(|e| e.name == name) { return Err("Unknown or duplicate restore file.".into()); }
        let before = match row.get("before") {
            Some(Value::Null) => None,
            Some(Value::String(text)) if text.len() as u64 <= MAX_FILE_BYTES => Some(text.clone()),
            _ => return Err("Invalid original restore bytes.".into()),
        };
        let after = row["after"].as_str().filter(|s| s.len() as u64 <= MAX_FILE_BYTES).ok_or("Invalid replacement restore bytes.")?.to_string();
        out.push(Entry { name, before, after });
    }
    Ok(out)
}

fn observed(dir: &Path, entry: &Entry) -> Result<Option<String>, String> {
    read_optional(&dir.join(&entry.name), MAX_FILE_BYTES)
}

fn exact_after(observed: &Option<String>, entry: &Entry) -> bool {
    observed.as_ref() == Some(&entry.after)
}

fn verify(dir: &Path, entries: &[Entry], committed_only: bool) -> Result<(), String> {
    for entry in entries {
        let current = observed(dir, entry)?;
        if !exact_after(&current, entry) && (committed_only || current != entry.before) {
            return Err(format!("{} changed independently; restore stopped without replacing that file.", entry.name));
        }
    }
    Ok(())
}

fn finish_with(dir: &Path, entries: &[Entry], replace: impl Fn(&Path, &str) -> Result<(), String>) -> Result<(), String> {
    // Check every file before doing any additional write after restart.
    verify(dir, entries, false)?;
    for entry in entries {
        let current = observed(dir, entry)?;
        if exact_after(&current, entry) { continue; }
        if current != entry.before { return Err(format!("{} changed independently; restore stopped.", entry.name)); }
        replace(&dir.join(&entry.name), &entry.after)?;
    }
    verify(dir, entries, true)
}

pub(super) fn queue(raw: &str, dir: &Path) -> Result<(), String> {
    backups::guard_store(dir, &preview_backup(raw)?)?;
    if !missing(&dir.join(PENDING))? || !missing(&dir.join(JOURNAL))? {
        return Err("A restore is already scheduled or needs recovery.".into());
    }
    write_atomic(&dir.join(PENDING), raw, true)
}

pub(super) fn apply(dir: &Path) -> Result<(), String> {
    let pending_path = dir.join(PENDING);
    let journal_path = dir.join(JOURNAL);
    let pending = read_optional(&pending_path, MAX_FILE_BYTES)?;
    let current_journal = read_optional(&journal_path, MAX_JOURNAL_BYTES)?;
    match (pending, current_journal) {
        (None, None) => Ok(()),
        (None, Some(text)) => {
            // Crash after deleting pending but before deleting committed journal.
            let entries = parse_journal(&text)?;
            verify(dir, &entries, true)?;
            fs::remove_file(journal_path).map_err(|e| e.to_string())
        }
        (Some(raw), journal_text) => {
            let entries = if let Some(text) = journal_text {
                let entries = parse_journal(&text)?;
                let wanted = desired(&raw)?;
                if entries.len() != wanted.len() || !entries.iter().zip(wanted).all(|(e,(name,after))| e.name == name && e.after == after) {
                    return Err("Pending restore no longer matches its recovery journal.".into());
                }
                entries
            } else {
                let preview = preview_backup(&raw)?;
                if let Err(reason) = backups::guard_store(dir, &preview) {
                    let cancelled = dir.join(format!("restore-cancelled-{}.json", chrono::Utc::now().timestamp_millis()));
                    write_atomic(&cancelled, &raw, true)?;
                    fs::remove_file(&pending_path).map_err(|e| e.to_string())?;
                    return Err(format!("Restore cancelled: {reason} Reopen Dewpoint to continue."));
                }
                let entries = prepare(dir, &raw)?;
                let recovery = dir.join("backups").join(format!("before-restore-{}.json", chrono::Utc::now().timestamp_millis()));
                if BACKUP_FILES.iter().any(|name| dir.join(name).exists()) { write_backup(dir, &recovery)?; }
                // Do not publish a journal if the baseline moved during backup.
                for entry in &entries {
                    if observed(dir, entry)? != entry.before { return Err("The original data changed during backup; restore paused.".into()); }
                }
                let text = journal(&entries);
                if text.len() as u64 > MAX_JOURNAL_BYTES { return Err("Restore journal exceeds its size limit.".into()); }
                write_atomic(&journal_path, &text, true)?;
                entries
            };
            if read_optional(&pending_path, MAX_FILE_BYTES)?.as_deref() != Some(raw.as_str()) {
                return Err("Pending restore changed before commit.".into());
            }
            let saved = read_optional(&journal_path, MAX_JOURNAL_BYTES)?.ok_or("Restore journal disappeared before commit.")?;
            if parse_journal(&saved)? != entries { return Err("Restore journal changed before commit.".into()); }
            finish_with(dir, &entries, |path,text| write_atomic(path,text,false))?;
            // Leave journal last so interruption at either removal is recoverable.
            if read_optional(&pending_path, MAX_FILE_BYTES)?.as_deref() != Some(raw.as_str()) {
                return Err("Pending restore changed during commit.".into());
            }
            fs::remove_file(pending_path).map_err(|e| e.to_string())?;
            fs::remove_file(journal_path).map_err(|e| e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("dewpoint-restore-fixture-{}-{n}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Fixture { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
    fn backup() -> String {
        json!({"schema":"dewpoint-backup-v1","version":1,"files":{
            "store.json":{"sessions":[],"curves":[]},
            "experience.json":{"default":{"coach":1}}
        }}).to_string()
    }
    fn seed(dir: &Path) -> Vec<Entry> {
        fs::write(dir.join("experience.json"), "{\"default\":{\"coach\":0}}").unwrap();
        fs::write(dir.join("store.json"), "{\"sessions\":[]}").unwrap();
        let raw = backup();
        queue(&raw, dir).unwrap();
        let entries = prepare(dir, &raw).unwrap();
        write_atomic(&dir.join(JOURNAL), &journal(&entries), true).unwrap();
        entries
    }
    #[test]
    fn interrupted_restore_resumes_exact_remaining_files() {
        let f = Fixture::new(); let dir = &f.0; let entries = seed(dir);
        // The first replacement succeeds; a real disk error may prevent the second.
        assert!(finish_with(dir, &entries, |path,text| {
            if path.ends_with("store.json") { return Err("injected replacement failure".into()); }
            write_atomic(path,text,false)
        }).is_err());
        assert!(exact_after(&observed(dir,&entries[0]).unwrap(),&entries[0]));
        assert_eq!(observed(dir,&entries[1]).unwrap(), entries[1].before);
        assert!(dir.join(PENDING).exists() && dir.join(JOURNAL).exists());
        apply(dir).unwrap();
        assert!(!dir.join(PENDING).exists() && !dir.join(JOURNAL).exists());
        verify(dir,&entries,true).unwrap();
    }
    #[test]
    fn independent_edit_stops_recovery_before_remaining_replacements() {
        let f = Fixture::new(); let dir = &f.0; let entries = seed(dir);
        write_atomic(&dir.join(&entries[0].name), &entries[0].after, false).unwrap();
        fs::write(dir.join(&entries[0].name), "{\"external_change\":true}").unwrap();
        assert!(apply(dir).unwrap_err().contains("changed independently"));
        assert_eq!(observed(dir,&entries[1]).unwrap(), entries[1].before);
        assert_eq!(fs::read_to_string(dir.join(&entries[0].name)).unwrap(), "{\"external_change\":true}");
        assert!(dir.join(PENDING).exists() && dir.join(JOURNAL).exists());
    }
    #[test]
    fn committed_journal_cleanup_is_idempotent_and_never_replays() {
        let f = Fixture::new(); let dir = &f.0; let entries = seed(dir);
        finish_with(dir,&entries,|path,text|write_atomic(path,text,false)).unwrap();
        fs::remove_file(dir.join(PENDING)).unwrap();
        apply(dir).unwrap();
        apply(dir).unwrap();
        assert!(!dir.join(JOURNAL).exists());
        verify(dir,&entries,true).unwrap();
    }
    #[test]
    fn journal_rejects_unexpected_file_and_pending_mismatch() {
        let f = Fixture::new(); let dir = &f.0; let entries = seed(dir);
        let malicious = journal(&entries).replace("experience.json", "../outside.json");
        assert!(parse_journal(&malicious).is_err());
        let raw = backup().replace("\"coach\":1", "\"coach\":2");
        fs::write(dir.join(PENDING), raw).unwrap();
        assert!(apply(dir).unwrap_err().contains("no longer matches"));
        for e in entries { assert_eq!(observed(dir,&e).unwrap(), e.before); }
    }
}
