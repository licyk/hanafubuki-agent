//! Build the installable examples and exercise their Agent entry points.
//! Process guests run on Linux with sandbox support. The Wasm examples
//! need the wasm32 target, and the Python guest needs an interpreter with
//! PyKardia 0.5.0 in HANAFUBUKI_AGENT_TEST_PYTHON.

#![cfg(unix)]

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

use support::Home;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A copy of the example `name` (its sources and its package, not a build).
fn copy_example(name: &str, into: &Path) -> PathBuf {
    let source = repository().join("examples/plugins").join(name);
    let target = into.join(name);
    copy(&source, &target);
    target
}

fn copy(source: &Path, target: &Path) {
    std::fs::create_dir_all(target).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "target" {
                copy(&path, &target.join(name));
            }
        } else {
            std::fs::copy(&path, target.join(name)).unwrap();
        }
    }
}

/// Validates `package`, then starts it on Linux, where the sandbox's
/// plugin profile was checked; guests never start without the sandbox, so
/// a machine without one skips the start.
fn validate(home: &Home, package: &Path) {
    let run = home
        .run(&["plugins", "validate", package.to_str().unwrap()])
        .expect(0);
    assert!(run.stdout().contains("No issues."), "{}", run.stdout());
    if !cfg!(target_os = "linux") {
        return;
    }
    let run = home.run(&["plugins", "validate", package.to_str().unwrap(), "--run"]);
    if run.code() != 0 && run.stdout().contains("its sandbox is unavailable") {
        eprintln!("not started: {}", run.stdout());
        return;
    }
    let run = run.expect(0);
    assert!(
        run.stdout().contains("guest:    running"),
        "{}",
        run.stdout()
    );
    let id = installed(home, package);
    home.run(&["plugins", "grant", &id]).expect(0);
    shown_running(home, &id, "running");
}

/// Installs `package` into `home`, returning its id.
fn installed(home: &Home, package: &Path) -> String {
    let run = home
        .run(&["plugins", "add", package.to_str().unwrap()])
        .expect(0);
    let added = run.stdout();
    let id = added
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("no id in {added}"));
    id.to_string()
}

/// `plugins info` of the installed `id` shows its code `state` once its
/// guest started in that command's own run of the Agent.
fn shown_running(home: &Home, id: &str, state: &str) {
    let run = home.run(&["plugins", "info", id]).expect(0);
    assert!(
        run.stdout().contains(&format!("code:        {state}")),
        "{}",
        run.stdout()
    );
}

#[test]
fn the_rust_example_builds_validates_and_runs() {
    let home = Home::new();
    let example = copy_example("hello-rust", &home.project);
    let target = repository().join("target/plugin-examples");
    let built = Command::new(env!("CARGO"))
        .args(["build", "--release", "--locked"])
        .current_dir(&example)
        .env("CARGO_TARGET_DIR", &target)
        .status()
        .unwrap();
    assert!(built.success(), "the example did not build");
    std::fs::copy(
        target.join("release/hello-rust"),
        example.join("package/hello-rust"),
    )
    .unwrap();
    validate(&home, &example.join("package"));
}

