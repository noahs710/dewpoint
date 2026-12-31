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
fn direct_schedule_and_retention_choices_preserve_the_other_preference() {
    let mut x = Experience::default();
    x.prefs["backups"] = json!({"days": 0, "keep": 7});
    x.backups.next = Some(Instant::now());

    assert!(apply_backup_preference(&mut x, BackupPreference::Schedule(7)));
    assert_eq!(settings(&x), (7, 7));
    assert!(x.backups.next.is_none());
    assert!(!apply_backup_preference(&mut x, BackupPreference::Schedule(7)));
    assert!(apply_backup_preference(&mut x, BackupPreference::Retention(14)));
    assert_eq!(settings(&x), (7, 14));
    assert!(apply_backup_preference(&mut x, BackupPreference::Schedule(0)));
    assert_eq!(settings(&x), (0, 14));
    assert!(!apply_backup_preference(&mut x, BackupPreference::Retention(99)));
    assert_eq!(settings(&x), (0, 14));
}

#[test]
fn preview_lists_backup_choices_but_never_changes_preferences() {
    fn render(s: &State, _: &mut rune::Cx<State>) -> El {
        panel(rune::col(), crate::palette::THEMES[0], s)
    }
    let mut rt = rune::Runtime::new(State::default(), render, (720., 520.), rune::Env::new(true, 1.));
    rt.frame(0.);
    let before = rt.state.experience.prefs.clone();
    for key in ["backup-schedule-0", "backup-schedule-1", "backup-schedule-2",
                "backup-keep-0", "backup-keep-1", "backup-keep-2"] {
        assert!(rt.find(key).is_some(), "{key}");
        rt.click(key);
        rt.frame(0.1);
    }
    assert_eq!(rt.state.experience.prefs, before);
    assert_eq!(rt.state.bridge.pending_count(), 0);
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

fn recovery_fixture() -> dewpoint_core::store::CurveVaultBackup {
    dewpoint_core::store::CurveVaultBackup {
        owner: None, curve_id: "fixture".into(), slot: 3, original_slot: 0,
        leaves: vec![("name".into(), b"Original profile".to_vec())],
        expected_scratch: Some(vec![("name".into(), b"Dewpoint Curve".to_vec())]),
        created_at: "fixture".into(),
    }
}

#[test]
fn explicit_recovery_record_preserves_exact_journal_and_cannot_be_imported() {
    let Data(ref dir) = Data::new();
    let before = fs::read(dir.join("store.json")).unwrap();
    let backup = recovery_fixture();
    let artifact = save_recovery_record(dir, &backup).unwrap();
    let raw = fs::read_to_string(&artifact).unwrap();
    let value: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["schema"], "dewpoint-curve-recovery-v1");
    assert_eq!(serde_json::from_value::<dewpoint_core::store::CurveVaultBackup>(value["backup"].clone()).unwrap(), backup);
    assert!(preview_backup(&raw).is_err());
    assert!(queue_restore(&raw, dir).is_err());
    assert_eq!(fs::read(dir.join("store.json")).unwrap(), before);
    assert!(!dir.join("restore-pending.json").exists());
    assert!(list_auto(dir).unwrap().is_empty());
    assert!(prune(dir, 1).unwrap().contains("0"));
    assert!(artifact.is_file());
}

#[test]
fn recovery_panel_warns_only_for_unresolved_owned_store() {
    use crate::engine_session::EngineSession;
    use dewpoint_core::store::Store;
    fn render(s: &State, _: &mut rune::Cx<State>) -> El {
        panel(rune::col(), crate::palette::THEMES[0], s)
    }
    let mut store = Store::load_in_memory();
    store.data.curve_vault = Some(recovery_fixture());
    let (mut state, owner) = State::from_owned_session(EngineSession::from_caller_store(store).unwrap());
    state.live_launch = true;
    let mut rt = rune::Runtime::new(state, render, (720., 520.), rune::Env::new(true, 1.));
    rt.frame(0.);
    assert!(rt.find("backup-recovery-warning").is_some());
    assert!(rt.find("backup-recovery-save").is_some());
    drop(rt);
    let _ = owner.shutdown(Duration::from_secs(2));
    let mut preview = rune::Runtime::new(State::default(), render, (720., 520.), rune::Env::new(true, 1.));
    preview.frame(0.);
    assert!(preview.find("backup-recovery-warning").is_none());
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
    let Outcome::Preview { preview, path } = execute(dir, Action::Preview(true)).unwrap() else {
        panic!("expected a backup preview")
    };
    assert_eq!(preview.name, "dewpoint-auto-2.json");
    assert_eq!(path, backup(2));
    fs::remove_file(backup(2)).unwrap();
    assert!(execute(dir, Action::Preview(true)).is_err());
}

