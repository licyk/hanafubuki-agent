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

#[test]
fn legacy_repair_is_selective_and_repeatable() {
    let dir = tempfile::tempdir().unwrap();
    let accounts = [LocalSid::from_string("S-1-5-21-1-2-3-1014").unwrap()];
    let group = LocalSid::from_string("S-1-5-21-1-2-3-1015").unwrap();
    let unrelated = LocalSid::from_string("S-1-5-21-1-2-3-1016").unwrap();
    let path = dir.path();
    let file = writable(path).unwrap();
    Dacl::of(&file, SE_FILE_OBJECT)
        .unwrap()
        .set_with(
            &file,
            SE_FILE_OBJECT,
            &accounts[0],
            FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
            GRANT_ACCESS,
        )
        .unwrap();
    ensure_allow_write_ace(path, &group).unwrap();
    ensure_allow_read_ace(path, &unrelated).unwrap();
    let child = path.join(".ssh");
    std::fs::create_dir(&child).unwrap();
    assert_eq!(
        profile_grants(path, &accounts, &group, false).unwrap(),
        (true, true)
    );
    assert!(allows_read(&child, &accounts[0]));
    assert_eq!(
        profile_grants(&child, &accounts, &group, true).unwrap(),
        (false, false)
    );
    assert_eq!(
        profile_grants(path, &accounts, &group, true).unwrap(),
        (true, true)
    );
    assert!(!allows_read(&child, &accounts[0]));
    assert!(allows_read(path, &unrelated));
    assert!(allows_read(&child, &group));
    assert_eq!(
        profile_grants(path, &accounts, &group, true).unwrap(),
        (false, true)
    );
    ensure_allow_read_ace(path, &accounts[0]).unwrap();
    assert_eq!(
        profile_grants(path, &accounts, &group, true).unwrap(),
        (false, true)
    );
    assert!(allows_read(path, &accounts[0]));
}