fn build_wasm(home: &Home, name: &str) -> Option<PathBuf> {
    let sysroot = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .unwrap();
    let sysroot = PathBuf::from(String::from_utf8(sysroot.stdout).unwrap().trim());
    if !sysroot.join("lib/rustlib/wasm32-unknown-unknown").is_dir() {
        eprintln!("skipped: the wasm32-unknown-unknown target is not installed");
        return None;
    }
    let example = copy_example(name, &home.project);
    let target = repository().join("target/plugin-examples");
    let built = Command::new(env!("CARGO"))
        .args([
            "build",
            "--release",
            "--locked",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .current_dir(&example)
        .env("CARGO_TARGET_DIR", &target)
        .status()
        .unwrap();
    assert!(built.success(), "the example did not build");
    std::fs::copy(
        target
            .join("wasm32-unknown-unknown/release")
            .join(format!("{}.wasm", name.replace('-', "_"))),
        example.join("package").join(format!("{name}.wasm")),
    )
    .unwrap();
    Some(example.join("package"))
}

/// The WASM example needs no sandbox, so it starts on every machine that
/// has the target to build it (CI installs it).
#[test]
fn the_wasm_example_builds_validates_and_runs() {
    let home = Home::new();
    let Some(package) = build_wasm(&home, "hello-wasm") else {
        return;
    };
    let run = home
        .run(&["plugins", "validate", package.to_str().unwrap(), "--run"])
        .expect(0);
    assert!(
        run.stdout().contains("guest:    running (WebAssembly)"),
        "{}",
        run.stdout()
    );
    let id = installed(&home, &package);
    shown_running(&home, &id, "running (WebAssembly)");
}

#[test]
fn the_python_example_exports_validates_and_runs() {
    let Some(python) = std::env::var_os("HANAFUBUKI_AGENT_TEST_PYTHON") else {
        eprintln!("skipped: HANAFUBUKI_AGENT_TEST_PYTHON names no interpreter with pykardia");
        return;
    };
    let home = Home::new();
    let example = copy_example("hello-python", &home.project);
    let exported = Command::new(python)
        .args([
            "-m",
            "pykardia.guest.export",
            "process",
            "plugin.py",
            "Plugin",
            "package/hello-python.pyz",
        ])
        .current_dir(&example)
        .status()
        .unwrap();
    assert!(exported.success(), "the example was not exported");
    // The guest's metadata is exactly the manifest's name providing
    // `plugin`: a start whose guest declares anything else fails.
    validate(&home, &example.join("package"));
}

#[test]
fn the_review_kit_installs_its_content() {
    let home = Home::new();
    let package = repository().join("examples/plugins/review-kit/package");
    let validated = home
        .run(&["plugins", "validate", package.to_str().unwrap()])
        .expect(0);
    assert!(
        validated.stdout().contains("No issues."),
        "{}",
        validated.stdout()
    );
    let id = installed(&home, &package);
    let info = home.run(&["plugins", "info", &id]).expect(0).stdout();
    for contribution in [
        "plugin:review-kit@local:review-checklist",
        "plugin:review-kit@local:source-command-summarize-review",
        "review-rubric",
        "review-kit@local:hooks/hooks.json:session_start:0:0",
        "review-kit:reviewer",
    ] {
        assert!(info.contains(contribution), "{info}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reading_time_settings_hooks_and_display_reach_a_turn() {
    use hanafubuki_agent::test_support::{
        assistant_events, configure_test_provider, namespace_tool_events, service_with_host,
        test_host, FakeServer, TEST_SHUTDOWN_DEADLINE,
    };
    use hanafubuki_agent::{
        AgentPackageSource, AgentPermissionMode, AgentSessionMode, AgentToolDisplay, AgentTurnInput,
    };
    use serde_json::json;
    use std::time::{Duration, Instant};

    let home = Home::new();
    let Some(path) = build_wasm(&home, "reading-time") else {
        return;
    };
    let server = FakeServer::start(vec![
        (
            namespace_tool_events("reading-time", "estimate", r#"{"text":"one two three"}"#),
            Duration::ZERO,
        ),
        (assistant_events("One minute."), Duration::ZERO),
        (assistant_events("Reading time: 2"), Duration::ZERO),
        (assistant_events("Reading time: 2 minutes"), Duration::ZERO),
        (
            namespace_tool_events("reading-time", "estimate", r#"{"text":" "}"#),
            Duration::ZERO,
        ),
        (assistant_events("A passage is required."), Duration::ZERO),
    ])
    .await;
    let (service, paths, _) = service_with_host("reading-time", test_host, |_, config| {
        configure_test_provider(config, &server.base_url, None);
        config.set_plugin_disabled("titles", true).unwrap();
    });
    service.start_plugins().await;
    service
        .install_package(AgentPackageSource::Directory {
            path,
            marketplace: None,
        })
        .await
        .unwrap();
    service
        .set_package_settings("reading-time@local", json!({"pace":"brisk"}))
        .await
        .unwrap();

    for (prompt, expected) in [
        ("Estimate this passage.", "One minute."),
        ("Give a reading time.", "Reading time: 2 minutes"),
        ("Estimate a blank passage.", "A passage is required."),
    ] {
        let session = service
            .create_session(AgentSessionMode::Default, None)
            .await
            .unwrap();
        let input = AgentTurnInput {
            permission_mode: Some(AgentPermissionMode::FullAccess),
            ..prompt.into()
        };
        let turn = service.start_turn(session.id, input).await.unwrap();
        assert_eq!(turn.final_answer, expected);
        if prompt == "Estimate this passage." {
            let display = service
                .tool_display(session.id, "mcp-call-1")
                .unwrap()
                .unwrap();
            assert_eq!(
                display.display,
                Some(AgentToolDisplay::Fields {
                    rows: vec![
                        ("minutes".into(), "1".into()),
                        ("words".into(), "3".into()),
                        ("pace".into(), "250".into())
                    ]
                })
            );
        }
    }
    let requests = server.requests();
    for (index, fragment) in [
        (1, "Give the duration in minutes"),
        (3, "Include the unit after the estimated reading time"),
        (5, "Supply a non-empty passage"),
    ] {
        let body = String::from_utf8_lossy(&requests[index].body);
        assert!(body.contains(fragment), "{body}");
    }
    assert!(service
        .shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE)
        .is_empty());
    std::fs::remove_dir_all(paths.app_data_dir).unwrap();
}
