use super::*;
#[test]
fn literals_and_heredocs_are_intercepted_without_evaluating_shell() {
    let patch = "*** Begin Patch\n*** Delete File: x\n*** End Patch";
    for name in ["apply_patch", "applypatch"] {
        assert_eq!(
            extract(false, &format!("{name} '{patch}'")).unwrap(),
            Some((patch.into(), None))
        );
        let cmd = format!("cd 'sub dir' && {name} <<'END'\n{patch}\nEND");
        assert_eq!(
            extract(false, &cmd).unwrap(),
            Some((patch.into(), Some("sub dir".into())))
        );
        assert!(extract(false, &cmd.replace("'sub dir'", "$dir")).is_err());
        assert_eq!(extract(false, &format!("echo ok; {cmd}")).unwrap(), None);
    }
    assert_eq!(
        extract(
            true,
            &format!("cd C:\\src && apply_patch <<END\n{patch}\nEND")
        )
        .unwrap(),
        Some((patch.into(), Some("C:\\src".into())))
    );
}
