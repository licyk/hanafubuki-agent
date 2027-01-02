use super::*;

fn allows_read(path: &Path, sid: &LocalSid) -> bool {
    Dacl::of(&open(path, READ_CONTROL).unwrap(), SE_FILE_OBJECT)
        .unwrap()
        .allows(sid, FILE_GENERIC_READ | FILE_GENERIC_EXECUTE)
}

#[test]
fn granting_the_working_directory_does_not_grant_its_contents() {
    let dir = tempfile::tempdir().unwrap();
    let sid = LocalSid::from_string("S-1-5-21-1-2-3-1014").unwrap();
    let key = dir.path().join("id_ed25519");
    std::fs::write(&key, "fixture").unwrap();
    ensure_allow_read_ace(dir.path(), &sid).unwrap();
    assert!(allows_read(dir.path(), &sid));
    assert!(!allows_read(&key, &sid));
    let new = dir.path().join("auth.json");
    std::fs::write(&new, "fixture").unwrap();
    assert!(!allows_read(&new, &sid));
}
