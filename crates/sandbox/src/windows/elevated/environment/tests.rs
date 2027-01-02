use super::*;

#[test]
fn command_home_replaces_only_the_temporary_grant_and_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let installation = ResolvedPath::resolve(dir.path()).unwrap();
    let account = LocalSid::from_string("S-1-5-21-1-2-3-1014").unwrap();
    let mut roots = vec![dir.path().to_path_buf(), std::env::temp_dir()];
    let home = CommandHome::create(&installation, &account, &mut roots).unwrap();
    assert_eq!(roots.len(), 2);
    assert_eq!(
        ResolvedPath::resolve(&roots[0]).unwrap().key(),
        installation.key()
    );
    assert!(home.owns(&ResolvedPath::resolve(&roots[1]).unwrap()));
    assert!(home.root.system().join("Temp").is_dir());
    drop(home);
    assert!(!roots[1].exists());
    let mut read_only = Vec::new();
    let _home = CommandHome::create(&installation, &account, &mut read_only).unwrap();
    assert!(read_only.is_empty());
}
