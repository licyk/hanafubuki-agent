use super::*;

#[test]
fn grants_are_limited_to_projects_even_through_a_junction() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    for name in [".ssh", ".codex", "AppData/Local", "project"] {
        std::fs::create_dir_all(home.join(name)).unwrap();
    }
    let profile = ResolvedPath::resolve(&home).unwrap();
    for path in [
        root.path(),
        &home,
        &home.join(".ssh"),
        &home.join(".codex"),
        &home.join("AppData/Local"),
    ] {
        assert!(check_root(&profile, &ResolvedPath::resolve(path).unwrap()).is_err());
    }
    let alias = root.path().join("alias");
    assert!(std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&alias)
        .arg(&home)
        .output()
        .unwrap()
        .status
        .success());
    assert!(check_root(&profile, &ResolvedPath::resolve(&alias).unwrap()).is_err());
    assert!(check_root(
        &profile,
        &ResolvedPath::resolve(alias.join("project")).unwrap()
    )
    .is_ok());
}

#[test]
fn the_profile_comes_from_the_logon_token() {
    assert!(super::super::security::profile().unwrap().system().is_dir());
}

#[test]
fn repair_skips_junctions_and_keeps_unrelated_files() {
    use super::super::super::{acl, token::LocalSid};
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let alias = home.join("link");
    let other = root.path().join("outside");
    std::fs::create_dir(&other).unwrap();
    assert!(std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&alias)
        .arg(&other)
        .output()
        .unwrap()
        .status
        .success());
    let accounts = [LocalSid::from_string("S-1-5-21-1-2-3-1014").unwrap()];
    let group = LocalSid::from_string("S-1-5-21-1-2-3-1015").unwrap();
    let file = home.join(".npmrc");
    std::fs::write(&file, "fixture").unwrap();
    acl::ensure_allow_read_ace(&file, &accounts[0]).unwrap();
    let home = ResolvedPath::resolve(&home).unwrap();
    let audit = inspect(&home, &accounts, &group, false).unwrap();
    assert_eq!(audit.matched.len(), 1);
    assert_eq!(audit.review.len(), 1);
    let repaired = inspect(&home, &accounts, &group, true).unwrap();
    assert!(repaired.errors.is_empty());
    assert_eq!(repaired.matched, audit.matched);
    assert!(inspect(&home, &accounts, &group, false)
        .unwrap()
        .matched
        .is_empty());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "fixture");
}
