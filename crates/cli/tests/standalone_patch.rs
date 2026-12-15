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

#[test]
fn a_standalone_move_to_the_source_leaves_its_bytes_and_prior_edits_intact() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a");
    fs::write(&a, b"A\r\n").unwrap();
    for destination in ["a", "./a", "b"] {
        let output = Command::new(env!("CARGO_BIN_EXE_apply_patch"))
            .current_dir(root.path())
            .arg(format!(
                "*** Begin Patch\n*** Add File: earlier\n+{destination}\n*** Update File: a\n*** Move to: {destination}\n@@\n-A\n+B\n*** End Patch"
            ))
            .output()
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("earlier")).unwrap(),
            format!("{destination}\n")
        );
        if destination == "b" {
            assert!(output.status.success());
            assert!(!a.exists());
            assert_eq!(fs::read(root.path().join("b")).unwrap(), b"B\r\n");
        } else {
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("to itself"));
            assert_eq!(fs::read(&a).unwrap(), b"A\r\n");
        }
    }
}
