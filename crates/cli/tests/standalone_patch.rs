use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn helper_and_subcommand_share_the_standalone_entry_point() {
    let root = tempfile::tempdir().unwrap();
    let patch = "*** Begin Patch\n*** Add File: a\n+x\n*** End Patch";
    let output = Command::new(env!("CARGO_BIN_EXE_apply_patch"))
        .current_dir(root.path())
        .arg(patch)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8(output.stdout).unwrap().contains("A a"));
    fs::write(root.path().join("a"), [0xff]).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_hanafubuki-agent"))
        .current_dir(root.path())
        .arg("apply-patch")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"*** Begin Patch\n*** Delete File: a\n*** End Patch")
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert!(!root.path().join("a").exists());
    let status = Command::new(env!("CARGO_BIN_EXE_apply_patch"))
        .args(["a", "b"])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(2));
}
