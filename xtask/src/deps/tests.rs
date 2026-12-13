use super::{lock, update, Options};
use std::{fs, path::Path};

fn publish(root: &Path, version: &str) {
    let dir = root.join("vendor").join(format!("example-dep-{version}"));
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/lib.rs"), "").unwrap();
    fs::write(
        dir.join("Cargo.toml"),
        format!("[package]\nname = 'example-dep'\nversion = '{version}'\nedition = '2021'\n"),
    )
    .unwrap();
    fs::write(
        dir.join(".cargo-checksum.json"),
        r#"{"files":{},"package":null}"#,
    )
    .unwrap();
}

#[test]
fn lock_keeps_a_compatible_dependency_until_update_is_requested() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join(".cargo")).unwrap();
    fs::write(
        root.join(".cargo/config.toml"),
        "[net]
offline = true
[source.crates-io]
replace-with = 'local'
[source.local]
directory = 'vendor'
",
    )
    .unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/lib.rs"), "").unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]
name = 'app'
version = '0.1.0'
edition = '2021'
[dependencies]
example-dep = '1'
",
    )
    .unwrap();
    let read_lock = || fs::read_to_string(root.join("Cargo.lock")).unwrap();
    let write = Options::default();
    publish(root, "1.0.0");
    lock(root, &write).unwrap();
    let original = read_lock();
    assert!(original.contains("version = \"1.0.0\""));

    publish(root, "1.1.0");
    lock(root, &write).unwrap();
    assert_eq!(read_lock(), original);
    update(root, &Options { dry_run: true }).unwrap();
    assert_eq!(read_lock(), original);
    update(root, &write).unwrap();
    assert!(read_lock().contains("version = \"1.1.0\""));
}
