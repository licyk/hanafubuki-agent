//! Drive the public panic-hook bridge before the host starts an Agent.

use std::process::Command;

use hanafubuki_agent::panic;
use kardia_core::{Context, Event};

const SCENARIO: &str = "HANAFUBUKI_TEST_AGENT_PANIC_BRIDGE";

struct Notification;

impl Event for Notification {
    type Output = ();
}

#[tokio::test]
async fn child_scenario() {
    let Ok(scenario) = std::env::var(SCENARIO) else {
        return;
    };
    if scenario == "embedded" {
        std::panic::set_hook(Box::new(|_| {
            if !panic::is_panic_contained() {
                std::process::abort();
            }
        }));
    } else {
        panic::install_panic_hook(|| false);
    }
    let root = Context::new();
    root.on(|_: &Notification| panic!("broken receiver"))
        .unwrap();
    root.emit(&Notification);
    assert!(!panic::is_panic_contained());
    if scenario == "fatal" {
        panic!("outside the listener");
    }
    if scenario == "standalone" {
        assert!(panic::recorded_panics()
            .recent
            .iter()
            .any(|fault| fault.contained && fault.message == "broken receiver"));
    }
}

#[test]
fn both_hooks_allow_listener_unwind_before_agent_start() {
    for scenario in ["embedded", "standalone", "fatal"] {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["child_scenario", "--exact", "--nocapture"])
            .env(SCENARIO, scenario)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.success(),
            scenario != "fatal",
            "{scenario}: {stderr}"
        );
        if scenario == "fatal" {
            assert!(
                stderr.contains("outside the listener") && stderr.contains("fatal: aborting"),
                "{stderr}"
            );
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                assert_eq!(output.status.signal(), Some(libc::SIGABRT));
            }
        }
    }
}
