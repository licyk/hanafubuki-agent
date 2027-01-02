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