#[test]
fn manual_backup_accepts_legacy_null_preferences_and_reveals_only_verified_copy() {
    let Data(ref dir) = Data::new();
    let legacy = r#"{"version":"1.6.3","default":null,"device:fixture":{"service":12,"coach":1}}"#;
    fs::write(dir.join("experience.json"), legacy).unwrap();
    fs::write(dir.join("voice.json"), serde_json::to_vec(&dewpoint_voice::VoicePrefs::default()).unwrap()).unwrap();
    fs::write(dir.join("glass.json"), "private separate glass fixture").unwrap();
    fs::write(dir.join("unrelated.txt"), "not included").unwrap();
    let Outcome::Saved { path, count } = execute(dir, Action::Save).unwrap() else { panic!("manual backup did not save"); };
    assert_eq!(count, 3);
    assert_eq!(verified_backup_folder(dir, &path).unwrap(), dir.join("backups"));
    let preview = read_preview(&path).unwrap();
    assert_eq!(preview.files, ["experience.json", "store.json", "voice.json"]);
    let packed: Value = serde_json::from_str(&preview.raw).unwrap();
    assert_eq!(packed["files"]["experience.json"]["default"], json!({}));
    assert_eq!(packed["files"]["experience.json"]["device:fixture"]["service"], 12);
    assert!(packed["files"]["glass.json"].is_null());
    assert_eq!(fs::read_to_string(dir.join("experience.json")).unwrap(), legacy, "backups leave source bytes alone");
    let Outcome::Saved { path: second, .. } = execute(dir, Action::Save).unwrap() else { panic!("second backup did not save"); };
    assert_ne!(path, second);
    assert!(path.exists() && second.exists());
    assert!(verified_backup_folder(dir, &dir.join("experience.json")).is_err());
    fs::write(&path, "not a backup").unwrap();
    assert!(verified_backup_folder(dir, &path).is_err());
}

#[test]
fn old_backup_with_null_scope_is_normalized_on_restore_but_bad_types_still_fail() {
    let Data(ref dir) = Data::new();
    let legacy = r#"{"schema":"dewpoint-backup-v1","version":1,"files":{"experience.json":{"version":"1.6.3","default":null,"device:fixture":{"service":12}}}}"#;
    let parsed = preview_backup(legacy).unwrap();
    let packed: Value = serde_json::from_str(&parsed.raw).unwrap();
    assert_eq!(packed["files"]["experience.json"]["default"], json!({}));
    queue_restore(legacy, dir).unwrap();
    super::super::apply_pending_restore(dir).unwrap();
    let restored: Value = serde_json::from_slice(&fs::read(dir.join("experience.json")).unwrap()).unwrap();
    assert_eq!(restored["default"], json!({}));
    assert_eq!(restored["device:fixture"]["service"], 12);
    assert!(preview_backup(&legacy.replace("null", "42")).is_err());
}

#[test]
fn backup_folder_button_only_appears_for_a_completed_manual_copy() {
    fn render(s: &State, _: &mut rune::Cx<State>) -> El {
        panel(rune::col(), crate::palette::THEMES[0], s)
    }
    let Data(ref dir) = Data::new();
    let mut rt = rune::Runtime::new(State::default(), render, (720., 520.), rune::Env::new(true, 1.));
    rt.frame(0.);
    assert!(rt.find("backup-now").is_some());
    assert!(rt.find("backup-open-folder").is_none());
    let Outcome::Saved { path, .. } = execute(dir, Action::Save).unwrap() else { panic!("expected backup"); };
    let mut state = State::default();
    state.experience.backups.last_saved = Some(path);
    let mut rt = rune::Runtime::new(state, render, (720., 520.), rune::Env::new(true, 1.));
    rt.frame(0.);
    assert!(rt.find("backup-open-folder").is_some());
}

#[cfg(target_os = "windows")]
#[test]
fn explorer_select_argument_preserves_spaces_commas_and_unicode() {
    let path = Path::new(r"C:\Example backup, folder\Dewpoint é.json");
    assert_eq!(explorer_select_argument(path), std::ffi::OsString::from(r#"/select,"C:\Example backup, folder\Dewpoint é.json""#));
}
