use super::*;

struct Data(PathBuf);
impl Data {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "dewpoint-backups-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("store.json"), r#"{"sessions":[]}"#).unwrap();
        fs::write(dir.join("experience.json"), r#"{"default":{"coach":1}}"#).unwrap();
        Self(dir)
    }
}
impl Drop for Data {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn selected_restore_preserves_unselected_files_and_saves_originals() {
    let Data(ref dir) = Data::new();
    let mut preview = preview_backup(&super::super::build_backup(dir).unwrap()).unwrap();
    preview.selected.clear();
    assert!(preview.filtered().is_err());
    preview.toggle("experience.json");
    fs::write(dir.join("experience.json"), r#"{"default":{"coach":0}}"#).unwrap();
    let current = br#"{"sessions":[],"curves":[]}"#;
    fs::write(dir.join("store.json"), current).unwrap();
    queue_restore(&preview.filtered().unwrap(), dir).unwrap();
    super::super::apply_pending_restore(dir).unwrap();
    assert_eq!(fs::read(dir.join("store.json")).unwrap(), current);
    let restored: Value =
        serde_json::from_slice(&fs::read(dir.join("experience.json")).unwrap()).unwrap();
    assert_eq!(restored["default"]["coach"], 1);
    assert_eq!(fs::read_dir(dir.join("backups")).unwrap().count(), 1);
}

#[test]
fn schedule_and_cleanup_preserve_manual_recovery_and_unrelated_files() {
    let Data(ref dir) = Data::new();
    let folder = dir.join("backups");
    fs::create_dir(&folder).unwrap();
    for name in [
        "before-restore-1.json",
        "dewpoint-backup-1.json",
        "auto-not-mine.json",
    ] {
        fs::write(folder.join(name), b"preserve").unwrap();
    }
    let now = 1_800_000_000;
    for i in 0..5 {
        automatic(dir, now + i * 86400, 1, 3).unwrap();
    }
    assert_eq!(list_auto(dir).unwrap().len(), 3);
    let original = list_auto(dir).unwrap();
    automatic(dir, now + 4 * 86400 + 60, 1, 3).unwrap();
    automatic(dir, now + 5 * 86400, 7, 3).unwrap();
    assert_eq!(original, list_auto(dir).unwrap());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 6);
    assert!(prune(dir, 1).unwrap().contains("2"));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 4);
    assert!(latest(dir, true).unwrap().name.starts_with("dewpoint-auto-"));
}

#[test]
fn invalid_data_never_rotates_out_a_good_backup() {
    let Data(ref dir) = Data::new();
    automatic(dir, 1_800_000_000, 1, 3).unwrap();
    let original = list_auto(dir).unwrap();
    fs::write(dir.join("store.json"), r#"{"sessions":false}"#).unwrap();
    assert!(automatic(dir, 1_800_086_400, 1, 1).is_err());
    assert_eq!(original, list_auto(dir).unwrap());
}

#[test]
fn pending_device_recovery_blocks_store_replacement() {
    let Data(ref dir) = Data::new();
    let raw = super::super::build_backup(dir).unwrap();
    let active = br#"{"sessions":[],"curve_vault":{"slot":3}}"#;
    fs::write(dir.join("store.json"), active).unwrap();
    assert!(queue_restore(&raw, dir).is_err());
    assert!(!dir.join("restore-pending.json").exists());
    assert_eq!(fs::read(dir.join("store.json")).unwrap(), active);
}

#[test]
fn cleanup_preserves_latest_usable_backup_even_when_newest_is_corrupt() {
    let Data(ref dir) = Data::new();
    let backup = |n| dir.join("backups").join(format!("dewpoint-auto-{n}.json"));
    write_backup(dir, &backup(1)).unwrap();
    write_backup(dir, &backup(2)).unwrap();
    fs::write(backup(3), "incomplete").unwrap();
    execute(dir, Action::Cleanup).unwrap();
    assert!(!backup(1).exists());
    assert!(backup(2).exists());
    assert_eq!(fs::read_to_string(backup(3)).unwrap(), "incomplete");
    let Outcome::Preview(preview) = execute(dir, Action::Preview(true)).unwrap() else {
        panic!("expected a backup preview")
    };
    assert_eq!(preview.name, "dewpoint-auto-2.json");
    fs::remove_file(backup(2)).unwrap();
    assert!(execute(dir, Action::Preview(true)).is_err());
}
