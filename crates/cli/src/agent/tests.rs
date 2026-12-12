use super::*;

#[test]
fn only_fresh_history_writes_extend_a_startup_wait() {
    let directory = tempfile::tempdir().unwrap();
    let storage = AgentStoragePaths::under(directory.path().to_path_buf());
    let root = directory.path().join("history");
    std::fs::create_dir(&root).unwrap();
    let mut progress = HistoryProgress(SystemTime::UNIX_EPOCH);
    assert!(!progress.advanced(&storage));
    let database = std::fs::File::create(root.join("index.sqlite3")).unwrap();
    database
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(60))
        .unwrap();
    assert!(progress.advanced(&storage));
    assert!(!progress.advanced(&storage));
    let wal = std::fs::File::create(root.join("index.sqlite3-wal")).unwrap();
    wal.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(120))
        .unwrap();
    assert!(progress.advanced(&storage));
    assert!(!progress.advanced(&storage));
}
