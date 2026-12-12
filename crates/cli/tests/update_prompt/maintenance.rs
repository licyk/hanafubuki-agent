//! Installation through the running server and explicit TUI handoff.

use super::*;

#[test]
fn maintenance_keeps_the_session_until_relaunch_and_never_replays_the_prompt() {
    let installation = Installed::new();
    let latest = Version::new(99, 0, 0);
    // The replacement reports the fixture version and actually reopens the
    // real CLI, recording precisely which arguments it was handed.
    let replacement = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
    echo 'hanafubuki-agent 99.0.0'
    exit
fi
printf '%s\n' "$@" > "$HANAFUBUKI_AGENT_HOME/relaunch"
exec "$FIXTURE_CLI" "$@"
"#;
    let archive = FakeArchive::release(&latest, replacement).bytes();
    installation.release.publish(
        "v99.0.0",
        &[FakeAsset::new(&FakeArchive::name(&latest), archive)],
    );
    let marker = installation.home().join("relaunch");
    let mut term = installation.launch(
        &installation.executable,
        &["Say done."],
        &[("FIXTURE_CLI", BINARY)],
    );
    term.wait_for_screen("the first completed turn", |s| {
        s.contains("Done.") && !s.contains("esc to interrupt")
    });
    term.submit("/maintenance");
    let daemon = format!("Local daemon {}", current_version());
    term.wait_for_screen("the maintenance page with its connected daemon", |s| {
        s.contains("Check for updates") && s.contains(&daemon)
    });
    let page = term.contents();
    assert!(!page.contains("Server maintenance"));
    term.send("\r");
    term.wait_for("Update available · 99.0.0");
    term.send("\r");
    term.wait_for("› Cancel");
    term.send("\r");
    term.wait_for("Update available · 99.0.0");
    assert_eq!(installation.requests(), [LATEST_PATH]);
    term.send("\r");
    term.wait_for("Install update");
    term.send("\x1b[B\r");
    term.wait_for("Update installed · restart pending");
    assert!(term.contents().contains("99.0.0"));
    term.send("\r");
    term.wait_for("Restart TUI with 99.0.0?");
    term.send("\r");
    term.wait_for("Update installed · restart pending");
    assert!(!marker.exists());

    // Both processes still map the old executable. The next check must
    // inspect the replacement, not try to resolve the deleted image.
    term.send("\x1b");
    term.wait_for("Check for updates");
    term.send("\x1b[H\r");
    term.wait_for("Update installed · restart pending");
    assert_eq!(installation.requests().len(), 4);
    term.send("\x1b");
    term.wait_for("Check for updates");
    term.send("\x1b");
    term.wait_for("Configuration layers");
    term.close_to_composer("Configuration layers");
    assert!(term.contents().contains("Done."));
    assert!(!term.contents().contains("Update available"));
    term.submit("/config maintenance");
    term.wait_for("Restart TUI…");
    term.send("\x1b[F\r");
    term.wait_for("Restart TUI with 99.0.0?");
    term.send("\x1b[B\r");
    term.wait_for_screen("the same conversation after exec", |s| {
        marker.exists() && s.contains("Done.") && s.contains("? for shortcuts")
    });
    assert_eq!(std::fs::read_to_string(marker).unwrap(), "resume\n1\n");
    assert_eq!(
        installation
            .model
            .requests()
            .iter()
            .filter(|r| r.method == "POST")
            .count(),
        1
    );
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0);
}

#[test]
fn a_failed_lookup_stays_on_the_page_and_can_be_retried_without_an_install() {
    let installation = Installed::new();
    let mut term = installation.launch(
        &installation.executable,
        &[],
        &[("HANAFUBUKI_AGENT_NO_UPDATE_CHECK", "1")],
    );
    term.wait_for(INTERFACE);
    term.submit("/maintenance");
    term.wait_for("Check for updates");
    term.send("\r");
    term.wait_for("Update check failed");
    assert!(term.contents().contains("Updates and diagnostics"));
    installation
        .release
        .publish(&format!("v{}", current_version()), &[]);
    term.send("r");
    term.wait_for("No update needed");
    assert!(!term.contents().contains("Restart TUI"));
    assert_eq!(installation.requests(), [LATEST_PATH, LATEST_PATH]);
    term.send("\x1b");
    term.wait_for("Run diagnostics (doctor)");
    term.send("\x1b");
    term.wait_for("Configuration layers");
    term.close_to_composer("Configuration layers");
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0);
}
